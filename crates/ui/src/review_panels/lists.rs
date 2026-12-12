//! The lists of the context panel: commits, releases, checks, annotations and sessions.
use crate::{
    app::Workbench,
    commands::Command,
    design::{
        ButtonStyle, NoticeTone, Role, SPACE_4, SPACE_8, SPACE_12, Status, TypeStyle as _, button,
        card, chip, disclosure, list_row, markdown, note, notice, panel_empty, panel_loading,
        section_heading, status_mark,
    },
    theme::{Ground, Ink, Tone},
};
use diffz_core::{
    annotation::{Anchor, Severity},
    commits::COMMIT_LIMIT,
    domain::ProviderId,
    review_details::{AgentSessions, SessionCoverage, short_timestamp, visible_markdown},
};
use gpui_kit::{prelude::*, *};

/// The mark for a check's status or conclusion. A state the reader has no word for yet reads
/// as skipped rather than as a pass or a failure.
pub(super) fn check_status(status: &str) -> Status {
    match status {
        "success" => Status::Done,
        "failure" | "timed_out" | "error" => Status::Failed,
        "in_progress" | "running" => Status::Working,
        "created" | "manual" | "queued" | "pending" | "waiting" => Status::Waiting,
        _ => Status::Skipped,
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
    /// The revision reported no checks and no notice says why: nothing to show.
    Empty,
    /// The notices below say everything there is to say.
    Nothing,
}

const CHECKS_SAVED: &str =
    "Saved with this review. Reload it from the provider for current status.";

fn checks_lead(captured: bool, checks: usize, notices: usize) -> ChecksLead {
    match (captured, checks) {
        (false, 0) => ChecksLead::Missing,
        (false, _) => ChecksLead::Nothing,
        (true, 0) if notices == 0 => ChecksLead::Empty,
        (true, 0) => ChecksLead::Nothing,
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
        let list = self.active.as_ref()?.snapshot.overview.commits.as_ref()?;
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
            if list.open_request(index).is_some() {
                row = row.accessory(
                    button(("commit-open", index), "Open", skin)
                        .style(ButtonStyle::Quiet)
                        .on(FRAMED)
                        .a11y_label(format!("Open commit {}", c.short_sha()))
                        .tooltip(format!(
                            "Open {} alone as a new local review",
                            c.short_sha()
                        ))
                        .on_click(cx.listener(move |a, _, _, c| a.open_commit(index, c))),
                );
            }
            row
        });
        out.push(
            card("commits", "Commits", skin)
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
        let Some(sessions) = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.overview.sessions.as_ref())
        else {
            return Vec::new();
        };
        let mut out = vec![self.session_coverage(sessions)];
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
            .on(FRAMED)
            .detail(format!(
                "{} · {}",
                row.model.clone().unwrap_or("Unknown model".into()),
                row.short_id()
            ))
            .accessory(
                button(("session-copy", index), "Copy ID", skin)
                    .style(ButtonStyle::Quiet)
                    .on(FRAMED)
                    .a11y_label("Copy session ID")
                    .tooltip(row.id.clone())
                    .copies(row.id.clone())
                    .on_click(cx.listener(|a, _, _, c| {
                        a.status = "Copied session ID".into();
                        c.notify();
                    })),
            );
            if !when.is_empty() {
                // Under the detail, not at the row's end: the Copy ID button and a date
                // together leave the agent's name no room in a narrow panel.
                item = item.chips([div()
                    .ty(Role::Caption)
                    .text_color(skin.ink(Ink::Muted, skin.ground(FRAMED)))
                    .child(when)]);
            }
            item
        });
        if !sessions.rows.is_empty() {
            out.push(
                card("sessions", "Sessions", skin)
                    .rows(rows)
                    .into_any_element(),
            );
        }
        if self.entire_change_url().is_some() {
            out.push(
                div()
                    .flex()
                    .child(
                        button("sessions-open-entire", "Open Change in Entire", skin)
                            .style(ButtonStyle::Quiet)
                            .on(on)
                            .tooltip("Full session records live on Entire")
                            .on_click(
                                cx.listener(|a, _, w, c| a.command(Command::OpenInEntire, w, c)),
                            ),
                    )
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

    pub(super) fn checks_tab(&self) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let overview = &active.snapshot.overview;
        let mut out: Vec<AnyElement> = Vec::new();
        match checks_lead(
            overview.captured_at.is_some(),
            overview.checks.len(),
            overview.notices.len(),
        ) {
            ChecksLead::Missing => out.push(
                panel_empty(
                    "checks-missing",
                    "The saved review did not capture the checks; reload it from the provider to bring them in.",
                    skin,
                    on,
                )
                .into_any_element(),
            ),
            ChecksLead::Saved => {
                out.push(note("checks-captured", CHECKS_SAVED, skin, on).into_any_element())
            }
            ChecksLead::Empty => out.push(
                panel_empty("checks-empty", "This revision reported no checks.", skin, on)
                    .into_any_element(),
            ),
            ChecksLead::Nothing => {}
        }
        for (group, kind) in ["Gate", "Workflow", "Check", "Status", "Pipeline", "Job"]
            .into_iter()
            .enumerate()
        {
            let checks: Vec<_> = overview.checks.iter().filter(|c| c.kind == kind).collect();
            if checks.is_empty() {
                continue;
            }
            let done = checks.iter().filter(|c| c.status == "completed").count();
            out.push(
                section_heading(("checks-group", group), kind, skin)
                    .count(format!("{done}/{} completed", checks.len()))
                    .into_any_element(),
            );
            let rows = checks.iter().enumerate().map(|(i, check)| {
                let id = group * 10_000 + i;
                let status = check.conclusion.as_deref().unwrap_or(&check.status);
                let mut row = list_row(("check", id), check.name.clone(), skin)
                    .on(FRAMED)
                    .leading(status_mark(
                        ("check-mark", id),
                        check_status(status),
                        skin,
                        FRAMED,
                    ))
                    .detail(status.replace('_', " "));
                if let Some(url) = &check.url {
                    let url = url.clone();
                    row = row.accessory(
                        button(("check-open", id), "Details", skin)
                            .style(ButtonStyle::Quiet)
                            .on(FRAMED)
                            .a11y_label(format!("Open details of {}", check.name))
                            .tooltip(url.clone())
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
                row
            });
            out.push(
                card(("checks-card", group), kind, skin)
                    .rows(rows)
                    .into_any_element(),
            );
        }
        for (i, text) in overview.notices.iter().enumerate() {
            out.push(
                notice(
                    ("checks-notice", i),
                    NoticeTone::Neutral,
                    text.clone(),
                    skin,
                )
                .into_any_element(),
            );
        }
        out
    }

    pub(super) fn annotations_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        if self.annotations.is_empty() {
            return vec![
                panel_empty(
                    "annotations-empty",
                    "No annotations for this review.",
                    skin,
                    on,
                )
                .into_any_element(),
            ];
        }
        let rows = self.annotations.iter().enumerate().map(|(index, n)| {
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
        let snapshot = &self.active.as_ref()?.snapshot;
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
                button("release-all", "Show all files", skin)
                    .style(ButtonStyle::Quiet)
                    .on(on)
                    .tooltip("Stop narrowing the file tree to one release")
                    .on_click(cx.listener(|a, _, _, c| a.filter_release(None, c))),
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
                        .on_click(move |_, _, cx| cx.open_url(&url)),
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
                        "Show every file again".to_string()
                    } else {
                        format!("Narrow the file tree to the files {name} touched")
                    })
                    .on_click(cx.listener(move |a, _, _, c| {
                        let next = (a.release_filter != Some(index)).then_some(index);
                        a.filter_release(next, c)
                    }));
            }
            // The notes belong to their release, so they share its slot in the frame.
            let mut entry = div().flex().flex_col().child(row);
            if let Some(notes) = r.notes.as_deref() {
                entry = entry.child(
                    disclosure(("release-notes", index), "Release notes", open_notes, skin)
                        .on(FRAMED)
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
                        }),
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

    #[test]
    fn checks_without_a_capture_say_so_in_the_empty_block() {
        assert_eq!(checks_lead(false, 0, 0), ChecksLead::Missing);
        assert_eq!(checks_lead(false, 0, 2), ChecksLead::Missing);
    }

    #[test]
    fn checks_with_a_capture_and_rows_get_a_note() {
        assert_eq!(checks_lead(true, 3, 0), ChecksLead::Saved);
        assert_eq!(checks_lead(true, 3, 1), ChecksLead::Saved);
    }

    #[test]
    fn a_capture_with_no_checks_is_empty_unless_a_notice_explains_why() {
        assert_eq!(checks_lead(true, 0, 0), ChecksLead::Empty);
        assert_eq!(checks_lead(true, 0, 1), ChecksLead::Nothing);
    }

    #[test]
    fn the_saved_note_never_claims_what_a_notice_denies() {
        // The Entire adapter's notices say its gate and CI results are unavailable, and they
        // sit under the same note.
        assert!(!CHECKS_SAVED.contains("includes the saved status"));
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
