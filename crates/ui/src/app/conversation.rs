//! Entire findings and discussions for the open Change. They are read on demand
//! and held in memory, never saved with the review. An install drops them, and a
//! refresh of the same Change reads them again if they were asked for.
use super::*;
use diffz_core::{
    annotation::Annotation,
    discussion::{
        AuthorFilter, ConversationRow, DiscussionDetail, FindingFilter, Placement, annotation,
        conversation, place_rows,
    },
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub(crate) fn stale(row: &ConversationRow) -> bool {
    row.finding
        .as_ref()
        .is_some_and(|f| f.stale_outcome == "stale")
}

/// Keep rows of a version together, newest activity first. The provider's
/// opaque version IDs establish identity, not chronological order.
pub(crate) fn group_stale(rows: &mut [(usize, &ConversationRow)]) {
    let mut latest = std::collections::HashMap::new();
    for (_, row) in rows.iter() {
        let Some(finding) = &row.finding else {
            continue;
        };
        let activity = discussion_time(&row.last_activity);
        let time = latest
            .entry(finding.code_version_id.as_str())
            .or_insert(activity);
        *time = (*time).max(activity);
    }
    rows.sort_by_key(|(_, row)| {
        let id = row
            .finding
            .as_ref()
            .map(|f| f.code_version_id.as_str())
            .unwrap_or_default();
        (std::cmp::Reverse(latest.get(id).copied().flatten()), id)
    });
}

fn discussion_time(value: &str) -> Option<OffsetDateTime> {
    // The parser accepts any separator. Keep the space used by older
    // summaries as well as the RFC 3339 delimiters.
    if !matches!(value.as_bytes().get(10), Some(b'T' | b't' | b' ')) {
        return None;
    }
    OffsetDateTime::parse(value, &Rfc3339).ok()
}

#[derive(Debug, Default)]
pub(crate) enum Load<T> {
    #[default]
    NotLoaded,
    Loading,
    Loaded(T),
    Failed(String),
}
#[derive(Debug)]
pub(crate) struct Rows {
    pub rows: Vec<ConversationRow>,
    /// Entire had more pages than the reader takes.
    pub more: bool,
}
/// Binds a read to the review it started for. Each install starts a new
/// generation, so a refresh that lands on the same snapshot and head still drops
/// a read that began before it.
#[derive(Clone)]
pub(crate) struct Ticket {
    generation: u64,
    thread: u64,
    snapshot: SnapshotId,
    head: String,
    pub cancel: Cancellation,
}
struct Selection {
    snapshot: SnapshotId,
    discussion_id: Option<String>,
    index: usize,
}

#[derive(Default)]
pub(crate) struct Conversation {
    generation: u64,
    thread_seq: u64,
    list_cancel: Cancellation,
    thread_cancel: Cancellation,
    pub list: Load<Rows>,
    selected: Option<Selection>,
    pub thread: Load<DiscussionDetail>,
    pub authors: AuthorFilter,
    pub findings: FindingFilter,
    pub page: usize,
    /// Placed findings stay off the gutter, file badges and Annotations tab.
    /// Kept across installs, like the filters.
    pub marks_hidden: bool,
    pub stale_open: bool,
}
impl Drop for Conversation {
    fn drop(&mut self) {
        self.list_cancel.cancel();
        self.thread_cancel.cancel();
    }
}
impl Conversation {
    pub fn reset(&mut self) {
        self.list_cancel.cancel();
        self.thread_cancel.cancel();
        self.generation += 1;
        self.list = Load::NotLoaded;
        self.stale_open = false;
        self.thread = Load::NotLoaded;
        self.selected = None;
        self.page = 0;
    }
    /// Stops any in-flight list or thread read without discarding already-loaded
    /// findings or discussions.
    pub fn cancel_in_flight(&mut self) -> bool {
        if matches!(self.list, Load::Loading) {
            self.reset();
            return true;
        }
        if matches!(self.thread, Load::Loading) {
            self.thread_cancel.cancel();
            self.thread_seq += 1;
            self.thread = Load::NotLoaded;
            self.selected = None;
            return true;
        }
        false
    }
    pub fn begin(&mut self, snapshot: &SnapshotId, head: &str) -> Ticket {
        self.reset();
        self.list_cancel = Cancellation::default();
        self.list = Load::Loading;
        self.ticket(snapshot, head, self.list_cancel.clone())
    }
    /// Keeps the result only if no install or newer read came in between and the
    /// review still shows the snapshot and head the read began for.
    pub fn finish(
        &mut self,
        ticket: &Ticket,
        shown: Option<(&SnapshotId, &str)>,
        result: Result<Rows, String>,
    ) -> bool {
        if !self.current(ticket, shown) || !matches!(self.list, Load::Loading) {
            return false;
        }
        self.list = match result {
            Ok(rows) => Load::Loaded(rows),
            Err(e) => Load::Failed(e),
        };
        true
    }
    pub fn is_selected(&self, snapshot: &SnapshotId, index: usize) -> bool {
        let Load::Loaded(rows) = &self.list else {
            return false;
        };
        self.selected.as_ref().is_some_and(|s| {
            s.index == index
                && s.snapshot == *snapshot
                && rows
                    .rows
                    .get(index)
                    .is_some_and(|row| row.discussion_id == s.discussion_id)
        })
    }

    /// Selecting the selected row closes it. Returns the thread to read, if the
    /// row has one.
    pub fn select(
        &mut self,
        index: usize,
        snapshot: &SnapshotId,
        head: &str,
    ) -> Option<(Ticket, String, String)> {
        self.thread_cancel.cancel();
        self.thread_seq += 1;
        self.thread = Load::NotLoaded;
        if self.is_selected(snapshot, index) {
            self.selected = None;
            return None;
        }
        let Load::Loaded(rows) = &self.list else {
            return None;
        };
        let row = rows.rows.get(index)?;
        let id = row.discussion_id.clone();
        self.selected = Some(Selection {
            snapshot: snapshot.clone(),
            discussion_id: id.clone(),
            index,
        });
        let id = id?;
        self.thread_cancel = Cancellation::default();
        self.thread = Load::Loading;
        Some((
            self.ticket(snapshot, head, self.thread_cancel.clone()),
            id,
            row.discussion_owner.clone(),
        ))
    }
    pub fn finish_thread(
        &mut self,
        ticket: &Ticket,
        shown: Option<(&SnapshotId, &str)>,
        result: Result<DiscussionDetail, String>,
    ) -> bool {
        if !self.current(ticket, shown)
            || ticket.thread != self.thread_seq
            || !matches!(self.thread, Load::Loading)
        {
            return false;
        }
        self.thread = match result {
            Ok(detail) => {
                let summary = &detail.discussion;
                let Some(selection) = &self.selected else {
                    return false;
                };
                if selection.discussion_id.as_deref() != Some(&summary.id) {
                    return false;
                }
                if let Load::Loaded(rows) = &mut self.list {
                    let mut linked = rows
                        .rows
                        .iter_mut()
                        .filter(|row| row.discussion_id.as_ref() == Some(&summary.id));
                    // A detail can supply the first reverse link. Keep messages
                    // fetched by ID, but never fold a disputed finding.
                    if let Some(row) = linked.next()
                        && linked.next().is_none()
                    {
                        // An unreadable summary timestamp cannot prove the detail is newer.
                        if let Some(at) = discussion_time(&summary.updated_at)
                            && row.discussion_updated_at.as_deref().is_none_or(|previous| {
                                discussion_time(previous).is_some_and(|last| at > last)
                            })
                        {
                            row.discussion_updated_at = Some(summary.updated_at.clone());
                            row.resolved = summary.resolved
                                && row.finding.as_ref().is_none_or(|f| summary.agrees_with(f));
                            row.message_count = summary.message_count;
                        }
                    }
                }
                Load::Loaded(detail)
            }
            Err(e) => Load::Failed(e),
        };
        true
    }
    /// Whether the user asked for the list, so a refresh should read it again.
    pub fn wanted(&self) -> bool {
        !matches!(self.list, Load::NotLoaded)
    }
    /// The placed findings the filters show, as annotations.
    pub fn annotations(&self) -> Vec<Annotation> {
        if self.marks_hidden {
            return vec![];
        }
        self.visible()
            .into_iter()
            .filter(|(_, row)| !stale(row))
            .filter_map(|(_, row)| annotation(row))
            .collect()
    }
    pub fn visible(&self) -> Vec<(usize, &ConversationRow)> {
        match &self.list {
            Load::Loaded(rows) => rows
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.shown(self.authors, self.findings))
                .collect(),
            _ => vec![],
        }
    }
    fn ticket(&self, snapshot: &SnapshotId, head: &str, cancel: Cancellation) -> Ticket {
        Ticket {
            generation: self.generation,
            thread: self.thread_seq,
            snapshot: snapshot.clone(),
            head: head.into(),
            cancel,
        }
    }
    fn current(&self, ticket: &Ticket, shown: Option<(&SnapshotId, &str)>) -> bool {
        ticket.generation == self.generation
            && !ticket.cancel.cancelled()
            && shown == Some((&ticket.snapshot, ticket.head.as_str()))
    }
}

/// Entire checkpoint metadata for the open Change, read on demand and held only
/// in memory. The generation and ticket bind a read to one install, snapshot and
/// head so a late response can never mark another review or write saved state.
#[derive(Default)]
pub(crate) struct CheckpointsState {
    generation: u64,
    cancel: Cancellation,
    pub load: Load<diffz_core::review_details::CheckpointReport>,
    /// A checkpoint/session ID whose files the tree is narrowed to, if any.
    pub session_filter: Option<String>,
}
impl Drop for CheckpointsState {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl CheckpointsState {
    pub fn reset(&mut self) {
        self.cancel.cancel();
        self.generation += 1;
        self.load = Load::NotLoaded;
        self.session_filter = None;
    }
    /// Stops an in-flight checkpoint read without discarding already-loaded
    /// checkpoints or the active session filter.
    pub fn cancel_in_flight(&mut self) -> bool {
        if matches!(self.load, Load::Loading) {
            self.reset();
            return true;
        }
        false
    }
    pub fn begin(&mut self, snapshot: &SnapshotId, head: &str) -> Ticket {
        self.reset();
        self.cancel = Cancellation::default();
        self.load = Load::Loading;
        Ticket {
            generation: self.generation,
            thread: 0,
            snapshot: snapshot.clone(),
            head: head.into(),
            cancel: self.cancel.clone(),
        }
    }
    pub fn finish(
        &mut self,
        ticket: &Ticket,
        shown: Option<(&SnapshotId, &str)>,
        result: Result<diffz_core::review_details::CheckpointReport, String>,
    ) -> bool {
        if ticket.generation != self.generation
            || ticket.thread != 0
            || ticket.cancel.cancelled()
            || shown != Some((&ticket.snapshot, ticket.head.as_str()))
            || !matches!(self.load, Load::Loading)
        {
            return false;
        }
        self.load = match result {
            Ok(report) => Load::Loaded(report),
            Err(error) => Load::Failed(error),
        };
        // A failed or inaccessible read could not play a filter role; keep the
        // user's tree showing every file rather than an unexplained empty list.
        let complete = matches!(&self.load, Load::Loaded(report) if report.is_complete());
        if !complete {
            self.session_filter = None;
        }
        true
    }
    pub fn annotations(&self, snapshot: &Snapshot) -> Vec<Annotation> {
        match &self.load {
            Load::Loaded(report) => report.file_annotations(snapshot),
            _ => vec![],
        }
    }
}

/// What the Comments tab says about the list. A cut-short list, a failed read
/// and an empty complete read each read differently, and none claims that
/// nothing exists.
pub(crate) fn list_status(list: &Load<Rows>) -> String {
    match list {
        Load::NotLoaded => "Findings and discussions from Entire are not loaded. They are read when you ask and are not saved with this review.".into(),
        Load::Loading => "Loading findings and discussions…".into(),
        Load::Failed(e) => {
            let reason = e.trim_end();
            let stop = if reason.ends_with(['.', '!', '?']) { "" } else { "." };
            format!("{reason}{stop} The list may not be empty.")
        }
        Load::Loaded(r) if r.more => format!(
            "Showing the first {} Entire returned. More exist; diffz reads at most ten pages of each.",
            rows_noun(r.rows.len())
        ),
        Load::Loaded(r) if r.rows.is_empty() => "No findings or discussions returned. Access rules can hide some, so this does not mean none exist.".into(),
        Load::Loaded(r) => format!(
            "{} returned. Access rules can hide others.",
            rows_noun(r.rows.len())
        ),
    }
}

/// How the shown findings were placed, or `None` when none are shown.
pub(crate) fn placement_summary<'a>(
    rows: impl IntoIterator<Item = &'a ConversationRow>,
    marks_hidden: bool,
) -> Option<String> {
    let (mut lines, mut files, mut change, mut unplaced) = (0, 0, 0, 0);
    for placement in rows.into_iter().filter_map(|r| r.placement.as_ref()) {
        match placement {
            Placement::Lines { .. } => lines += 1,
            Placement::File { .. } => files += 1,
            Placement::Change => change += 1,
            Placement::Unplaced(_) => unplaced += 1,
        }
    }
    if lines + files + change + unplaced == 0 {
        return None;
    }
    let hidden = if marks_hidden && lines + files > 0 {
        " Their marks are hidden from the diff."
    } else {
        ""
    };
    Some(format!(
        "Findings on diff lines: {lines}. On files: {files}. On the whole Change: {change}. Not placed: {unplaced}.{hidden}"
    ))
}

/// Whether two reviews show the same Entire Change, at any head.
pub(crate) fn same_change(a: &RemoteTarget, b: &RemoteTarget) -> bool {
    a.provider == ProviderId::ENTIRE
        && b.provider == ProviderId::ENTIRE
        && a.repository == b.repository
        && a.pr == b.pr
        && a.entire.as_ref().map(|e| &e.change_id) == b.entire.as_ref().map(|e| &e.change_id)
}

fn rows_noun(n: usize) -> String {
    if n == 1 {
        "1 finding or discussion".into()
    } else {
        format!("{n} findings and discussions")
    }
}

impl Workbench {
    pub(crate) fn shown_source(&self) -> Option<(SnapshotId, String)> {
        let a = self.active.as_ref()?;
        Some((
            a.snapshot.id.clone(),
            a.snapshot.remote.as_ref()?.head.clone(),
        ))
    }
    pub(crate) fn load_conversation(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(a) = &self.active else { return };
        let Some(target) = a
            .snapshot
            .remote
            .clone()
            .filter(|t| t.provider == ProviderId::ENTIRE)
        else {
            return;
        };
        let ticket = self.conversation.begin(&a.snapshot.id, &target.head);
        let snapshot = a.snapshot.clone();
        let services = self.services.clone();
        let cancel = ticket.cancel.clone();
        self.merge_annotations();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let findings = services
                        .findings(&target, cancel.clone())
                        .map_err(|e| format!("Could not read findings: {e}"))?;
                    let discussions = services
                        .discussions(&target, cancel)
                        .map_err(|e| format!("Could not read discussions: {e}"))?;
                    let mut rows = conversation(&findings, &discussions);
                    place_rows(&mut rows, &findings.versions, &snapshot, &target.head);
                    Ok(Rows {
                        more: findings.has_more || discussions.has_more,
                        rows,
                    })
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let shown = app.shown_source();
                let shown = shown.as_ref().map(|(id, head)| (id, head.as_str()));
                if app.conversation.finish(&ticket, shown, result) {
                    app.merge_annotations();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    /// Shows or hides placed findings on the diff. Marks are drawn in the gutter,
    /// so rows keep their places either way.
    pub(crate) fn toggle_finding_marks(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        self.conversation.marks_hidden = !self.conversation.marks_hidden;
        self.merge_annotations();
        cx.notify();
    }
    pub(crate) fn select_conversation(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some((snapshot, head)) = self.shown_source() else {
            return;
        };
        let Some(target) = self.active.as_ref().and_then(|a| a.snapshot.remote.clone()) else {
            return;
        };
        cx.notify();
        let Some((ticket, id, owner)) = self.conversation.select(index, &snapshot, &head) else {
            return;
        };
        let services = self.services.clone();
        let cancel = ticket.cancel.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    use diffz_core::discussion::DiscussionScope;
                    let scope = if target
                        .entire
                        .as_ref()
                        .and_then(|t| t.project_trail_id.as_ref())
                        == Some(&owner)
                    {
                        DiscussionScope::Trail
                    } else {
                        DiscussionScope::Change
                    };
                    services
                        .scoped_discussion(&target, scope, &id, cancel)
                        .map_err(|e| format!("Could not read this thread: {e}"))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let shown = app.shown_source();
                let shown = shown.as_ref().map(|(id, head)| (id, head.as_str()));
                if app.conversation.finish_thread(&ticket, shown, result) {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Conversation, Load, Rows, list_status};
    use diffz_core::{
        discussion::{AuthorKind, ConversationGroup, ConversationKind, ConversationRow},
        domain::SnapshotId,
    };

    fn row(thread: Option<&str>) -> ConversationRow {
        ConversationRow {
            kind: ConversationKind::Discussion,
            group: ConversationGroup::Discussions,
            title: "Thread".into(),
            author: "unknown".into(),
            author_kind: AuthorKind::Unknown,
            message_count: 1,
            last_activity: "2026-11-08T00:00:00Z".into(),
            finding: None,
            discussion_id: thread.map(Into::into),
            discussion_owner: "change".into(),
            discussion_updated_at: None,
            resolved: false,
            placement: None,
        }
    }
    fn rows(more: bool, n: usize) -> Rows {
        Rows {
            rows: (0..n).map(|_| row(Some("d1"))).collect(),
            more,
        }
    }
    fn id() -> SnapshotId {
        SnapshotId("snapshot".into())
    }

    #[test]
    fn a_read_from_before_an_install_is_dropped_even_on_the_same_head() {
        let mut c = Conversation::default();
        let old = c.begin(&id(), "head");
        // A refresh installs the same snapshot and head again.
        c.reset();
        assert!(old.cancel.cancelled());
        assert!(!c.finish(&old, Some((&id(), "head")), Ok(rows(false, 1))));
        assert!(matches!(c.list, Load::NotLoaded));
        let current = c.begin(&id(), "head");
        assert!(c.finish(&current, Some((&id(), "head")), Ok(rows(false, 1))));
        assert!(matches!(c.list, Load::Loaded(_)));
        assert!(!c.finish(&current, Some((&id(), "head")), Err("late".into())));
    }

    #[test]
    fn cancelling_in_flight_thread_read_clears_selection_and_keeps_loaded_list() {
        let mut c = Conversation::default();
        let list_ticket = c.begin(&id(), "head");
        assert!(c.finish(&list_ticket, Some((&id(), "head")), Ok(rows(false, 1))));
        let (thread_ticket, _, _) = c.select(0, &id(), "head").unwrap();
        assert!(c.is_selected(&id(), 0));
        assert!(matches!(c.thread, Load::Loading));
        assert!(c.cancel_in_flight());
        assert!(thread_ticket.cancel.cancelled());
        assert!(matches!(c.list, Load::Loaded(_)));
        assert!(matches!(c.thread, Load::NotLoaded));
        assert!(!c.is_selected(&id(), 0));
        assert!(!c.cancel_in_flight());
    }

    #[test]
    fn a_read_for_another_snapshot_or_head_is_dropped() {
        let mut c = Conversation::default();
        let ticket = c.begin(&id(), "head");
        assert!(!c.finish(&ticket, Some((&id(), "moved")), Ok(rows(false, 1))));
        assert!(!c.finish(
            &ticket,
            Some((&SnapshotId("other".into()), "head")),
            Ok(rows(false, 1))
        ));
        assert!(!c.finish(&ticket, None, Ok(rows(false, 1))));
        assert!(matches!(c.list, Load::Loading));
        let newer = c.begin(&id(), "head");
        assert!(!c.finish(&ticket, Some((&id(), "head")), Ok(rows(false, 1))));
        assert!(c.finish(&newer, Some((&id(), "head")), Err("denied".into())));
        assert!(matches!(c.list, Load::Failed(_)));
    }

    #[test]
    fn thread_reads_belong_to_the_selected_row_and_the_current_list() {
        let mut c = Conversation::default();
        let list = c.begin(&id(), "head");
        assert!(c.finish(
            &list,
            Some((&id(), "head")),
            Ok(Rows {
                rows: vec![row(Some("d1")), row(None)],
                more: false
            })
        ));
        let (first, thread, _) = c.select(0, &id(), "head").unwrap();
        assert_eq!(thread, "d1");
        // Choosing a row without a thread drops the pending read.
        assert!(c.select(1, &id(), "head").is_none());
        assert!(first.cancel.cancelled());
        assert!(c.is_selected(&id(), 1));
        assert!(!c.is_selected(&SnapshotId("another".into()), 1));
        let (second, _, _) = c.select(0, &id(), "head").unwrap();
        assert!(c.is_selected(&id(), 0));
        if let Load::Loaded(rows) = &mut c.list {
            rows.rows[0].discussion_id = Some("d2".into());
        }
        assert!(!c.is_selected(&id(), 0));
        assert!(!c.finish_thread(&first, Some((&id(), "head")), Err("stale".into())));
        c.reset();
        assert!(!c.finish_thread(&second, Some((&id(), "head")), Err("stale".into())));
        assert!(matches!(c.thread, Load::NotLoaded) && c.selected.is_none());
    }

    #[test]
    fn cut_short_failed_and_empty_lists_read_differently() {
        let texts = [
            list_status(&Load::NotLoaded),
            list_status(&Load::Failed("Could not read findings: denied".into())),
            list_status(&Load::Loaded(rows(true, 3))),
            list_status(&Load::Loaded(rows(false, 0))),
            list_status(&Load::Loaded(rows(false, 3))),
        ];
        for (i, a) in texts.iter().enumerate() {
            for b in &texts[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_eq!(
            texts[1],
            "Could not read findings: denied. The list may not be empty."
        );
        assert_eq!(
            list_status(&Load::Failed("Could not read findings: try again. ".into())),
            "Could not read findings: try again. The list may not be empty."
        );
        assert!(texts[2].contains("More exist"));
        assert!(texts[3].contains("No findings or discussions returned"));
        assert!(texts[3].contains("does not mean none exist"));
        assert!(texts[4].contains("Access rules"));
        assert_eq!(
            list_status(&Load::Loaded(rows(false, 1))),
            "1 finding or discussion returned. Access rules can hide others."
        );
    }

    #[test]
    fn dropping_the_state_cancels_reads_in_flight() {
        let mut c = Conversation::default();
        let ticket = c.begin(&id(), "head");
        drop(c);
        assert!(ticket.cancel.cancelled());
    }
}

#[cfg(test)]
pub(super) mod workbench_tests {
    use super::Load;
    use crate::app::rich_ownership_test::{offline_workbench, opened};
    use diffz_core::{
        discussion::{
            DiscussionDetail, DiscussionList, FindingList, SOURCE, conversation, place_rows,
        },
        domain::*,
        provider::Opened,
    };
    use gpui_kit::{AppContext, TestAppContext, test::TestWindowExt};

    pub(in crate::app) fn entire_review() -> Opened {
        let mut review = opened("new.txt", "checked");
        review.snapshot.remote = Some(RemoteTarget {
            provider: ProviderId::ENTIRE,
            repository: RepositoryKey {
                host: "entire.com".into(),
                id: 0,
                owner: "acme".into(),
                name: "widget".into(),
            },
            account: "account_1".into(),
            pr: 7,
            target_tip: "a".repeat(40),
            comparison_base: "c".repeat(40),
            head: "b".repeat(40),
            open: true,
            draft: false,
            merged: false,
            pending_review: false,
            compare: None,
            entire: None,
        });
        review
    }
    fn loaded() -> super::Rows {
        let findings: FindingList = serde_json::from_value(serde_json::json!({
            "items": [{
                "id": "finding_1", "trail_id": "change", "review_id": "review", "code_version_id": "v",
                "title": "Unchecked input", "body": "Validate **this**.", "severity": "high",
                "status": "open", "stale_outcome": "current", "actor_identity": {"kind": "agent"},
                "source": {"agent": {"id": "a", "name": "Security reviewer"}, "run_id": "r"},
                "location": {"granularity": "range", "file_path": "new.txt", "start_line": 1, "end_line": 2},
                "suggested_changes": [{"change_type": "unified_diff", "patch": "--- a/new.txt\n+++ b/new.txt\n-new\n+checked"}],
                "discussion_id": "discussion_1", "discussion_message_count": 2,
                "created_at": "2026-11-08T00:00:00Z", "updated_at": "2026-11-08T00:00:00Z"
            }],
            "has_more": true, "event_cursors": []
        }))
        .unwrap();
        let discussions = DiscussionList {
            items: vec![],
            has_more: false,
            event_cursors: vec![],
        };
        super::Rows {
            rows: conversation(&findings, &discussions),
            more: true,
        }
    }

    #[test]
    fn conflicting_detail_keeps_messages_without_folding_the_finding() {
        let mut state = super::Conversation::default();
        let snapshot = SnapshotId("review".into());
        state.list = Load::Loaded(loaded());
        let (ticket, id, _) = state.select(0, &snapshot, "head").unwrap();
        let detail: DiscussionDetail = serde_json::from_value(serde_json::json!({
            "discussion":{"id":id, "trail_id":"change", "title":"Fixed?", "kind":"review_comment",
                "resolved":true, "message_count":1, "created_at":"", "updated_at":"2026-11-09T00:00:00Z",
                "review_comment_id":"different", "participants":null, "created_by_identity":null,
                "resolved_by_identity":null, "review_comment":null},
            "messages":[{"id":"m","author":"Reader", "identity":null,"created_at":"", "body":"Keep", "replies":null}], "event_cursor":"6"
        })).unwrap();
        assert!(state.finish_thread(&ticket, Some((&snapshot, "head")), Ok(detail)));
        assert!(!state.visible()[0].1.resolved);
        assert!(matches!(&state.thread, Load::Loaded(d) if d.messages[0].body == "Keep"));
    }

    // Each render only checks that the state draws without panicking.
    #[gpui_kit::test]
    fn an_install_drops_reads_and_each_load_state_renders(cx: &mut TestAppContext) {
        let (window, workbench) = offline_workbench(cx);
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.install(entire_review(), vec![], cx);
                app.inspector_visible = true;
                app.context_kind = crate::review_panels::ContextKind::Comments;
                assert!(matches!(app.conversation.list, Load::NotLoaded));
            });
            window.render_frame(cx);
            workbench.update(cx, |app, cx| {
                // The offline services cannot read findings, so the read fails visibly.
                app.load_conversation(cx);
                assert!(matches!(app.conversation.list, Load::Loading));
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, _| {
                assert!(
                    matches!(&app.conversation.list, Load::Failed(e) if e.starts_with("Could not read findings")),
                );
            });
            window.render_frame(cx);
        })
        .unwrap();
        let ticket = cx
            .update_window(window, |_, _, cx| {
                workbench.update(cx, |app, cx| {
                    let snapshot = app.active.as_ref().unwrap().snapshot.id.clone();
                    let ticket = app.conversation.begin(&snapshot, &"b".repeat(40));
                    // A refresh installs the same snapshot on the same head and reads again.
                    app.install(entire_review(), vec![], cx);
                    assert!(ticket.cancel.cancelled());
                    assert!(matches!(app.conversation.list, Load::Loading));
                    assert_eq!(app.active.as_ref().unwrap().snapshot.id, snapshot);
                    let shown = Some((&snapshot, "b".repeat(40)));
                    let shown = shown.as_ref().map(|(id, head)| (*id, head.as_str()));
                    assert!(!app.conversation.finish(&ticket, shown, Ok(loaded())));
                    let fresh = app.conversation.begin(&snapshot, &"b".repeat(40));
                    assert!(app.conversation.finish(&fresh, shown, Ok(loaded())));
                    assert!(app.conversation.select(0, &snapshot, &"b".repeat(40)).is_some());
                    let messages: DiscussionDetail = serde_json::from_value(serde_json::json!({
                        "discussion": {
                            "id": "discussion_1", "trail_id": "change", "title": "", "kind": "review_comment",
                            "resolved": false, "message_count": 2, "created_at": "", "updated_at": "",
                            "last_message_at": null, "last_message_author": null, "participants": null,
                            "etag": null, "created_by": null, "created_by_identity": null, "resolved_by": null,
                            "resolved_by_identity": null, "resolved_at": null, "review_comment_id": "finding_1",
                            "review_comment": null
                        },
                        "messages": [{"id": "m", "etag": null, "author": "alice", "identity": null,
                            "created_at": "2026-11-08T00:00:00Z", "body": "Agreed.",
                            "replies": [{"id": "r", "author": "", "identity": null,
                                "created_at": "2026-11-08T00:00:00Z", "body": "Fixed."}]}],
                        "event_cursor": "1"
                    }))
                    .unwrap();
                    app.conversation.thread = Load::Loaded(messages);
                    fresh
                })
            })
            .unwrap();
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
        assert!(!ticket.cancel.cancelled());
    }

    #[gpui_kit::test]
    fn hidden_finding_expands_only_without_a_discussion_read(cx: &mut TestAppContext) {
        use crate::app::{
            context_panel_test::assert_visible_focus, rich_ownership_test::rooted_workbench,
        };
        use gpui_kit::{ScrollDelta, point, px, size};
        cx.update(crate::commands::bind);
        for local in [true, false] {
            let (app, v) = rooted_workbench(cx);
            v.simulate_resize(size(px(900.), px(620.)));
            v.update(|w, c| {
                let mut entries = loaded();
                if local {
                    entries.rows[0].discussion_id = None;
                }
                entries.rows.extend(discussions(12).rows);
                app.update(c, |a, c| {
                    a.install(entire_review(), vec![], c);
                    a.inspector_visible = true;
                    a.conversation.list = Load::Loaded(entries);
                    a.choose_kind(crate::review_panels::ContextKind::Comments, w, c);
                });
                w.render_frame(c);
                let list = "overview-scroll-comments";
                let row = ("entire-conversation-row", 0usize);
                for _ in 0..5 {
                    w.press("tab", c);
                }
                assert_visible_focus(w, list, row);
                w.scroll(list, ScrollDelta::Pixels(point(px(0.), px(-800.))), c);
                w.render_frame(c);
                assert!(!w.find(row).visible());
                w.press("enter", c);
                w.render_frame(c);
                let detail = ("entire-detail", 0usize);
                assert_eq!(w.try_find(detail).is_some(), local);
                assert!(matches!(app.read(c).conversation.thread, Load::NotLoaded));
                if local {
                    assert_visible_focus(w, list, row);
                    w.press("f1", c);
                    assert_eq!(app.read(c).panel, crate::app::Panel::Keys);
                    w.press("escape", c);
                    assert_visible_focus(w, list, row);
                    w.press("space", c);
                    assert!(w.try_find(detail).is_none());
                    assert_visible_focus(w, list, row);
                } else {
                    assert_eq!(w.find(list).focused(), Some(true));
                }
            });
        }
    }

    #[gpui_kit::test]
    fn resolved_discussions_reveal_focus_and_keep_panel_navigation(cx: &mut TestAppContext) {
        use crate::{
            app::{
                context_panel_test::assert_visible_focus, rich_ownership_test::rooted_workbench,
            },
            review_panels::ContextKind,
        };
        use gpui_kit::{ScrollDelta, point, px, size};
        let (app, visual) = rooted_workbench(cx);
        visual.simulate_resize(size(px(900.), px(620.)));
        visual.update(|window, cx| {
            let review = entire_review();
            let snapshot = review.snapshot.id.clone();
            let discussions = DiscussionList {
                items: (0..16).map(|index| serde_json::from_value(serde_json::json!({
                    "id": format!("d{index}"), "trail_id": "change", "title": "Fixed?", "kind": "general",
                    "resolved": index != 0, "message_count": 2, "created_at": "", "updated_at": "",
                    "participants": null, "created_by_identity": null, "resolved_by_identity": null, "review_comment": null
                })).unwrap()).collect(),
                has_more: false, event_cursors: vec![],
            };
            let rows = conversation(&FindingList { items: vec![], has_more: false, event_cursors: vec![], versions: vec![] }, &discussions);
            app.update(cx, |a, cx| {
                a.install(review, vec![], cx);
                a.inspector_visible = true;
                a.preferred_widths.overview = 280.;
                a.conversation.list = Load::Loaded(super::Rows { rows, more: false });
                a.choose_kind(ContextKind::Comments, window, cx);
            });
            window.render_frame(cx);
            window.render_frame(cx);
            let list = "overview-scroll-comments";
            let key = |index| format!("resolved-{}-d{index}", snapshot.0);
            // Close, Reload, Authors, Findings, then the unresolved card.
            for _ in 0..5 { window.press("tab", cx); }
            assert_visible_focus(window, list, ("entire-conversation-row", 0usize));
            assert!(window.try_find(key(0)).is_none());
            window.scroll(list, ScrollDelta::Pixels(point(px(0.), px(-500.))), cx);
            for index in 1..=13 {
                window.press("tab", cx);
                assert_visible_focus(window, list, key(index));
            }
            let detail = ("entire-detail", 13usize);
            assert!(window.try_find(detail).is_none());
            window.press("enter", cx);
            window.render_frame(cx);
            assert!(window.try_find(detail).is_some());
            assert_visible_focus(window, list, key(13));
            window.press("space", cx);
            window.simulate_next_frame(cx);
            window.render_frame(cx);
            assert!(window.try_find(detail).is_none());
            assert_visible_focus(window, list, key(13));
            for index in (1..13).rev() {
                window.press("shift-tab", cx);
                assert_visible_focus(window, list, key(index));
            }
            window.press("right", cx);
            assert_eq!(app.read(cx).shown_kind(), ContextKind::Checks);
            assert!(app.read(cx).context_selector.is_focused(window));
            window.press("left", cx);
            assert_eq!(app.read(cx).shown_kind(), ContextKind::Comments);
            assert!(app.read(cx).context_selector.is_focused(window));
            assert!(window.try_find(("entire-detail", 1usize)).is_none());
        });
    }

    fn discussion_list(n: usize) -> DiscussionList {
        DiscussionList {
            items: (0..n).map(|i| serde_json::from_value(serde_json::json!({
                "id": format!("d{i}"), "trail_id":"change", "title":"Fixed?", "kind":"general",
                "resolved":true, "message_count":1, "created_at":"", "updated_at":"2026-11-09T00:00:00Z",
                "participants":null,"created_by_identity":null,"resolved_by_identity":null,"review_comment":null
            })).unwrap()).collect(),
            has_more:false, event_cursors:vec![],
        }
    }

    fn discussions(n: usize) -> super::Rows {
        let list = discussion_list(n);
        let rows = conversation(
            &FindingList {
                items: vec![],
                has_more: false,
                event_cursors: vec![],
                versions: vec![],
            },
            &list,
        );
        super::Rows { rows, more: false }
    }

    #[test]
    fn only_strictly_newer_discussion_details_replace_the_summary() {
        let snapshot = SnapshotId("review".into());
        let previous = Some("2026-11-09T00:00:00.1Z");
        let details = [
            ("2026-11-09T01:00:00.100000001+01:00", true),
            ("2026-11-08T19:00:00.11-05:00", true),
            ("2026-11-09T01:00:00.100+01:00", false),
            ("2026-11-09T01:00:00.099999999+01:00", false),
            ("2026-11-10T00:00:00", false),
            ("2026-11-10X00:00:00Z", false),
            ("2026-11-10T00:00:00+24:00", false),
            ("2026-11-10T00:00:00Zextra", false),
            ("2026-11-31T00:00:00Z", false),
            ("2026-11-09 00:00:00.2Z", true),
        ];
        let at = "2026-11-09T01:00:00.1+01:00";
        for (previous, updated, newer) in details
            .into_iter()
            .map(|(updated, newer)| (previous, updated, newer))
            .chain([
                (Some("2026-11-09 00:00:00.100000001Z"), at, false),
                (Some("invalid"), at, false),
                (None, at, true),
            ])
        {
            let mut state = super::Conversation::default();
            let mut rows = discussions(1);
            rows.rows[0].discussion_updated_at = previous.map(String::from);
            state.list = Load::Loaded(rows);
            let (ticket, _, _) = state.select(0, &snapshot, "head").unwrap();
            let mut discussion = discussion_list(1).items.remove(0);
            discussion.updated_at = updated.into();
            discussion.resolved = false;
            discussion.message_count = 2;
            let detail = DiscussionDetail {
                discussion,
                messages: vec![],
                event_cursor: "next".into(),
            };
            assert!(state.finish_thread(&ticket, Some((&snapshot, "head")), Ok(detail)));
            let row = state.visible()[0].1;
            assert_eq!(row.resolved, !newer, "{updated}");
            assert_eq!(row.message_count, if newer { 2 } else { 1 }, "{updated}");
            assert_eq!(
                row.discussion_updated_at.as_deref(),
                if newer { Some(updated) } else { previous }
            );
        }
    }

    #[gpui_kit::test]
    fn same_head_refresh_stays_lazy_on_untouched_resumed_or_unrelated_reviews(
        cx: &mut TestAppContext,
    ) {
        use crate::app::rich_ownership_test::{Offline, rooted_workbench};
        use diffz_core::provider::OpenRequest;
        use std::sync::Arc;

        let (app, visual) = rooted_workbench(cx);
        let review = entire_review();
        visual.update(|_, cx| app.update(cx, |a, cx| a.install(review.clone(), vec![], cx)));
        // Resume of the active ID continues the existing reader without a read.
        let mut saved = review.clone();
        saved.snapshot.id.0.push_str("-saved");
        let mut other = saved.clone();
        other.snapshot.remote.as_mut().unwrap().pr += 1;
        for (request, next) in [
            (OpenRequest::Fixture("Untouched".into()), review),
            (OpenRequest::Resume(saved.snapshot.id.clone()), saved),
            (OpenRequest::Fixture("Another Change".into()), other),
        ] {
            visual.update(|_, cx| {
                app.update(cx, |a, cx| {
                    a.services = Arc::new(Offline {
                        next: Some(next),
                        discussions: Some(discussion_list(1)),
                    });
                    let active = a.active.as_mut().unwrap();
                    active.view_ack = active.view.revision;
                    let refresh = !matches!(request, OpenRequest::Resume(_));
                    a.open(request, refresh, cx);
                    assert!(a.loading);
                })
            });
            visual.run_until_parked();
            visual.update(|_, cx| {
                app.update(cx, |a, _| {
                    assert!(!a.loading && a.offered.is_none());
                    assert!(matches!(a.conversation.list, Load::NotLoaded));
                    // The next transition must not inherit this review's opt-in.
                    a.conversation.list = Load::Loaded(discussions(1));
                })
            });
        }
    }

    #[gpui_kit::test]
    fn same_head_refresh_reopens_the_discussion_and_retires_old_reads(cx: &mut TestAppContext) {
        use crate::app::rich_ownership_test::{Offline, rooted_workbench};
        use crate::review_panels::ContextKind;
        use diffz_core::provider::OpenRequest;
        use std::sync::Arc;

        let (app, visual) = rooted_workbench(cx);
        let review = entire_review();
        let id = review.snapshot.id.clone();
        let head = review.snapshot.remote.as_ref().unwrap().head.as_str();
        let key = format!("resolved-{}-d0", id.0);
        let mut reopened = discussion_list(1);
        reopened.items[0].resolved = false;
        reopened.items[0].updated_at = "2026-11-10T00:00:00Z".into();
        let refresh = |a: &mut super::Workbench, cx: &mut gpui_kit::Context<super::Workbench>| {
            let active = a.active.as_mut().unwrap();
            active.view_ack = active.view.revision;
            a.open(OpenRequest::Fixture("Change".into()), true, cx);
            assert!(a.loading, "{}", a.status);
        };
        visual.update(|window, cx| {
            app.update(cx, |a, cx| {
                a.services = Arc::new(Offline {
                    next: Some(review.clone()),
                    discussions: Some(discussion_list(1)),
                });
                a.install(review.clone(), vec![], cx);
                a.inspector_visible = true;
                a.choose_kind(ContextKind::Comments, window, cx);
                a.load_conversation(cx);
            });
        });
        visual.run_until_parked();
        let detail = visual.update(|window, cx| {
            assert!(app.read(cx).conversation.visible()[0].1.resolved);
            window.render_frame(cx);
            for _ in 0..5 {
                window.press("tab", cx);
            }
            crate::app::context_panel_test::assert_visible_focus(
                window,
                "overview-scroll-comments",
                key.clone(),
            );
            app.update(cx, |a, cx| {
                let (ticket, _, _) = a.conversation.select(0, &id, head).unwrap();
                a.services = Arc::new(Offline {
                    next: Some(review.clone()),
                    discussions: Some(reopened),
                });
                refresh(a, cx);
                ticket
            })
        });
        visual.run_until_parked();
        let old_list = visual.update(|window, cx| {
            window.render_frame(cx);
            assert!(detail.cancel.cancelled());
            assert!(app.read(cx).context_selector.is_focused(window));
            assert!(window.try_find(key).is_none());
            assert!(
                window
                    .try_find(("entire-conversation-row", 0usize))
                    .is_some()
            );
            app.update(cx, |a, cx| {
                let state = &mut a.conversation;
                assert!(!state.visible()[0].1.resolved);
                assert!(!state.is_selected(&id, 0));
                assert!(matches!(state.thread, Load::NotLoaded));
                state.select(0, &id, head).unwrap();
                let stale = DiscussionDetail {
                    discussion: discussion_list(1).items.remove(0),
                    messages: vec![],
                    event_cursor: "old".into(),
                };
                assert!(!state.finish_thread(&detail, Some((&id, head)), Ok(stale)));
                let pending = state.begin(&id, head);
                refresh(a, cx);
                pending
            })
        });
        visual.run_until_parked();
        visual.update(|_, cx| {
            app.update(cx, |a, _| {
                assert!(old_list.cancel.cancelled());
                assert!(
                    !a.conversation
                        .finish(&old_list, Some((&id, head)), Ok(discussions(1)))
                );
                assert!(!a.conversation.visible()[0].1.resolved);
            })
        });
    }

    #[gpui_kit::test]
    fn newer_detail_reopens_in_place_and_long_messages_cannot_fold_offscreen(
        cx: &mut TestAppContext,
    ) {
        use crate::app::{
            context_panel_test::assert_visible_focus, rich_ownership_test::rooted_workbench,
        };
        use crate::review_panels::ContextKind;
        use gpui_kit::{px, size};
        for (updated, reopened, wheel) in [
            ("2026-11-09T01:00:00.1+01:00", true, false),
            ("2026-11-09T01:00:00+02:00", false, false),
            ("2026-11-09T01:00:00.1+01:00", true, true),
        ] {
            let (app, visual) = rooted_workbench(cx);
            visual.simulate_resize(size(px(900.), px(620.)));
            visual.update(|w, cx| {
                let review = entire_review();
                let snapshot = review.snapshot.id.clone();
                let head = review.snapshot.remote.as_ref().unwrap().head.clone();
                app.update(cx, |a, cx| {
                    a.install(review, vec![], cx);
                    a.inspector_visible = true;
                    a.preferred_widths.overview = 280.;
                    a.conversation.list = Load::Loaded(discussions(if wheel { 20 } else { 1 }));
                    a.choose_kind(ContextKind::Comments, w, cx);
                });
                w.render_frame(cx);
                let list = "overview-scroll-comments";
                let key = format!("resolved-{}-d0", snapshot.0);
                for _ in 0..5 { w.press("tab", cx); }
                assert_visible_focus(w, list, key.clone());
                let opener = w.focused(cx).unwrap();
                w.press("enter", cx);
                let away = wheel.then(|| {
                    use gpui_kit::{ScrollDelta, point};
                    w.render_frame(cx);
                    w.scroll(list, ScrollDelta::Pixels(point(px(0.), px(-440.))), cx);
                    w.render_frame(cx);
                    assert!(!w.find(key.clone()).visible());
                    w.find(key.clone()).bounds().top()
                });
                app.update(cx, |a, cx| {
                    let state = &mut a.conversation;
                    let ticket = state.ticket(&snapshot, &head, state.thread_cancel.clone());
                    let mut detail: DiscussionDetail = serde_json::from_value(serde_json::json!({
                        "discussion":{"id":"other", "trail_id":"change", "title":"Fixed?", "kind":"general",
                        "resolved":false, "message_count":1, "created_at":"", "updated_at":updated,
                        "participants":null,"created_by_identity":null,"resolved_by_identity":null,"review_comment":null},
                        "messages":[{"id":"m","author":"Reader", "identity":null,"created_at":"", "body":"A long discussion. ".repeat(200), "replies":null}], "event_cursor":"6"
                    })).unwrap();
                    assert!(!state.finish_thread(&ticket, Some((&snapshot, &head)), Ok(detail.clone())));
                    detail.discussion.id = "d0".into();
                    assert!(state.finish_thread(&ticket, Some((&snapshot, &head)), Ok(detail)));
                    cx.notify();
                });
                w.render_frame(cx);
                w.render_frame(cx);
                assert!(opener.is_focused(w));
                assert_eq!(w.try_find(key.clone()).is_none(), reopened);
                let detail = ("entire-detail", 0usize);
                assert!(w.try_find(detail).is_some());
                if let Some(top) = away {
                    let card = ("entire-conversation-row", 0usize);
                    assert!(!w.find(card).visible());
                    // Replacing the disclosure adds the card's one-pixel border.
                    assert!((w.find(card).bounds().top() - top).abs() <= px(1.));
                    w.press("space", cx);
                    w.render_frame(cx);
                    assert!(w.try_find(detail).is_some());
                    assert_eq!(w.find(list).focused(), Some(true));
                    w.press("home", cx);
                    assert_visible_focus(w, list, card);
                } else if reopened {
                    let card = ("entire-conversation-row", 0usize);
                    assert_visible_focus(w, list, card);
                    w.press("space", cx);
                    w.render_frame(cx);
                    assert!(w.try_find(detail).is_none());
                    assert!(w.try_find(key).is_none());
                    assert_visible_focus(w, list, card);
                } else {
                    assert_visible_focus(w, list, key.clone());
                    w.press("pagedown", cx);
                    w.press("pagedown", cx);
                    assert!(!w.find(key).visible());
                    assert_eq!(w.find(list).focused(), Some(true));
                    w.press("space", cx);
                    w.render_frame(cx);
                    assert!(w.try_find(detail).is_some());
                }
            });
        }
    }

    #[gpui_kit::test]
    fn entire_pager_moves_from_last_disclosure_to_first_on_next_page(cx: &mut TestAppContext) {
        discussion_pager(cx, false);
    }

    #[gpui_kit::test]
    fn entire_pager_clicks_focus_the_first_discussion_on_each_page(cx: &mut TestAppContext) {
        discussion_pager(cx, true);
    }

    fn discussion_pager(cx: &mut TestAppContext, pointer: bool) {
        use crate::app::{
            context_panel_test::assert_visible_focus, rich_ownership_test::rooted_workbench,
        };
        use crate::review_panels::ContextKind;
        use gpui_kit::{px, size};
        let (app, visual) = rooted_workbench(cx);
        visual.simulate_resize(size(px(900.), px(620.)));
        visual.update(|w, cx| {
            let review = entire_review();
            let snapshot = review.snapshot.id.clone();
            app.update(cx, |a, cx| {
                a.install(review, vec![], cx);
                a.inspector_visible = true;
                a.preferred_widths.overview = 280.;
                a.conversation.list = Load::Loaded(discussions(if pointer { 40 } else { 25 }));
                a.choose_kind(ContextKind::Comments, w, cx);
            });
            w.render_frame(cx);
            for _ in 0..5 {
                w.press("tab", cx);
            }
            let opener = |i| format!("resolved-{}-d{i}", snapshot.0);
            let top = w.find(opener(0)).bounds().top();
            for (i, button) in [
                (20usize, "entire-conversation-next"),
                (0, "entire-conversation-prev"),
            ] {
                w.press("end", cx);
                if pointer {
                    w.click(button, cx);
                } else {
                    w.press("tab", cx);
                    w.press("enter", cx);
                }
                w.render_frame(cx);
                w.simulate_next_frame(cx);
                w.render_frame(cx);
                assert_eq!(app.read(cx).conversation.page, i / 20);
                assert_eq!(w.find(opener(i)).bounds().top(), top);
                assert_visible_focus(w, "overview-scroll-comments", opener(i));
                w.press("enter", cx);
                assert!(w.try_find(("entire-detail", i)).is_some());
                w.press("space", cx);
            }
        });
    }

    fn placed(snapshot: &Snapshot) -> super::Rows {
        let head = "b".repeat(40);
        let finding = |id: &str, review: &str| {
            serde_json::json!({
                "id": id, "trail_id": "change", "review_id": review, "code_version_id": "v",
                "title": id, "body": "Body", "severity": "high", "status": "open",
                "stale_outcome": "current", "actor_identity": {"kind": "agent"},
                "location": {"granularity": "line", "file_path": "new.txt", "start_line": 1,
                    "end_line": 1, "selected_text": "checked"},
                "created_at": "2026-11-08T00:00:00Z", "updated_at": "2026-11-08T00:00:00Z"
            })
        };
        let findings: FindingList = serde_json::from_value(serde_json::json!({
            "items": [finding("on head", "review"), finding("on an older head", "older")],
            "has_more": false, "event_cursors": [],
            "versions": [
                {"review_id": "review", "code_version_id": "v", "head_sha": head},
                {"review_id": "older", "code_version_id": "v", "head_sha": "d".repeat(40)}
            ]
        }))
        .unwrap();
        let discussions = DiscussionList {
            items: vec![],
            has_more: false,
            event_cursors: vec![],
        };
        let mut rows = conversation(&findings, &discussions);
        place_rows(&mut rows, &findings.versions, snapshot, &head);
        super::Rows { rows, more: false }
    }

    #[test]
    fn stale_versions_follow_the_latest_activity_in_each_group() {
        let mut rows = loaded().rows;
        rows.truncate(1);
        rows.resize(3, rows[0].clone());
        for (row, (version, day)) in rows.iter_mut().zip([("a", 2), ("z", 1), ("z", 3)]) {
            row.finding.as_mut().unwrap().code_version_id = version.into();
            row.last_activity = format!("2026-11-0{day}T00:00:00Z");
        }
        let mut grouped = rows.iter().enumerate().collect::<Vec<_>>();
        super::group_stale(&mut grouped);
        assert_eq!(
            grouped.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            [1, 2, 0]
        );
    }

    #[gpui_kit::test]
    fn stale_findings_stay_off_the_diff_even_when_expanded(cx: &mut TestAppContext) {
        use crate::app::rich_ownership_test::rooted_workbench;
        use crate::review_panels::ContextKind;
        use diffz_core::discussion::FindingFilter;
        let (app, v) = rooted_workbench(cx);
        v.update(|w, c| {
            app.update(c, |a, c| {
                let review = entire_review();
                let mut entries = placed(&review.snapshot);
                for row in &mut entries.rows {
                    row.finding.as_mut().unwrap().stale_outcome = "stale".into();
                }
                a.install(review, vec![], c);
                a.inspector_visible = true;
                a.conversation.list = Load::Loaded(entries);
                a.conversation.findings = FindingFilter::All;
                a.choose_kind(ContextKind::Comments, w, c);
            });
            w.render_frame(c);
            assert!(w.try_find(("entire-conversation-row", 0usize)).is_none());
            w.click("stale-findings", c);
            w.render_frame(c);
            assert!(w.try_find(("entire-conversation-row", 0usize)).is_some());
            assert!(app.read(c).conversation.annotations().is_empty());
            w.click("stale-findings", c);
            w.render_frame(c);
            assert!(w.try_find(("entire-conversation-row", 0usize)).is_none());
        });
    }

    #[gpui_kit::test]
    fn a_placed_finding_marks_its_line_and_toggling_it_moves_no_rows(cx: &mut TestAppContext) {
        let (window, workbench) = offline_workbench(cx);
        let head = "b".repeat(40);
        let entire = |app: &crate::app::Workbench| -> Vec<String> {
            app.annotations
                .iter()
                .filter(|n| n.source == SOURCE)
                .map(|n| n.title.clone())
                .collect()
        };
        let marked = |app: &crate::app::Workbench| {
            app.viewport
                .as_ref()
                .unwrap()
                .borrow()
                .markers
                .severity((Side::Right, 1))
                .is_some()
        };
        let rows = |app: &crate::app::Workbench| -> Vec<(usize, f32, f32)> {
            let v = app.viewport.as_ref().unwrap().borrow();
            v.last
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .map(|r| (r.index, r.y, r.row.height))
                .collect()
        };
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                use crate::review_panels::ContextKind::{Annotations, Comments};
                app.install(entire_review(), vec![], cx);
                assert_eq!(app.kind_count(Comments), Some(0));
                assert_eq!(app.kind_count(Annotations), Some(0));
                let snapshot = app.active.as_ref().unwrap().snapshot.clone();
                let ticket = app.conversation.begin(&snapshot.id, &head);
                assert!(app.conversation.finish(
                    &ticket,
                    Some((&snapshot.id, head.as_str())),
                    Ok(placed(&snapshot))
                ));
                app.merge_annotations();
                assert_eq!(app.kind_count(Comments), Some(0));
                assert_eq!(app.kind_count(Annotations), Some(1));
                assert_eq!(entire(app), ["on head"]);
                assert!(marked(app));
            });
            window.render_frame(cx);
        })
        .unwrap();
        let before = cx
            .update_window(window, |_, _, cx| rows(workbench.read(cx)))
            .unwrap();
        assert!(!before.is_empty());
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.toggle_finding_marks(cx);
                assert!(entire(app).is_empty());
                assert!(!marked(app));
            });
            window.render_frame(cx);
        })
        .unwrap();
        let hidden = cx
            .update_window(window, |_, _, cx| rows(workbench.read(cx)))
            .unwrap();
        assert_eq!(before, hidden);
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.toggle_finding_marks(cx);
                assert!(marked(app));
                // The findings filter hides findings, and their marks with them.
                app.conversation.findings = diffz_core::discussion::FindingFilter::OpenCurrent;
                app.conversation.authors = diffz_core::discussion::AuthorFilter::People;
                app.merge_annotations();
                assert!(entire(app).is_empty());
                app.conversation.authors = diffz_core::discussion::AuthorFilter::All;
                app.merge_annotations();
                assert_eq!(entire(app), ["on head"]);
            });
            window.render_frame(cx);
        })
        .unwrap();
        let shown = cx
            .update_window(window, |_, _, cx| rows(workbench.read(cx)))
            .unwrap();
        assert_eq!(before, shown);
    }
}
