//! The lists of the context panel: commits, releases, checks, annotations and sessions.
use crate::{
    app::Workbench,
    commands::Command,
    design::{
        ButtonStyle, ListRow, NoticeTone, Role, SPACE_4, SPACE_8, SPACE_12, Status, TypeStyle as _,
        button, card, chip, disclosure, list_row, markdown, navigation_group, note, notice,
        panel_empty, panel_loading, section_heading, status_mark,
    },
    theme::{Ground, Ink, Skin, Tone},
};
use diffz_core::{
    annotation::{Anchor, Severity},
    commits::COMMIT_LIMIT,
    domain::ProviderId,
    review_details::{
        AgentSessions, Check, CheckCollection, CheckpointReport, CheckpointStatus, ReviewNotice,
        SessionCoverage, is_checkpoint_annotation, short_timestamp, visible_markdown,
    },
};
use gpui_kit::{prelude::*, *};
use std::collections::BTreeMap;

/// Display order across all providers. Only explicit finished results can be folded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CheckGroup {
    Failed,
    Active,
    Other,
    Passed,
    Skipped,
    Neutral,
}

impl CheckGroup {
    fn fold_label(self) -> Option<&'static str> {
        match self {
            Self::Passed => Some("passed"),
            Self::Skipped => Some("skipped"),
            Self::Neutral => Some("neutral"),
            Self::Failed | Self::Active | Self::Other => None,
        }
    }
}

struct CheckRow<'a> {
    index: usize,
    check: &'a Check,
    result: &'a str,
    mark: Status,
}

fn grouped_checks(checks: &[Check]) -> BTreeMap<CheckGroup, Vec<CheckRow<'_>>> {
    use CheckGroup::*;
    let mut groups = BTreeMap::new();
    for (index, check) in checks.iter().enumerate() {
        // A lifecycle status like "completed" says nothing about the outcome.
        let result = [check.conclusion.as_deref(), Some(&check.status)]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or("unknown");
        let (group, mark) = match result.to_ascii_lowercase().as_str() {
            "failure" | "failed" | "timed_out" | "startup_failure" | "error" => {
                (Failed, Status::Failed)
            }
            "in_progress" | "running" => (Active, Status::Working),
            "created"
            | "manual"
            | "queued"
            | "pending"
            | "waiting"
            | "requested"
            | "scheduled"
            | "preparing"
            | "waiting_for_resource" => (Active, Status::Waiting),
            "success" | "passed" => (Passed, Status::Done),
            "skipped" => (Skipped, Status::Skipped),
            "neutral" => (Neutral, Status::Skipped),
            "stale" => (Other, Status::Stale),
            _ => (Other, Status::Skipped),
        };
        groups.entry(group).or_insert_with(Vec::new).push(CheckRow {
            index,
            check,
            result,
            mark,
        });
    }
    groups
}

fn sentence_case(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

impl CheckRow<'_> {
    fn into_row(self, skin: Skin, list: &super::PanelList, cx: &mut Context<Workbench>) -> ListRow {
        let Self {
            index,
            check,
            result,
            mark,
        } = self;
        let word = match result.to_ascii_lowercase().as_str() {
            "failure" => "Failed".into(),
            "success" => "Passed".into(),
            other => sentence_case(&other.replace('_', " ")),
        };
        let detail = if check.kind.is_empty() {
            word.clone()
        } else {
            format!("{word} · {}", check.kind)
        };
        let mut row = list_row(("check", index), check.name.clone(), skin)
            .on(FRAMED)
            .leading(status_mark(("check-mark", index), mark, skin, FRAMED).aria_label(word))
            .tooltip(format!("{} · {detail}", check.name))
            .detail(detail);
        if let Some(url) = check.url.clone() {
            row = row.accessory(
                list.item(
                    ("check-details", index),
                    button(("check-open", index), "Details", skin)
                        .style(ButtonStyle::Quiet)
                        .on(FRAMED)
                        .a11y_label(format!("Open details of {}", check.name))
                        .tooltip(url.clone())
                        .on_click(cx.listener(move |a, _, _, c| a.open_external_url(&url, c))),
                ),
            );
        }
        row
    }
}

fn severity_chip(severity: Severity) -> (&'static str, Option<Tone>) {
    match severity {
        Severity::Error => ("Error", Some(Tone::Danger)),
        Severity::Warning => ("Warning", Some(Tone::Warn)),
        Severity::Info => ("Info", Some(Tone::Accent)),
        Severity::Note => ("Note", None),
    }
}

/// What stands above the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChecksLead {
    /// The review was saved without its checks: nothing to show.
    Missing,
    /// A note about where the rows below come from.
    Saved,
    /// The provider returned no checks for this revision.
    Empty,
    /// The notices below say everything there is to say.
    Nothing,
}

const CHECKS_SAVED: &str =
    "Saved with this review. Reload it from the provider for current status.";

fn checks_lead(
    captured: bool,
    checks: usize,
    notices: usize,
    collection: Option<CheckCollection>,
) -> ChecksLead {
    match (captured, checks) {
        (false, 0) => ChecksLead::Missing,
        (false, _) => ChecksLead::Nothing,
        (true, 0) => match collection {
            Some(CheckCollection::Complete) => ChecksLead::Empty,
            Some(CheckCollection::Incomplete) => ChecksLead::Nothing,
            // Older snapshots and Entire rely on the saved notes for context.
            None if notices == 0 => ChecksLead::Empty,
            None => ChecksLead::Nothing,
        },
        (true, _) => ChecksLead::Saved,
    }
}

/// How a session list opens: a warning when the history cannot be trusted, an empty sentence
/// when it is complete and has no rows, otherwise a note beside the rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CoverageBlock {
    Empty,
    Warning,
    Note,
}

fn coverage_block(coverage: SessionCoverage, rows: usize) -> CoverageBlock {
    match coverage {
        SessionCoverage::Incomplete | SessionCoverage::Unavailable => CoverageBlock::Warning,
        SessionCoverage::Complete if rows == 0 => CoverageBlock::Empty,
        SessionCoverage::Complete | SessionCoverage::More => CoverageBlock::Note,
    }
}

/// The ground of the rows in a list's frame.
const FRAMED: Ground = Ground::Raised;

impl Workbench {
    /// A local compare's commits, oldest first, each with the agent trailers it carries.
    pub(super) fn commit_list(&self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let skin = self.skin();
        let on = Ground::Surface;
        let active = self.active.as_ref()?;
        let list = active.snapshot.overview.commits.as_ref()?;
        let heading = section_heading("commits-heading", "Commits", skin)
            .count(list.commits.len().to_string());
        let mut out = vec![heading.into_any_element()];
        if list.truncated {
            out.push(
                notice(
                    "commits-truncated",
                    NoticeTone::Warning,
                    format!(
                        "List truncated: the range has more than {COMMIT_LIMIT} commits, and only the newest {COMMIT_LIMIT} are listed."
                    ),
                    skin,
                )
                .into_any_element(),
            );
        }
        if list.commits.is_empty() {
            out.push(
                panel_empty("commits-empty", "This range has no commits.", skin, on)
                    .into_any_element(),
            );
            return Some(out);
        }
        let rows = list.commits.iter().enumerate().map(|(index, c)| {
            let mut row = list_row(("commit", index), c.subject.clone(), skin)
                .on(FRAMED)
                .code(c.short_sha().to_owned())
                .chips(c.chips().into_iter().enumerate().map(|(i, label)| {
                    chip(
                        format!("commit-{index}-chip-{i}"),
                        label,
                        None,
                        skin,
                        FRAMED,
                    )
                }));
            if let Some(focus) = self.description_commits.stops.get(&c.sha) {
                let snapshot = active.snapshot.clone();
                row = row.accessory(
                    active
                        .description_list
                        .item(
                            ("commit-action", index),
                            button(("commit-open", index), "Open", skin)
                                .focus_handle(focus)
                                .style(ButtonStyle::Quiet)
                                .on(FRAMED)
                                .a11y_label(format!("Open commit {}", c.short_sha()))
                                .tooltip(format!(
                                    "Open {} alone as a new local review",
                                    c.short_sha()
                                ))
                                .on_click(cx.listener(move |a, _, w, c| {
                                    if a.active.as_ref().is_some_and(|active| {
                                        std::sync::Arc::ptr_eq(&snapshot, &active.snapshot)
                                    }) {
                                        a.open_commit(index, w.focused(c), c);
                                    }
                                })),
                        )
                        .destination(focus, false)
                        .navigation(),
                );
            }
            row
        });
        out.push(
            card(
                ("commits", self.description_commits.projection),
                "Commits",
                skin,
            )
            .rows(rows)
            .into_any_element(),
        );
        Some(out)
    }

    /// Entire's page for the open Change: the link Entire gave for it, else the Change address.
    pub(crate) fn entire_change_url(&self) -> Option<String> {
        let snapshot = &self.active.as_ref()?.snapshot;
        let target = snapshot
            .remote
            .as_ref()
            .filter(|t| t.provider == ProviderId::ENTIRE)?;
        if let Some(url) = snapshot
            .overview
            .sessions
            .as_ref()
            .and_then(|s| s.url.clone())
        {
            return Some(url);
        }
        let address = self
            .services
            .provider(&target.provider)?
            .reopen_address(target);
        address.starts_with("https://").then_some(address)
    }

    pub(super) fn sessions_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let mut out = Vec::new();
        out.extend(self.checkpoints_section(active, cx));
        if let Some(sessions) = &active.snapshot.overview.sessions {
            out.push(
                section_heading("sessions-heading", "Recorded sessions", skin)
                    .count(sessions.rows.len().to_string())
                    .into_any_element(),
            );
            out.push(self.session_coverage(sessions));
            let rows = sessions.rows.iter().enumerate().map(|(index, row)| {
                let when = match (&row.last_activity_at, &row.started_at) {
                    (Some(active), _) => short_timestamp(active),
                    (None, Some(started)) => format!("started {}", short_timestamp(started)),
                    (None, None) => String::new(),
                };
                let mut item = list_row(
                    ("session", index),
                    row.agent.clone().unwrap_or("Unknown agent".into()),
                    skin,
                )
                .on(on)
                .detail(format!(
                    "{} · {}",
                    row.model.clone().unwrap_or("Unknown model".into()),
                    row.short_id()
                ))
                .accessory(
                    active.sessions_list.item(
                        ("session-action", index),
                        button(("session-copy", index), "Copy ID", skin)
                            .style(ButtonStyle::Quiet)
                            .on(on)
                            .a11y_label("Copy session ID")
                            .tooltip(row.id.clone())
                            .copies(row.id.clone())
                            .on_click(cx.listener(|a, _, _, c| {
                                a.status = "Copied session ID".into();
                                c.notify();
                            })),
                    ),
                );
                if !when.is_empty() {
                    // Under the detail, not at the row's end: the Copy ID button and a date
                    // together leave the agent's name no room in a narrow panel.
                    item = item.chips([div()
                        .ty(Role::Caption)
                        .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                        .child(when)]);
                }
                item
            });
            if !sessions.rows.is_empty() {
                out.push(
                    navigation_group("sessions", "Sessions")
                        .children(rows)
                        .into_any_element(),
                );
            }
        }

        if self.entire_change_url().is_some() {
            out.push(
                active
                    .sessions_list
                    .item(
                        "sessions-footer",
                        div().flex().child(
                            button("sessions-open-entire", "Open Change in Entire", skin)
                                .quiet_at_text_edge()
                                .on(on)
                                .tooltip("Full session records live on Entire")
                                .on_click(
                                    cx.listener(|a, _, w, c| {
                                        a.command(Command::OpenInEntire, w, c)
                                    }),
                                ),
                        ),
                    )
                    .into_any_element(),
            );
        }
        out
    }

    /// Checkpoint metadata for the open Change: read on demand and never saved.
    /// Failure or inaccessible storage is stated plainly and never reads as
    /// "no work"; only a complete available response can say it is empty.
    fn checkpoints_section(
        &self,
        active: &crate::app::Active,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        use crate::app::conversation::Load;
        let skin = self.skin();
        let on = Ground::Surface;
        let mut out = Vec::new();
        match &self.checkpoints.load {
            Load::NotLoaded => {}
            Load::Loading => out.push(
                note("checkpoints-loading", "Loading checkpoints…", skin, on)
                    .test_support()
                    .into_any_element(),
            ),
            Load::Failed(_) => out.push(
                notice(
                    "checkpoints-status",
                    NoticeTone::Warning,
                    "Checkpoints unavailable",
                    skin,
                )
                .test_support()
                .into_any_element(),
            ),
            Load::Loaded(report) => match &report.status {
                CheckpointStatus::Inaccessible | CheckpointStatus::Unavailable(_) => {
                    if let Some(line) = report.status_line() {
                        out.push(
                            notice("checkpoints-status", NoticeTone::Warning, line, skin)
                                .test_support()
                                .into_any_element(),
                        );
                    }
                }
                CheckpointStatus::Available {
                    capped_at,
                    commits_capped_at,
                } => {
                    out.push(
                        section_heading("checkpoint-heading", "Checkpoints", skin)
                            .count(report.rows.len().to_string())
                            .first()
                            .into_any_element(),
                    );
                    let capped = capped_at.is_some() || commits_capped_at.is_some();
                    if capped && let Some(line) = report.status_line() {
                        out.push(
                            note("checkpoints-capped", line, skin, on)
                                .test_support()
                                .into_any_element(),
                        );
                    }
                    if report.rows.is_empty()
                        && !capped
                        && let Some(line) = report.status_line()
                    {
                        out.push(
                            panel_empty("checkpoints-empty", line, skin, on)
                                .test_support()
                                .into_any_element(),
                        );
                    }
                    if !report.rows.is_empty() {
                        out.extend(self.checkpoint_timeline(active, report, cx));
                    }
                }
            },
        }
        out
    }

    fn checkpoint_timeline(
        &self,
        active: &crate::app::Active,
        report: &CheckpointReport,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let mut out = vec![];
        let paths: Vec<String> = active
            .snapshot
            .patch
            .files
            .iter()
            .map(|file| file.display_path())
            .collect();
        let diff: std::collections::HashSet<&str> = paths.iter().map(String::as_str).collect();
        let mut timeline = navigation_group("checkpoints", "Checkpoints").gap(SPACE_12);
        // Keep the original checkpoint indices as stable targets even when the provider
        // lists commits and checkpoints in different orders.
        let mut by_commit = std::collections::HashMap::new();
        for (index, row) in report.rows.iter().enumerate() {
            by_commit
                .entry(row.commit.to_ascii_lowercase())
                .or_insert_with(Vec::new)
                .push((index, row));
        }
        for (i, commit) in report.commits.iter().enumerate() {
            let sha: String = commit.sha.chars().take(7).collect();
            let rows = by_commit
                .remove(&commit.sha.to_ascii_lowercase())
                .unwrap_or_default();
            let title = commit.subject.as_deref().unwrap_or(&sha);
            let mut heading = list_row(("checkpoint-commit", i), title.to_owned(), skin)
                .on(on)
                .leading(
                    gpui_kit::component::Icon::new(gpui_kit::assets::IconName::GitCommitHorizontal)
                        .size(crate::design::ICON_SIZE),
                )
                .tooltip(format!("{title} · {}", commit.sha));
            if commit.subject.is_some() {
                heading = heading.tail(sha);
            }
            if rows.is_empty() {
                heading = heading.detail("No listed checkpoint");
            }
            let mut group = div().flex().flex_col().gap(SPACE_4).child(heading);
            for (index, row) in rows {
                let time = row
                    .created_at
                    .as_deref()
                    .map(short_timestamp)
                    .unwrap_or_default();
                let scoped = self.scoped();
                let selected =
                    !scoped && self.checkpoints.session_filter.as_deref() == Some(row.id.as_str());
                let agent = row.agent.clone().unwrap_or_else(|| "Unknown agent".into());

                let in_diff: Vec<&str> = row
                    .files
                    .iter()
                    .map(String::as_str)
                    .filter(|path| diff.contains(path))
                    .collect();
                let files_line = if in_diff.is_empty() {
                    if row.files.is_empty() {
                        "No listed files".into()
                    } else {
                        format!(
                            "{} outside diff",
                            diffz_core::plural::count(row.files.len(), "file", "files")
                        )
                    }
                } else {
                    diffz_core::plural::count(in_diff.len(), "file", "files")
                };
                let sessions = row
                    .session_count
                    .map(|n| {
                        format!(
                            "{} · ",
                            diffz_core::plural::count(n as usize, "session", "sessions")
                        )
                    })
                    .unwrap_or_default();
                let id = row.id.clone();
                let mut item = list_row(("checkpoint", index), agent, skin)
                    .on(on)
                    .current(selected)
                    .detail(format!("{sessions}{files_line}"))
                    .tooltip(format!("Checkpoint {}", row.id));
                if !scoped {
                    item = item.on_click(
                        cx.listener(move |a, _, _, c| a.filter_checkpoint(Some(id.clone()), c)),
                    );
                }
                if !time.is_empty() {
                    item = item.tail(time);
                }
                group = group.child(div().pl(SPACE_12).child(item));
                if selected {
                    for (n, path) in in_diff.iter().take(10).enumerate() {
                        let Some(file_index) = paths.iter().position(|p| p == *path) else {
                            continue;
                        };
                        let file_id = active.snapshot.patch.files[file_index].id.clone();
                        let current = active.view.selected_file.as_ref() == Some(&file_id);
                        group = group.child(
                            div().pl(SPACE_12 * 2.).child(
                                list_row(
                                    format!("checkpoint-file-{index}-{n}"),
                                    (*path).to_owned(),
                                    skin,
                                )
                                .path()
                                .current(current)
                                .on_click(cx.listener(
                                    move |a, _, _, c| {
                                        a.select_file(file_id.clone(), c);
                                        c.notify();
                                    },
                                )),
                            ),
                        );
                    }
                }
                if selected && in_diff.len() > 10 {
                    group = group.child(note(
                        ("more-files", i),
                        format!("{} more in Files", in_diff.len() - 10),
                        skin,
                        on,
                    ));
                }
            }
            timeline = timeline.child(group);
        }
        out.push(timeline.into_any_element());
        let outside = report.files_outside_diff(&diff);
        if !outside.is_empty() {
            const SHOWN: usize = 6;
            let listed = outside
                .iter()
                .take(SHOWN)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let text = if outside.len() > SHOWN {
                format!(
                    "Outside this diff: {listed} +{} more",
                    outside.len() - SHOWN
                )
            } else {
                format!("Outside this diff: {listed}")
            };
            out.push(
                note("checkpoints-outside-diff", text, skin, on)
                    .test_support()
                    .into_any_element(),
            );
        }

        out
    }

    fn session_coverage(&self, sessions: &AgentSessions) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Surface;
        let text = sessions.coverage_line();
        match coverage_block(sessions.coverage, sessions.rows.len()) {
            CoverageBlock::Warning => {
                notice("sessions-coverage", NoticeTone::Warning, text, skin).into_any_element()
            }
            CoverageBlock::Empty => {
                panel_empty("sessions-coverage", text, skin, on).into_any_element()
            }
            CoverageBlock::Note => note("sessions-coverage", text, skin, on).into_any_element(),
        }
    }

    pub(super) fn checks_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let Some(overview) = active.snapshot.overview.check_results() else {
            return vec![
                panel_loading("checks-loading", "Loading checks…", skin, on)
                    .test_support()
                    .into_any_element(),
            ];
        };
        let compare = active
            .snapshot
            .remote
            .as_ref()
            .is_some_and(|r| r.compare.is_some());
        let mut out: Vec<AnyElement> = Vec::new();
        match checks_lead(
            overview.captured_at.is_some(),
            overview.checks.len(),
            overview.notices.len(),
            overview.check_collection,
        ) {
            // Compare readers timestamp the commit list without fetching checks.
            _ if compare && overview.checks.is_empty() => out.push(
                panel_empty("checks-compare", "Checks are not captured for this compare.", skin, on)
                    .test_support()
                    .into_any_element(),
            ),
            ChecksLead::Missing => out.push(
                panel_empty(
                    "checks-missing",
                    if active.snapshot.remote.is_some() {
                        "The saved review did not capture the checks; reload it from the provider to bring them in."
                    } else {
                        "This local review has no saved checks."
                    },
                    skin,
                    on,
                )
                .test_support()
                .into_any_element(),
            ),
            ChecksLead::Saved => {
                out.push(note("checks-captured", CHECKS_SAVED, skin, on).into_any_element())
            }
            ChecksLead::Empty => out.push(
                panel_empty("checks-empty", "This revision reported no checks.", skin, on)
                    .test_support()
                    .into_any_element(),
            ),
            ChecksLead::Nothing => {}
        }
        if !overview.checks.is_empty() {
            let mut list = card("checks-card", "Checks", skin);
            for (group, rows) in grouped_checks(&overview.checks) {
                if let Some(label) = group.fold_label() {
                    let expanded = active.expanded_checks.contains(&group);
                    let this = cx.entity().downgrade();
                    let header = disclosure(
                        format!("checks-{label}"),
                        format!("{} {label}", rows.len()),
                        expanded,
                        skin,
                    )
                    .on(FRAMED)
                    .panel_item()
                    .on_toggle(move |open, _, cx| {
                        let _ = this.update(cx, |a, cx| {
                            let Some(active) = &mut a.active else { return };
                            if open {
                                active.expanded_checks.insert(group);
                            } else {
                                active.expanded_checks.remove(&group);
                            }
                            cx.notify();
                        });
                    });
                    let item = active
                        .checks_list
                        .item(format!("check-group-{label}"), header)
                        .navigation()
                        .expanded(expanded);
                    // Leave room for the focus ring between adjacent headers.
                    list = list.row(div().p(SPACE_4).child(item));
                    if !expanded {
                        continue;
                    }
                }
                list = list.rows(
                    rows.into_iter()
                        .map(|row| row.into_row(skin, &active.checks_list, cx)),
                );
            }
            out.push(list.into_any_element());
            out.push(
                note(
                    "checks-required",
                    "Whether a check is required is not known here.",
                    skin,
                    on,
                )
                .into_any_element(),
            );
        }
        for (i, item) in overview.notices.iter().enumerate() {
            let id = ("checks-notice", i);
            out.push(match item {
                ReviewNotice::Fact(text) => note(id, text.clone(), skin, on).into_any_element(),
                ReviewNotice::Error(text) => {
                    notice(id, NoticeTone::Danger, text.clone(), skin).into_any_element()
                }
            });
        }
        out
    }

    pub(super) fn annotations_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let rows: Vec<_> = self
            .annotations
            .iter()
            .take(
                self.annotations
                    .len()
                    .saturating_sub(self.report.markers.len()),
            )
            .enumerate()
            .filter(|(_, n)| !is_checkpoint_annotation(n))
            .collect();
        if rows.is_empty() && self.report.loaded.is_some() {
            return vec![];
        }
        if rows.is_empty() {
            return vec![
                panel_empty(
                    "annotations-empty",
                    "No annotations for this review.",
                    skin,
                    on,
                )
                .test_support()
                .into_any_element(),
            ];
        }
        let rows = rows.into_iter().map(|(index, n)| {
            let place = match &n.anchor {
                Anchor::File { path } => path.clone(),
                Anchor::Lines {
                    path, start, end, ..
                } if start == end => format!("{path}:{start}"),
                Anchor::Lines {
                    path, start, end, ..
                } => format!("{path}:{start}–{end}"),
            };
            let (label, tone) = severity_chip(n.severity);
            list_row(("annotation", index), n.title.clone(), skin)
                .on(FRAMED)
                .leading(chip(
                    ("annotation-severity", index),
                    label,
                    tone,
                    skin,
                    FRAMED,
                ))
                .detail(format!("{place} · {}", n.source))
                .tooltip(n.title.clone())
                .on_click(cx.listener(move |a, _, w, c| a.jump_to_annotation(index, w, c)))
        });
        vec![
            card("annotations", "Annotations", skin)
                .rows(rows)
                .into_any_element(),
        ]
    }

    /// A compare's releases, oldest first: each narrows the tree or opens as its own compare.
    pub(super) fn release_timeline(&self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let skin = self.skin();
        let on = Ground::Surface;
        let active = self.active.as_ref()?;
        let snapshot = &active.snapshot;
        let list = &active.description_list;
        let refs = snapshot.remote.as_ref()?.compare.as_ref()?;
        let releases = &snapshot.overview.releases;
        if releases.is_empty() {
            return self.releases_pending.as_ref().map(|_| {
                vec![
                    panel_loading("releases-loading", "Loading releases…", skin, on)
                        .into_any_element(),
                ]
            });
        }
        let mut heading =
            section_heading("releases-heading", "Releases", skin).count(releases.len().to_string());
        if self.release_filter.is_some() {
            heading = heading.action(
                list.item(
                    "release-reset",
                    button("release-all", "Clear Release Filter", skin)
                        .focus_handle(&self.release_reset_focus)
                        .style(ButtonStyle::Quiet)
                        .on(on)
                        .tooltip("Stop narrowing the file tree to one release")
                        .on_click(cx.listener(|a, _, window, cx| {
                            a.context_selector.focus(window, cx);
                            a.filter_release(None, cx);
                        })),
                )
                .navigation(),
            );
        }
        let mut out = vec![heading.into_any_element()];
        let rows = releases.iter().enumerate().map(|(index, r)| {
            let selected = self.release_filter == Some(index);
            let open_notes = self.release_notes.contains(&index);
            let (additions, deletions) = r
                .files
                .iter()
                .fold((0, 0), |(a, d), f| (a + f.additions, d + f.deletions));
            let name = match &r.tag {
                Some(tag) => tag.clone(),
                None => format!("{} (untagged)", refs.head),
            };
            let mut actions = div().flex().items_center().gap(SPACE_4).child(
                button(("release-open", index), "Open", skin)
                    .style(ButtonStyle::Quiet)
                    .on(FRAMED)
                    .a11y_label(format!("Open {name} as a compare"))
                    .tooltip("Open this release's changes as a compare of their own")
                    .on_click(cx.listener(move |a, _, _, c| a.open_release_step(index, c))),
            );
            if let Some(url) = r.url.clone() {
                actions = actions.child(
                    button(("release-link", index), "Page", skin)
                        .style(ButtonStyle::Quiet)
                        .on(FRAMED)
                        .a11y_label(format!("Open the page of {name}"))
                        .tooltip(url.clone())
                        .on_click(cx.listener(move |a, _, _, c| a.open_external_url(&url, c))),
                );
            }
            let mut row = list_row(("release", index), name.clone(), skin)
                .on(FRAMED)
                .current(selected)
                .detail(format!(
                    "{} · {} · +{additions} −{deletions}",
                    diffz_core::plural::count(r.commits as usize, "commit", "commits"),
                    diffz_core::plural::count(r.files.len(), "file", "files")
                ))
                .accessory(actions);
            if let Some(at) = r.date.as_deref() {
                row = row.tail(short_timestamp(at));
            }
            // A release whose files the compare leaves out would narrow the tree to nothing.
            if !r.files.is_empty() {
                row = row
                    .tooltip(if selected {
                        "Clear the release filter".to_string()
                    } else {
                        format!("Narrow the file tree to the files {name} touched")
                    })
                    .on_click(cx.listener(move |a, _, _, c| {
                        let next = (a.release_filter != Some(index)).then_some(index);
                        a.filter_release(next, c)
                    }));
            }
            // The notes belong to their release, so they share its slot in the frame.
            let mut entry = div().flex().flex_col().child(
                list.page_item(("release-actions", index), None, move |focus| {
                    row.focus_handle(focus).into_any_element()
                })
                .navigation(),
            );
            if let Some(notes) = r.notes.as_deref() {
                let header =
                    disclosure(("release-notes", index), "Release notes", open_notes, skin)
                        .on(FRAMED)
                        .panel_item()
                        .on_toggle({
                            let this = cx.entity().downgrade();
                            move |_, _, cx| {
                                let _ = this.update(cx, |a, cx| {
                                    if !a.release_notes.remove(&index) {
                                        a.release_notes.insert(index);
                                    }
                                    cx.notify();
                                });
                            }
                        });
                entry = entry.child(
                    list.item(("release-disclosure", index), header)
                        .navigation()
                        .expanded(open_notes),
                );
                if open_notes {
                    entry = entry.child(div().px(SPACE_12).pb(SPACE_8).child(markdown(
                        format!("release-notes-{index}"),
                        visible_markdown(notes),
                        skin,
                        FRAMED,
                    )));
                }
            }
            entry
        });
        out.push(
            card("releases", "Releases", skin)
                .rows(rows)
                .into_any_element(),
        );
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn check(kind: &str, status: &str, conclusion: Option<&str>) -> Check {
        Check {
            name: "Test".into(),
            kind: kind.into(),
            status: status.into(),
            conclusion: conclusion.map(str::to_owned),
            url: None,
        }
    }

    #[test]
    fn checks_keep_provider_order_within_each_result_and_keep_unknown_rows_visible() {
        use CheckGroup::*;
        use diffz_adapters::{github, gitlab};
        use serde_json::json;

        let checks = [
            github::check_row(
                &json!({"id":1,"name":"Build","status":"completed", "conclusion":"success"}),
                "Workflow",
            ).unwrap(),
            gitlab::check(&json!({"id":2,"status":"running"}), "Pipeline").unwrap(),
            check("Gate", "completed", Some("skipped")),
            gitlab::check(
                &json!({"id":3,"name":"Test","status":"failed", "web_url":"https://ci.example/test"}),
                "Job",
            ).unwrap(),
            github::check_row(&json!({"id":4,"context":"CI","state":"pending"}), "Status").unwrap(),
            check("Future", "success", Some("unrecognized")),
            check("Check", "completed", Some("neutral")),
            check("Gate", "completed", Some("error")),
            gitlab::check(&json!({"id":5,"name":"Test","status":"canceled"}), "Job").unwrap(),
            check("Check", "completed", Some("timed_out")),
        ];
        let groups = grouped_checks(&checks);
        let order: Vec<_> = groups
            .iter()
            .flat_map(|(&group, rows)| rows.iter().map(move |row| (group, row.index)))
            .collect();
        assert_eq!(
            order,
            [
                (Failed, 3),
                (Failed, 7),
                (Failed, 9),
                (Active, 1),
                (Active, 4),
                (Other, 5),
                (Other, 8),
                (Passed, 0),
                (Skipped, 2),
                (Neutral, 6),
            ]
        );
        assert_eq!(
            groups[&Failed][0].check.url.as_deref(),
            Some("https://ci.example/test")
        );
        assert_eq!(groups[&Active][1].result, "pending");
        assert_eq!(groups[&Other][0].check.kind, "Future");
        assert_eq!(groups[&Other][1].result, "cancelled");
        assert_eq!(Other.fold_label(), None);
    }

    #[test]
    fn only_explicit_passes_fold_as_passed() {
        use CheckGroup::*;
        let checks = [
            check("Gate", "completed", Some("success")),
            check("Check", "pending", Some(" SUCCESS ")),
            check("Job", "passed", Some(" ")),
        ];
        let groups = grouped_checks(&checks);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[&Passed].len(), 3);
        assert_eq!(Passed.fold_label(), Some("passed"));
        assert_eq!(Skipped.fold_label(), Some("skipped"));
        assert_eq!(Neutral.fold_label(), Some("neutral"));
        for status in [
            "completed",
            "canceled",
            "unavailable",
            "not_applicable",
            "stale",
            "action_required",
            "",
        ] {
            let checks = [check("Gate", status, None)];
            assert_ne!(grouped_checks(&checks)[&Other][0].mark, Status::Done);
        }
        assert!(grouped_checks(&[]).is_empty());
    }

    #[test]
    fn checks_without_a_capture_say_so_in_the_empty_block() {
        assert_eq!(checks_lead(false, 0, 0, None), ChecksLead::Missing);
        assert_eq!(checks_lead(false, 0, 2, None), ChecksLead::Missing);
        assert_eq!(checks_lead(false, 1, 0, None), ChecksLead::Nothing);
    }

    #[test]
    fn checks_with_a_capture_and_rows_get_a_note() {
        assert_eq!(checks_lead(true, 3, 0, None), ChecksLead::Saved);
        assert_eq!(checks_lead(true, 3, 1, None), ChecksLead::Saved);
        assert_eq!(
            checks_lead(true, 3, 1, Some(CheckCollection::Incomplete)),
            ChecksLead::Saved
        );
    }

    #[test]
    fn legacy_captures_keep_their_empty_state_and_notices() {
        assert_eq!(checks_lead(true, 0, 0, None), ChecksLead::Empty);
        assert_eq!(checks_lead(true, 0, 1, None), ChecksLead::Nothing);
    }

    #[test]
    fn session_coverage_is_empty_warning_or_note() {
        use SessionCoverage::*;
        assert_eq!(coverage_block(Complete, 0), CoverageBlock::Empty);
        assert_eq!(coverage_block(Complete, 2), CoverageBlock::Note);
        assert_eq!(coverage_block(More, 2), CoverageBlock::Note);
        assert_eq!(coverage_block(Incomplete, 0), CoverageBlock::Warning);
        assert_eq!(coverage_block(Unavailable, 2), CoverageBlock::Warning);
    }
}
