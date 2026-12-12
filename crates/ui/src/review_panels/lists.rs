//! The lists of the context panel: commits, releases, checks, annotations and sessions.
use crate::{
    app::Workbench,
    commands::Command,
    design::{
        ButtonStyle, NoticeTone, Role, SPACE_4, Status, TypeStyle as _, button, chip, disclosure,
        empty, list_row, markdown, note, notice, section_heading, status_mark,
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
                empty("commits-empty", "This range has no commits.", skin, on).into_any_element(),
            );
        }
        for (index, c) in list.commits.iter().enumerate() {
            let mut row = list_row(("commit", index), c.subject.clone(), skin)
                .code(c.short_sha().to_owned())
                .chips(c.chips().into_iter().enumerate().map(|(i, label)| {
                    chip(format!("commit-{index}-chip-{i}"), label, None, skin, on)
                }));
            if list.open_request(index).is_some() {
                row = row.accessory(
                    button(("commit-open", index), "Open", skin)
                        .style(ButtonStyle::Quiet)
                        .on(on)
                        .a11y_label(format!("Open commit {}", c.short_sha()))
                        .tooltip(format!(
                            "Open {} alone as a new local review",
                            c.short_sha()
                        ))
                        .on_click(cx.listener(move |a, _, _, c| a.open_commit(index, c))),
                );
            }
            out.push(row.into_any_element());
        }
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
        for (index, row) in sessions.rows.iter().enumerate() {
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
            .detail(format!(
                "{} · {}",
                row.model.clone().unwrap_or("Unknown model".into()),
                row.short_id()
            ))
            .accessory(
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
            );
            if !when.is_empty() {
                // Under the detail, not at the row's end: the Copy ID button and a date
                // together leave the agent's name no room in a narrow panel.
                item = item.chips([div()
                    .ty(Role::Caption)
                    .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                    .child(when)]);
            }
            out.push(item.into_any_element());
        }
        if self.entire_change_url().is_some() {
            out.push(
                div()
                    .flex()
                    .child(
                        button("sessions-open-entire", "Open Change in Entire", skin)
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
        let text = sessions.coverage_line();
        if matches!(
            sessions.coverage,
            SessionCoverage::Incomplete | SessionCoverage::Unavailable
        ) {
            notice("sessions-coverage", NoticeTone::Warning, text, skin).into_any_element()
        } else {
            note("sessions-coverage", text, skin, Ground::Surface).into_any_element()
        }
    }

    pub(super) fn checks_tab(&self) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let overview = &active.snapshot.overview;
        let mut out: Vec<AnyElement> = vec![note(
            "checks-captured",
            if overview.captured_at.is_some() {
                "This revision includes the saved status. Reload directly for current status."
            } else {
                "The saved review did not capture the checks; reload it from the provider to bring them in."
            },
            skin,
            on,
        )
        .into_any_element()];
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
            for (i, check) in checks.iter().enumerate() {
                let status = check.conclusion.as_deref().unwrap_or(&check.status);
                let mut row = list_row(("check", group * 10_000 + i), check.name.clone(), skin)
                    .leading(status_mark(
                        ("check-mark", group * 10_000 + i),
                        check_status(status),
                        skin,
                        on,
                    ))
                    .detail(status.replace('_', " "));
                if let Some(url) = &check.url {
                    let url = url.clone();
                    row = row.accessory(
                        button(("check-open", group * 10_000 + i), "Details", skin)
                            .style(ButtonStyle::Quiet)
                            .on(on)
                            .a11y_label(format!("Open details of {}", check.name))
                            .tooltip(url.clone())
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    );
                }
                out.push(row.into_any_element());
            }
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
        if overview.captured_at.is_some()
            && overview.checks.is_empty()
            && overview.notices.is_empty()
        {
            out.push(
                empty(
                    "checks-empty",
                    "This revision reported no checks.",
                    skin,
                    on,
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
                empty(
                    "annotations-empty",
                    "No annotations for this review.",
                    skin,
                    on,
                )
                .into_any_element(),
            ];
        }
        self.annotations
            .iter()
            .enumerate()
            .map(|(index, n)| {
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
                    .leading(chip(("annotation-severity", index), label, tone, skin, on))
                    .detail(format!("{place} · {}", n.source))
                    .tooltip(n.title.clone())
                    .on_click(cx.listener(move |a, _, w, c| a.jump_to_annotation(index, w, c)))
                    .into_any_element()
            })
            .collect()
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
                vec![empty("releases-loading", "Loading releases…", skin, on).into_any_element()]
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
        for (index, r) in releases.iter().enumerate() {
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
                    .on(on)
                    .a11y_label(format!("Open {name} as a compare"))
                    .tooltip("Open this release's changes as a compare of their own")
                    .on_click(cx.listener(move |a, _, _, c| a.open_release_step(index, c))),
            );
            if let Some(url) = r.url.clone() {
                actions = actions.child(
                    button(("release-link", index), "Page", skin)
                        .style(ButtonStyle::Quiet)
                        .on(on)
                        .a11y_label(format!("Open the page of {name}"))
                        .tooltip(url.clone())
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            let mut row = list_row(("release", index), name.clone(), skin)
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
            out.push(row.into_any_element());
            if let Some(notes) = r.notes.as_deref() {
                out.push(
                    disclosure(("release-notes", index), "Release notes", open_notes, skin)
                        .on(on)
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
                        })
                        .into_any_element(),
                );
                if open_notes {
                    out.push(
                        markdown(
                            format!("release-notes-{index}"),
                            visible_markdown(notes),
                            skin,
                            on,
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        Some(out)
    }
}
