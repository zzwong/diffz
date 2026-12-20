//! Pull request artifacts state, bounded in-memory cache, and lazy loaders.
//!
//! Artifacts are fetched on demand when the user selects the Artifacts tab on a
//! GitHub pull request, never persisted to SQLite, and cancelled immediately on
//! review switch or leaving to Home.

use super::{Workbench, conversation::Load};
use crate::media::{ArtifactMedia, Description, ImageKey, ImageState, Part};
use diffz_core::{
    domain::{RemoteTarget, SnapshotId},
    pr_artifacts::{
        ArtifactDetailPage, ArtifactKind, ArtifactList, ArtifactSummary, ArtifactVersion,
        CommitMatch, commit_match, default_version, is_github_pr,
    },
    provider::Cancellation,
};
use gpui_kit::{AppContext, Context, Window};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

const MAX_CACHED_PRS: usize = 8;
const MAX_CACHE_BYTES: usize = 4 * 1024 * 1024;
/// Upper bound on retained body bytes across one artifact's paginated revision history.
const MAX_ACTIVE_DETAIL_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ArtifactPrKey {
    account: String,
    host: String,
    owner: String,
    name: String,
    pr: u64,
    head: String,
}

impl ArtifactPrKey {
    pub(crate) fn from_target(target: &RemoteTarget) -> Option<Self> {
        if !is_github_pr(target) {
            return None;
        }
        Some(Self {
            account: target.account.clone(),
            host: target.repository.host.clone(),
            owner: target.repository.owner.clone(),
            name: target.repository.name.clone(),
            pr: target.pr,
            head: target.head.clone(),
        })
    }

    pub(crate) fn same_pr(&self, other: &Self) -> bool {
        self.account == other.account
            && self.host == other.host
            && self.owner == other.owner
            && self.name == other.name
            && self.pr == other.pr
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ArtifactDetailState {
    pub number: u64,
    pub artifact: ArtifactSummary,
    /// Deduplicated by `version`, newest-first.
    pub versions: Vec<ArtifactVersion>,
    pub has_next_page: bool,
    pub next_page: u32,
    pub loading_more: bool,
    pub load_more_error: Option<String>,
}

impl ArtifactDetailState {
    fn from_page(page: ArtifactDetailPage, keep_version: Option<u64>) -> Self {
        let mut versions = page.versions;
        versions.sort_by_key(|a| std::cmp::Reverse(a.version));
        versions.dedup_by_key(|v| v.version);
        let mut state = Self {
            number: page.artifact.number,
            artifact: page.artifact,
            versions,
            has_next_page: page.has_next_page,
            next_page: page.page.saturating_add(1),
            loading_more: false,
            load_more_error: None,
        };
        state.trim_bodies(keep_version);
        state
    }

    fn merge_page(&mut self, page: ArtifactDetailPage, keep_version: Option<u64>) {
        self.artifact = page.artifact;
        for v in page.versions {
            if !self
                .versions
                .iter()
                .any(|existing| existing.version == v.version)
            {
                self.versions.push(v);
            }
        }
        self.versions.sort_by_key(|a| std::cmp::Reverse(a.version));
        self.has_next_page = page.has_next_page;
        self.next_page = page.page.saturating_add(1);
        self.loading_more = false;
        self.load_more_error = None;
        self.trim_bodies(keep_version);
    }

    /// Keep accumulated revision history within [`MAX_ACTIVE_DETAIL_BYTES`], preserving
    /// the selected revision and its immediate predecessor whenever possible.
    fn trim_bodies(&mut self, keep_version: Option<u64>) {
        if !self.versions.is_empty() && self.artifact.body.is_some() {
            // Revision entries carry the body; drop the duplicate summary copy.
            self.artifact.body = None;
        }
        let mut total = self.retained_bytes();
        if total <= MAX_ACTIVE_DETAIL_BYTES {
            return;
        }
        let protected_primary = keep_version.or_else(|| self.latest_version());
        let protected_prev = protected_primary.and_then(|cur| {
            self.versions
                .iter()
                .find(|v| v.version < cur)
                .map(|v| v.version)
        });
        // First drop oldest versions that are neither the active revision nor its predecessor.
        for v in self.versions.iter_mut().rev() {
            if total <= MAX_ACTIVE_DETAIL_BYTES {
                return;
            }
            if Some(v.version) != protected_primary
                && Some(v.version) != protected_prev
                && let Some(body) = v.body.take()
            {
                total = total.saturating_sub(body.len());
                v.body_truncated = true;
            }
        }
        // If still over budget, trim remaining oldest non-primary versions.
        for v in self.versions.iter_mut().rev() {
            if total <= MAX_ACTIVE_DETAIL_BYTES {
                return;
            }
            if Some(v.version) != protected_primary
                && let Some(body) = v.body.take()
            {
                total = total.saturating_sub(body.len());
                v.body_truncated = true;
            }
        }
        // Finally trim even the primary version if still over budget.
        for v in self.versions.iter_mut().rev() {
            if total <= MAX_ACTIVE_DETAIL_BYTES {
                return;
            }
            if let Some(body) = v.body.take() {
                total = total.saturating_sub(body.len());
                v.body_truncated = true;
            }
        }
    }

    fn retained_bytes(&self) -> usize {
        let summary = self.artifact.body.as_ref().map_or(0, |b| b.len());
        let versions: usize = self
            .versions
            .iter()
            .map(|v| v.body.as_ref().map_or(0, |b| b.len()))
            .sum();
        summary + versions
    }

    pub(crate) fn latest_version(&self) -> Option<u64> {
        self.versions.first().map(|v| v.version)
    }
}

fn list_retained_bytes(list: &ArtifactList) -> usize {
    list.items
        .iter()
        .map(|i| i.body.as_ref().map_or(0, |b| b.len()))
        .sum()
}

#[derive(Default)]
struct CachedPr {
    list: Option<ArtifactList>,
    details: HashMap<u64, ArtifactDetailState>,
}

impl CachedPr {
    fn bytes(&self) -> usize {
        let list = self.list.as_ref().map_or(0, list_retained_bytes);
        let details: usize = self
            .details
            .values()
            .map(ArtifactDetailState::retained_bytes)
            .sum();
        list + details
    }
}

#[derive(Default)]
pub(crate) struct ArtifactCache {
    order: VecDeque<ArtifactPrKey>,
    entries: HashMap<ArtifactPrKey, CachedPr>,
}

impl ArtifactCache {
    fn touch(&mut self, key: &ArtifactPrKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
    }

    fn total_bytes(&self) -> usize {
        self.entries.values().map(CachedPr::bytes).sum()
    }

    fn enforce_bounds(&mut self, keep_key: Option<&ArtifactPrKey>, keep_number: Option<u64>) {
        while self.entries.len() > MAX_CACHED_PRS {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if keep_key == Some(&oldest) && self.order.is_empty() {
                self.order.push_back(oldest);
                break;
            }
            self.entries.remove(&oldest);
        }
        while self.total_bytes() > MAX_CACHE_BYTES {
            if let Some(pos) = self.order.iter().position(|k| keep_key != Some(k))
                && let Some(evict) = self.order.remove(pos)
            {
                self.entries.remove(&evict);
                continue;
            }
            // Only the active PR remains; evict other artifact details first, then
            // drop the cached list or active entry so total_bytes never exceeds MAX_CACHE_BYTES.
            if let Some(active_key) = keep_key
                && let Some(entry) = self.entries.get_mut(active_key)
            {
                if let Some(&other_num) =
                    entry.details.keys().find(|&&num| keep_number != Some(num))
                {
                    entry.details.remove(&other_num);
                    continue;
                }
                if keep_number.is_some() && entry.list.take().is_some() {
                    continue;
                }
                if let Some(num) = keep_number
                    && entry.details.remove(&num).is_some()
                {
                    continue;
                }
                if entry.list.take().is_some() {
                    continue;
                }
            }
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
                continue;
            }
            break;
        }
    }

    pub(crate) fn get_list(&mut self, key: &ArtifactPrKey) -> Option<ArtifactList> {
        let list = self.entries.get(key)?.list.clone()?;
        self.touch(key);
        Some(list)
    }

    pub(crate) fn put_list(&mut self, key: ArtifactPrKey, list: ArtifactList) {
        if list_retained_bytes(&list) > MAX_CACHE_BYTES {
            return;
        }
        self.touch(&key);
        self.entries.entry(key.clone()).or_default().list = Some(list);
        self.enforce_bounds(Some(&key), None);
    }

    pub(crate) fn get_detail(
        &mut self,
        key: &ArtifactPrKey,
        number: u64,
    ) -> Option<ArtifactDetailState> {
        let detail = self.entries.get(key)?.details.get(&number)?.clone();
        self.touch(key);
        Some(detail)
    }

    pub(crate) fn put_detail(&mut self, key: ArtifactPrKey, detail: ArtifactDetailState) {
        if detail.retained_bytes() > MAX_CACHE_BYTES {
            return;
        }
        let number = detail.number;
        self.touch(&key);
        self.entries
            .entry(key.clone())
            .or_default()
            .details
            .insert(number, detail);
        self.enforce_bounds(Some(&key), Some(number));
    }

    pub(crate) fn invalidate(&mut self, key: &ArtifactPrKey) {
        self.entries.remove(key);
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
    }
}

#[derive(Clone)]
pub(crate) struct ArtifactTicket {
    generation: u64,
    detail_seq: u64,
    snapshot: SnapshotId,
    head: String,
    pub cancel: Cancellation,
}

pub(crate) struct ActiveRevision<'a> {
    pub number: u64,
    pub version: Option<u64>,
    pub latest_version: Option<u64>,
    pub kind: &'a ArtifactKind,
    pub name: &'a str,
    pub body: Option<&'a Arc<str>>,
    pub body_bytes: usize,
    pub body_truncated: bool,
    pub commit_oid: Option<&'a str>,
    pub actor: Option<&'a str>,
    pub timestamp: &'a str,
}

#[derive(Default)]
pub(crate) struct ArtifactsState {
    generation: u64,
    detail_seq: u64,
    list_cancel: Cancellation,
    detail_cancel: Cancellation,
    pub list: Load<ArtifactList>,
    pub selected_number: Option<u64>,
    /// Explicit historical/current version chosen by the user; preserved across
    /// pagination and re-renders.
    pub selected_version: Option<u64>,
    pub compare_previous: bool,
    pub show_html_source: bool,
    pub detail: Load<ArtifactDetailState>,
    pub cache: ArtifactCache,
}

impl Drop for ArtifactsState {
    fn drop(&mut self) {
        self.list_cancel.cancel();
        self.detail_cancel.cancel();
    }
}

impl ArtifactsState {
    /// Reset the open review's view state without discarding the bounded cross-PR cache.
    pub fn reset(&mut self) {
        self.list_cancel.cancel();
        self.detail_cancel.cancel();
        self.generation += 1;
        self.detail_seq += 1;
        self.list = Load::NotLoaded;
        self.detail = Load::NotLoaded;
        self.selected_number = None;
        self.selected_version = None;
        self.compare_previous = false;
        self.show_html_source = false;
    }

    /// Stop any in-flight list/detail/pagination read without discarding already-loaded data.
    pub fn cancel_in_flight(&mut self) -> bool {
        let mut cancelled = false;
        if matches!(self.list, Load::Loading) {
            self.list_cancel.cancel();
            self.generation += 1;
            self.list = Load::NotLoaded;
            self.detail_cancel.cancel();
            self.detail_seq += 1;
            self.detail = Load::NotLoaded;
            self.selected_number = None;
            self.selected_version = None;
            cancelled = true;
        }
        if matches!(self.detail, Load::Loading) {
            self.detail_cancel.cancel();
            self.detail_seq += 1;
            self.detail = Load::NotLoaded;
            cancelled = true;
        } else if let Load::Loaded(detail) = &mut self.detail
            && detail.loading_more
        {
            self.detail_cancel.cancel();
            self.detail_seq += 1;
            detail.loading_more = false;
            cancelled = true;
        }
        cancelled
    }

    pub fn wanted(&self) -> bool {
        !matches!(self.list, Load::NotLoaded)
    }

    fn current(&self, ticket: &ArtifactTicket, shown: Option<(&SnapshotId, &str)>) -> bool {
        ticket.generation == self.generation
            && shown == Some((&ticket.snapshot, ticket.head.as_str()))
            && !ticket.cancel.cancelled()
    }

    pub fn begin_list(&mut self, snapshot: &SnapshotId, head: &str) -> ArtifactTicket {
        self.reset();
        self.list_cancel = Cancellation::default();
        self.list = Load::Loading;
        ArtifactTicket {
            generation: self.generation,
            detail_seq: self.detail_seq,
            snapshot: snapshot.clone(),
            head: head.into(),
            cancel: self.list_cancel.clone(),
        }
    }

    pub fn finish_list(
        &mut self,
        ticket: &ArtifactTicket,
        shown: Option<(&SnapshotId, &str)>,
        pr_key: Option<ArtifactPrKey>,
        result: Result<ArtifactList, String>,
    ) -> bool {
        if !self.current(ticket, shown) || !matches!(self.list, Load::Loading) {
            return false;
        }
        match result {
            Ok(list) => {
                if let Some(key) = pr_key {
                    self.cache.put_list(key, list.clone());
                }
                self.list = Load::Loaded(list);
            }
            Err(err) => {
                self.list = Load::Failed(err);
            }
        }
        true
    }

    pub fn begin_detail(&mut self, snapshot: &SnapshotId, head: &str) -> ArtifactTicket {
        self.detail_cancel.cancel();
        self.detail_seq += 1;
        self.detail_cancel = Cancellation::default();
        self.detail = Load::Loading;
        ArtifactTicket {
            generation: self.generation,
            detail_seq: self.detail_seq,
            snapshot: snapshot.clone(),
            head: head.into(),
            cancel: self.detail_cancel.clone(),
        }
    }

    pub fn begin_load_more(
        &mut self,
        snapshot: &SnapshotId,
        head: &str,
    ) -> Option<(ArtifactTicket, u64, u32)> {
        let Load::Loaded(detail) = &mut self.detail else {
            return None;
        };
        if !detail.has_next_page || detail.loading_more {
            return None;
        }
        let number = detail.number;
        let page = detail.next_page;
        self.detail_cancel.cancel();
        self.detail_seq += 1;
        self.detail_cancel = Cancellation::default();
        detail.loading_more = true;
        detail.load_more_error = None;
        Some((
            ArtifactTicket {
                generation: self.generation,
                detail_seq: self.detail_seq,
                snapshot: snapshot.clone(),
                head: head.into(),
                cancel: self.detail_cancel.clone(),
            },
            number,
            page,
        ))
    }

    pub fn finish_detail(
        &mut self,
        ticket: &ArtifactTicket,
        shown: Option<(&SnapshotId, &str)>,
        pr_key: Option<ArtifactPrKey>,
        result: Result<ArtifactDetailPage, String>,
    ) -> bool {
        if !self.current(ticket, shown)
            || ticket.detail_seq != self.detail_seq
            || !matches!(self.detail, Load::Loading)
        {
            return false;
        }
        match result {
            Ok(page) => {
                let head = shown.map(|(_, h)| h).unwrap_or("");
                let keep = self
                    .selected_version
                    .filter(|ver| page.versions.iter().any(|v| v.version == *ver))
                    .or_else(|| default_version(&page.versions, head));
                let state = ArtifactDetailState::from_page(page, keep);
                self.selected_version = keep;
                if let Some(key) = pr_key {
                    self.cache.put_detail(key, state.clone());
                }
                self.detail = Load::Loaded(state);
                if !self.can_compare_active(head) {
                    self.compare_previous = false;
                }
            }
            Err(err) => {
                self.detail = Load::Failed(err);
            }
        }
        true
    }

    pub fn finish_load_more(
        &mut self,
        ticket: &ArtifactTicket,
        shown: Option<(&SnapshotId, &str)>,
        pr_key: Option<ArtifactPrKey>,
        result: Result<ArtifactDetailPage, String>,
    ) -> bool {
        if !self.current(ticket, shown) || ticket.detail_seq != self.detail_seq {
            return false;
        }
        let Load::Loaded(detail) = &mut self.detail else {
            return false;
        };
        if !detail.loading_more {
            return false;
        }
        match result {
            Ok(page) => {
                detail.merge_page(page, self.selected_version);
                if let Some(key) = pr_key {
                    self.cache.put_detail(key, detail.clone());
                }
                let head = shown.map(|(_, h)| h).unwrap_or("");
                if !self.can_compare_active(head) {
                    self.compare_previous = false;
                }
            }
            Err(err) => {
                detail.loading_more = false;
                detail.load_more_error = Some(err);
            }
        }
        true
    }

    pub fn selected_summary(&self) -> Option<&ArtifactSummary> {
        let Load::Loaded(list) = &self.list else {
            return None;
        };
        let number = self.selected_number?;
        list.items.iter().find(|item| item.number == number)
    }

    /// Resolve the active revision to display: prefers the explicitly selected version
    /// from loaded detail history, falling back to the list summary while detail loads.
    pub fn active_revision(&self, head_oid: &str) -> Option<ActiveRevision<'_>> {
        if let Load::Loaded(detail) = &self.detail
            && Some(detail.number) == self.selected_number
        {
            let latest = detail.latest_version();
            let chosen = self
                .selected_version
                .and_then(|ver| detail.versions.iter().find(|v| v.version == ver))
                .or_else(|| {
                    default_version(&detail.versions, head_oid)
                        .and_then(|ver| detail.versions.iter().find(|v| v.version == ver))
                });
            if let Some(v) = chosen {
                return Some(ActiveRevision {
                    number: detail.number,
                    version: Some(v.version),
                    latest_version: latest,
                    kind: &detail.artifact.kind,
                    name: if v.name.is_empty() {
                        &detail.artifact.name
                    } else {
                        &v.name
                    },
                    body: v.body.as_ref(),
                    body_bytes: v.body_bytes,
                    body_truncated: v.body_truncated,
                    commit_oid: v.commit_oid.as_deref(),
                    actor: v.actor.as_deref().or(detail.artifact.updated_by.as_deref()),
                    timestamp: if v.created_at.is_empty() {
                        &detail.artifact.updated_at
                    } else {
                        &v.created_at
                    },
                });
            }
        }
        let summary = self.selected_summary()?;
        Some(ActiveRevision {
            number: summary.number,
            version: None,
            latest_version: None,
            kind: &summary.kind,
            name: &summary.name,
            body: summary.body.as_ref(),
            body_bytes: summary.body_bytes,
            body_truncated: summary.body_truncated,
            commit_oid: summary.commit_oid.as_deref(),
            actor: summary.updated_by.as_deref().or(summary.creator.as_deref()),
            timestamp: if summary.updated_at.is_empty() {
                &summary.created_at
            } else {
                &summary.updated_at
            },
        })
    }

    /// Whether the currently selected revision and its immediate predecessor both
    /// retain bodies available for bounded textual comparison.
    pub fn can_compare_active(&self, head_oid: &str) -> bool {
        let Some(rev) = self.active_revision(head_oid) else {
            return false;
        };
        if !rev.kind.is_markdown() || rev.body.is_none() {
            return false;
        }
        rev.version
            .and_then(|v| self.previous_version(v))
            .is_some_and(|prev| prev.body.is_some())
    }

    /// Immediately preceding loaded version for bounded textual comparison.
    pub fn previous_version(&self, active_version: u64) -> Option<&ArtifactVersion> {
        let Load::Loaded(detail) = &self.detail else {
            return None;
        };
        if Some(detail.number) != self.selected_number || !detail.artifact.kind.is_markdown() {
            return None;
        }
        detail.versions.iter().find(|v| v.version < active_version)
    }
}

fn pick_default_artifact(list: &ArtifactList, head_oid: &str) -> Option<u64> {
    list.items
        .iter()
        .find(|item| commit_match(item.commit_oid.as_deref(), head_oid) == CommitMatch::Current)
        .or_else(|| list.items.first())
        .map(|item| item.number)
}

impl Workbench {
    pub(crate) fn is_github_pr_review(&self) -> bool {
        self.active.as_ref().is_some_and(|a| {
            a.snapshot.local.is_none() && a.snapshot.remote.as_ref().is_some_and(is_github_pr)
        })
    }

    fn artifact_shown(&self) -> Option<(&SnapshotId, &str)> {
        let active = self.active.as_ref()?;
        let remote = active.snapshot.remote.as_ref()?;
        is_github_pr(remote).then_some((&active.snapshot.id, remote.head.as_str()))
    }

    fn artifact_target(&self) -> Option<(SnapshotId, RemoteTarget, ArtifactPrKey)> {
        let active = self.active.as_ref()?;
        if active.snapshot.local.is_some() {
            return None;
        }
        let target = active.snapshot.remote.as_ref()?.clone();
        let key = ArtifactPrKey::from_target(&target)?;
        Some((active.snapshot.id.clone(), target, key))
    }

    /// Trigger a lazy load the first time the user enters the Artifacts tab.
    pub(crate) fn ensure_artifacts_loaded(&mut self, cx: &mut Context<Self>) {
        if !self.is_github_pr_review() {
            return;
        }
        if matches!(self.artifacts.list, Load::NotLoaded) {
            self.load_artifacts(false, cx);
        }
    }

    pub(crate) fn load_artifacts(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        let Some((snapshot_id, target, pr_key)) = self.artifact_target() else {
            return;
        };
        if force_refresh {
            self.artifacts.cache.invalidate(&pr_key);
        } else if let Some(cached) = self.artifacts.cache.get_list(&pr_key) {
            self.artifacts.reset();
            let chosen = pick_default_artifact(&cached, &target.head);
            self.artifacts.list = Load::Loaded(cached);
            self.artifacts.selected_number = chosen;
            self.media.clear_artifact_media();
            if let Some(number) = chosen {
                self.load_artifact_detail(number, false, cx);
            }
            cx.notify();
            return;
        }
        let ticket = self.artifacts.begin_list(&snapshot_id, &target.head);
        self.media.clear_artifact_media();
        let services = self.services.clone();
        let cancel = ticket.cancel.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    services
                        .pr_artifacts(&target, cancel)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let shown = app
                    .artifact_shown()
                    .map(|(id, h)| (id.clone(), h.to_string()));
                let shown_ref = shown.as_ref().map(|(id, h)| (id, h.as_str()));
                if app
                    .artifacts
                    .finish_list(&ticket, shown_ref, Some(pr_key), result)
                {
                    let next = if let Load::Loaded(list) = &app.artifacts.list {
                        let head = shown_ref.map(|(_, h)| h).unwrap_or("");
                        pick_default_artifact(list, head)
                    } else {
                        None
                    };
                    app.artifacts.selected_number = next;
                    if let Some(number) = next {
                        app.load_artifact_detail(number, force_refresh, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn select_artifact(&mut self, number: u64, cx: &mut Context<Self>) {
        if self.artifacts.selected_number == Some(number)
            && !matches!(self.artifacts.detail, Load::Failed(_))
        {
            return;
        }
        self.artifacts.selected_number = Some(number);
        self.artifacts.selected_version = None;
        self.artifacts.compare_previous = false;
        self.artifacts.show_html_source = false;
        self.media.clear_artifact_media();
        self.load_artifact_detail(number, false, cx);
        cx.notify();
    }

    pub(crate) fn select_artifact_version(&mut self, version: u64, cx: &mut Context<Self>) {
        if self.artifacts.selected_version == Some(version) {
            return;
        }
        self.artifacts.selected_version = Some(version);
        let head = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref())
            .map(|r| r.head.as_str())
            .unwrap_or("");
        if !self.artifacts.can_compare_active(head) {
            self.artifacts.compare_previous = false;
        }
        self.media.clear_artifact_media();
        cx.notify();
    }

    pub(crate) fn load_artifact_detail(
        &mut self,
        number: u64,
        force_refresh: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((snapshot_id, target, pr_key)) = self.artifact_target() else {
            return;
        };
        if !force_refresh && let Some(cached) = self.artifacts.cache.get_detail(&pr_key, number) {
            self.artifacts.detail_cancel.cancel();
            self.artifacts.detail_seq += 1;
            if self
                .artifacts
                .selected_version
                .is_none_or(|ver| !cached.versions.iter().any(|v| v.version == ver))
            {
                self.artifacts.selected_version = default_version(&cached.versions, &target.head);
            }
            self.artifacts.detail = Load::Loaded(cached);
            self.media.clear_artifact_media();
            cx.notify();
            return;
        }
        let ticket = self.artifacts.begin_detail(&snapshot_id, &target.head);
        let services = self.services.clone();
        let cancel = ticket.cancel.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    services
                        .pr_artifact_detail(&target, number, 1, cancel)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let shown = app
                    .artifact_shown()
                    .map(|(id, h)| (id.clone(), h.to_string()));
                let shown_ref = shown.as_ref().map(|(id, h)| (id, h.as_str()));
                if app
                    .artifacts
                    .finish_detail(&ticket, shown_ref, Some(pr_key), result)
                {
                    app.media.clear_artifact_media();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn load_more_artifact_versions(&mut self, cx: &mut Context<Self>) {
        let Some((snapshot_id, target, pr_key)) = self.artifact_target() else {
            return;
        };
        let Some((ticket, number, page)) =
            self.artifacts.begin_load_more(&snapshot_id, &target.head)
        else {
            return;
        };
        let services = self.services.clone();
        let cancel = ticket.cancel.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    services
                        .pr_artifact_detail(&target, number, page, cancel)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let shown = app
                    .artifact_shown()
                    .map(|(id, h)| (id.clone(), h.to_string()));
                let shown_ref = shown.as_ref().map(|(id, h)| (id, h.as_str()));
                if app
                    .artifacts
                    .finish_load_more(&ticket, shown_ref, Some(pr_key), result)
                {
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn showing_artifacts(&self) -> bool {
        !self.scoped()
            && self.active.is_some()
            && !self.showing_home
            && self.inspector_visible
            && self.shown_kind() == crate::review_panels::ContextKind::Artifacts
    }

    pub(crate) fn artifacts_foreground(&self, window: &Window) -> bool {
        self.showing_artifacts()
            && !self.artifacts.compare_previous
            && self.panel == super::Panel::None
            && !self.context_menu
            && self.media.viewer.is_none()
            && window.is_window_active()
            && window.is_visible()
            && !self.files_cover_overview(window)
    }

    /// Epoch and exposure identity for uninterrupted artifact image interactions,
    /// matching [`Workbench::description_frame`].
    pub(crate) fn artifact_frame(&self, window: &Window) -> Option<(u64, u64)> {
        if !self.artifacts_foreground(window) {
            return None;
        }
        let media = self.media.artifact_media.as_ref()?;
        Some((media.epoch, media.description.exposure))
    }

    pub(crate) fn toggle_artifact_compare(&mut self, cx: &mut Context<Self>) {
        let head = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref())
            .map(|r| r.head.as_str())
            .unwrap_or("");
        if self.artifacts.compare_previous {
            self.artifacts.compare_previous = false;
        } else if self.artifacts.can_compare_active(head) {
            self.artifacts.compare_previous = true;
            self.media.suspend_artifact();
        }
        cx.notify();
    }

    /// Lazily project the active Markdown artifact revision's guarded blocks & images
    /// off the UI thread whenever the selected revision changes.
    pub(crate) fn prepare_artifact_media(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.showing_artifacts() {
            if matches!(self.artifacts.list, Load::NotLoaded) {
                self.ensure_artifacts_loaded(cx);
            } else if matches!(self.artifacts.list, Load::Loaded(_))
                && matches!(self.artifacts.detail, Load::NotLoaded)
                && let Some(number) = self.artifacts.selected_number
            {
                self.load_artifact_detail(number, false, cx);
            }
        }
        if self.artifacts.compare_previous {
            let head = self
                .active
                .as_ref()
                .and_then(|a| a.snapshot.remote.as_ref())
                .map(|r| r.head.as_str())
                .unwrap_or("");
            if !self.artifacts.can_compare_active(head) {
                self.artifacts.compare_previous = false;
            }
        }
        if !self.artifacts_foreground(window) {
            self.media.suspend_artifact();
            if !self.showing_artifacts() || self.artifacts.compare_previous {
                return;
            }
        }
        // Wait for initial revision history to settle before projecting/fetching
        // Markdown media so we don't fetch images once for the list summary and
        // immediately discard and re-fetch them when page 1 arrives.
        if matches!(self.artifacts.detail, Load::Loading) {
            return;
        }
        let Some(active) = &self.active else { return };
        let snapshot = active.snapshot.clone();
        let head = snapshot
            .remote
            .as_ref()
            .map(|r| r.head.as_str())
            .unwrap_or("");
        let target_body = self
            .artifacts
            .active_revision(head)
            .filter(|rev| rev.kind.is_markdown() && !rev.body_truncated)
            .and_then(|rev| Some((rev.number, rev.version.unwrap_or(0), rev.body?.clone())));

        let Some((number, version, body)) = target_body else {
            if self.media.artifact_media.is_some() {
                self.media.clear_artifact_media();
            }
            return;
        };

        if let Some(existing) = &self.media.artifact_media
            && existing.number == number
            && existing.version == version
            && Arc::ptr_eq(&existing.body, &body)
        {
            return;
        }

        self.media.clear_artifact_media();
        self.media.store_for(&snapshot);
        let epoch = self.media.artifact_epoch;
        self.media.artifact_media = Some(ArtifactMedia {
            number,
            version,
            body: body.clone(),
            epoch,
            description: Description::new(),
        });
        let projection =
            self.media
                .project_artifact(snapshot.clone(), body.clone(), self.services.clone(), cx);
        cx.spawn(async move |this, cx| {
            let parts = projection.await;
            let _ = this.update(cx, |app, cx| {
                if app
                    .active
                    .as_ref()
                    .is_some_and(|a| Arc::ptr_eq(&a.snapshot, &snapshot))
                    && app.media.artifact_epoch == epoch
                    && let Some(media) = &mut app.media.artifact_media
                    && Arc::ptr_eq(&media.body, &body)
                {
                    media.description.install(parts, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn activate_artifact_picture(
        &mut self,
        epoch: u64,
        index: usize,
        load: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scoped() || !self.artifacts_foreground(window) {
            return;
        }
        let Some(snapshot) = self.active.as_ref().map(|a| a.snapshot.clone()) else {
            return;
        };
        let Some((focus, mut visible)) = self
            .media
            .artifact_media
            .as_mut()
            .filter(|m| m.epoch == epoch)
            .and_then(|media| {
                let Part::Image(image) = media.description.parts.get_mut(index)? else {
                    return None;
                };
                if load {
                    if !matches!(
                        image.access,
                        diffz_core::review_details::description::Access::Load { .. }
                    ) {
                        return None;
                    }
                    image.consent = true;
                }
                Some((image.focus.clone(), media.description.visible.clone()))
            })
        else {
            return;
        };
        if load {
            focus.focus(window, cx);
            if !visible.contains(&index) {
                visible.push(index);
            }
            let jobs = self.media.artifact_panel_jobs(epoch, visible);
            self.run_media_jobs(&snapshot, jobs, cx);
            cx.notify();
        } else if matches!(
            self.media.artifact_image_state(epoch, index),
            Some(ImageState::Ready(_))
        ) {
            if let Some(store) = &mut self.media.store {
                store.pin_artifact(Some((epoch, index)));
            }
            self.media.suspend_panel();
            self.media.viewer = Some(crate::media::ViewerAt::Artifact(epoch, index));
            self.media.viewer_focus.focus(window, cx);
            cx.notify();
        } else if matches!(
            self.media.artifact_image_state(epoch, index),
            Some(ImageState::Failed(_))
        ) && self
            .media
            .store
            .as_ref()
            .is_some_and(|store| store.can_retry(&ImageKey::Artifact(epoch, index)))
        {
            focus.focus(window, cx);
            let jobs = self.media.artifact_panel_jobs(epoch, visible);
            self.run_media_jobs(&snapshot, jobs, cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diffz_core::pr_artifacts::ArtifactKind;

    fn sample_summary(number: u64, body_len: usize) -> ArtifactSummary {
        ArtifactSummary {
            id: number * 10,
            number,
            kind: ArtifactKind::Generic,
            name: format!("artifact-{number}.md"),
            body: Some(Arc::from("x".repeat(body_len))),
            body_bytes: body_len,
            body_truncated: false,
            commit_oid: None,
            creator: None,
            updated_by: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn key(pr: u64) -> ArtifactPrKey {
        ArtifactPrKey {
            account: "reviewer".into(),
            host: "github.com".into(),
            owner: "org".into(),
            name: "repo".into(),
            pr,
            head: "268cf8f341b0240054f124680bfa29ac6a8a3ada".into(),
        }
    }

    #[test]
    fn cache_evicts_oldest_prs_beyond_max_count_and_byte_budget() {
        let mut cache = ArtifactCache::default();
        for pr in 1..=(MAX_CACHED_PRS as u64 + 3) {
            cache.put_list(
                key(pr),
                ArtifactList {
                    items: vec![sample_summary(1, 100)],
                    truncated: false,
                },
            );
        }
        assert!(cache.entries.len() <= MAX_CACHED_PRS);
        assert!(cache.get_list(&key(1)).is_none());
        assert!(cache.get_list(&key(MAX_CACHED_PRS as u64 + 3)).is_some());

        // Byte bound eviction
        let mut byte_cache = ArtifactCache::default();
        for pr in 1..=6u64 {
            byte_cache.put_list(
                key(pr),
                ArtifactList {
                    items: vec![sample_summary(1, 1024 * 1024)],
                    truncated: false,
                },
            );
        }
        assert!(byte_cache.total_bytes() <= MAX_CACHE_BYTES);

        // Single oversized PR (> MAX_CACHE_BYTES) is skipped and never breaches the cap.
        let mut oversized_cache = ArtifactCache::default();
        let huge_list = ArtifactList {
            items: (1..=45u64).map(|n| sample_summary(n, 100 * 1024)).collect(),
            truncated: false,
        };
        oversized_cache.put_list(key(99), huge_list);
        assert!(oversized_cache.total_bytes() <= MAX_CACHE_BYTES);
        assert!(oversized_cache.get_list(&key(99)).is_none());

        // Repeated pagination keeps accumulated active revision bodies <= MAX_ACTIVE_DETAIL_BYTES
        // while preserving the selected revision and its predecessor.
        let make_ver = |version: u64| ArtifactVersion {
            version,
            name: "walkthrough.md".into(),
            body: Some(Arc::from("x".repeat(100 * 1024))),
            body_bytes: 100 * 1024,
            body_truncated: false,
            commit_oid: None,
            actor: None,
            created_at: String::new(),
        };
        let mut detail = ArtifactDetailState::from_page(
            ArtifactDetailPage {
                artifact: sample_summary(1, 100 * 1024),
                versions: (21..=30).rev().map(make_ver).collect(),
                page: 1,
                has_next_page: true,
            },
            Some(25),
        );
        for (page, range) in [(2u32, 11..=20u64), (3u32, 1..=10u64)] {
            detail.merge_page(
                ArtifactDetailPage {
                    artifact: sample_summary(1, 100 * 1024),
                    versions: range.rev().map(make_ver).collect(),
                    page,
                    has_next_page: page < 3,
                },
                Some(25),
            );
        }
        assert!(detail.retained_bytes() <= MAX_ACTIVE_DETAIL_BYTES);
        assert!(
            detail
                .versions
                .iter()
                .find(|v| v.version == 25)
                .unwrap()
                .body
                .is_some()
        );
        assert!(
            detail
                .versions
                .iter()
                .find(|v| v.version == 24)
                .unwrap()
                .body
                .is_some()
        );
    }

    #[test]
    fn cancel_in_flight_preserves_loaded_list_and_clears_loading_more() {
        let mut state = ArtifactsState::default();
        let snap = SnapshotId("snap-1".into());
        let list_ticket = state.begin_list(&snap, "head1");
        assert!(state.finish_list(
            &list_ticket,
            Some((&snap, "head1")),
            None,
            Ok(ArtifactList {
                items: vec![sample_summary(1, 10)],
                truncated: false,
            })
        ));
        state.selected_number = Some(1);
        let detail_ticket = state.begin_detail(&snap, "head1");
        assert!(state.finish_detail(
            &detail_ticket,
            Some((&snap, "head1")),
            None,
            Ok(ArtifactDetailPage {
                artifact: sample_summary(1, 10),
                versions: vec![ArtifactVersion {
                    version: 2,
                    name: "artifact-1.md".into(),
                    body: Some(Arc::from("v2")),
                    body_bytes: 2,
                    body_truncated: false,
                    commit_oid: Some("head1".into()),
                    actor: None,
                    created_at: String::new(),
                }],
                page: 1,
                has_next_page: true,
            })
        ));
        let (more_ticket, _, _) = state.begin_load_more(&snap, "head1").unwrap();
        assert!(state.cancel_in_flight());
        assert!(more_ticket.cancel.cancelled());
        assert!(matches!(state.list, Load::Loaded(_)));
        let Load::Loaded(detail) = &state.detail else {
            panic!("loaded detail should survive cancel_in_flight");
        };
        assert!(!detail.loading_more);
        assert!(!state.cancel_in_flight());
    }
}
