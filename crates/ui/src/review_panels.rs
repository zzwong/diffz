use crate::{app::Workbench, commands::Command};
use diffz_core::{
    annotation::Anchor,
    commits::COMMIT_LIMIT,
    domain::ProviderId,
    review_details::{
        AgentSessions, SessionCoverage, ThreadLocation, short_timestamp, thread_location,
        visible_markdown,
    },
};
use gpui_kit::component::{Disableable, Sizable, StyledExt, button::*, text::TextView};
use gpui_kit::{prelude::*, *};
use std::collections::BTreeMap;

mod thread;
mod trail;

impl Workbench {
    pub(crate) fn inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let mut pane = div()
            .id("review-overview")
            .track_focus(&self.overview_focus)
            .tab_group()
            .on_hover(cx.listener(|a, hovered: &bool, _, _| a.overview_hovered = *hovered))
            .on_key_down(cx.listener(|a, e: &KeyDownEvent, w, c| {
                match e.keystroke.key.as_str() {
                    "down" => {
                        w.focus_next(c);
                    }
                    "up" => {
                        w.focus_prev(c);
                    }
                    key @ ("left" | "right") => {
                        let count = a.overview_tabs().len();
                        a.overview_tab = step_tab(a.shown_overview_tab(), count, key == "right");
                    }
                    _ => return,
                }
                c.stop_propagation();
                c.notify();
            }))
            .v_flex()
            .size_full()
            .bg(skin.surface)
            .border_l_1()
            .border_color(skin.border)
            .child(
                div()
                    .h_flex()
                    .px_3()
                    .h(px(40.))
                    .child(div().flex_1().child("Overview of this review"))
                    .child(
                        Button::new("close-overview")
                            .ghost()
                            .small()
                            .cursor_pointer()
                            .label("Close")
                            .tooltip(crate::commands::tip("Close overview", Command::Inspector))
                            .on_click(
                                cx.listener(|a, _, w, c| a.command(Command::Inspector, w, c)),
                            ),
                    ),
            );
        let shown = self.shown_overview_tab();
        let mut tabs = div().h_flex().gap_1().px_3().pb_2();
        for (i, &label) in self.overview_tabs().iter().enumerate() {
            tabs = tabs.child(
                Button::new(("overview-tab", i))
                    .ghost()
                    .small()
                    .cursor_pointer()
                    .label(label)
                    .when(shown == i, |b| {
                        b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                    })
                    .on_click(cx.listener(move |a, _, _, c| {
                        a.overview_tab = i;
                        c.notify();
                    })),
            );
        }
        pane = pane.child(tabs);
        let mut body = div()
            .id("overview-scroll")
            .v_flex()
            .gap_3()
            .p_3()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if let Some(active) = &self.active {
            match shown {
                0 => {
                    body = body.child(
                        div()
                            .text_size(px(14.))
                            .whitespace_normal()
                            .child(active.snapshot.title.clone()),
                    );
                    if let Some(remote) = &active.snapshot.remote {
                        body = body.child(div().text_size(px(11.)).text_color(skin.muted).child(
                            format!(
                                "{} · head {}",
                                if remote.compare.is_some() {
                                    "Read-only compare"
                                } else if remote.merged {
                                    "Merged review"
                                } else if remote.open {
                                    "Open review"
                                } else {
                                    "Closed review"
                                },
                                &remote.head[..remote.head.len().min(10)]
                            ),
                        ));
                    }
                    if let Some(timeline) = self.release_timeline(cx) {
                        body = body.child(timeline);
                    }
                    if let Some(commits) = self.commit_list(cx) {
                        body = body.child(commits);
                    }
                    if let Some(trail) = self.trail_intent(cx) {
                        body = body.child(trail).child(
                            div()
                                .text_size(px(11.))
                                .text_color(skin.muted)
                                .child("Change description"),
                        );
                    }
                    body=body.child(if let Some(description)=&active.snapshot.overview.description {
                        if description.trim().is_empty() {div().text_color(skin.muted).child("This review has no description.").into_any_element()}
                        else {TextView::markdown("pr-description",visible_markdown(description)).selectable(true).text_size(px(13.)).into_any_element()}
                    } else {div().text_color(skin.muted).whitespace_normal().child(if active.snapshot.remote.is_some(){"The saved review did not capture the pull request description; reload it from the provider to bring it in."}else{"Local review; no pull request details."}).into_any_element()});
                    if let Some(reviewers) = self.reviewers(cx) {
                        body = body.child(reviewers);
                    }
                }
                1 => {
                    // Coverage is separate from saved counts and stays visible
                    // even when this snapshot contains local drafts.
                    if let Some(notice) = conversation_coverage_notice(
                        active
                            .snapshot
                            .remote
                            .as_ref()
                            .map(|target| &target.provider),
                    ) {
                        body = body.child(
                            div()
                                .text_size(px(11.))
                                .text_color(skin.warning)
                                .whitespace_normal()
                                .child(notice),
                        );
                    }
                    let mut roots = BTreeMap::new();
                    for c in &active.snapshot.comments {
                        if c.id == c.root_id || !roots.contains_key(&c.root_id) {
                            roots.insert(c.root_id, c);
                        }
                    }
                    let mut summary = format!(
                        "{} drafts saved locally · {} review threads · {} conversation comments",
                        active.drafts.len(),
                        roots.len(),
                        active.snapshot.overview.conversation.len()
                    );
                    if let Some(secs) = active.snapshot.overview.captured_at {
                        summary.push_str(&format!(
                            " · captured {}",
                            diffz_core::timefmt::short_unix_timestamp(secs)
                        ));
                    }
                    body = body.child(
                        div()
                            .text_size(px(11.))
                            .text_color(skin.muted)
                            .child(summary),
                    );
                    let total = active.drafts.len()
                        + roots.len()
                        + active.snapshot.overview.conversation.len();
                    let page = self.comment_page.min(total.saturating_sub(1) / 20);
                    let start = page * 20;
                    let entries: Vec<_> = (0..active.drafts.len())
                        .map(|i| (0, i))
                        .chain((0..roots.len()).map(|i| (1, i)))
                        .chain((0..active.snapshot.overview.conversation.len()).map(|i| (2, i)))
                        .collect();
                    let roots: Vec<_> = roots.into_values().collect();
                    for (kind, index) in entries.into_iter().skip(start).take(20) {
                        match kind {
                            0 => {
                                let d = &active.drafts[index];
                                let id = d.id.clone();
                                let path = active
                                    .snapshot
                                    .file(&d.file)
                                    .map_or("Source".into(), |f| f.display_path());
                                let line_label = if d.is_file_level() {
                                    "file comment".to_string()
                                } else {
                                    format!("{} {}", d.side.api(), d.line)
                                };
                                body = body.child(
                                    Button::new(("overview-draft", index))
                                        .ghost()
                                        .cursor_pointer()
                                        .h_auto()
                                        .flex_shrink_0()
                                        .border_1()
                                        .border_color(skin.border)
                                        .rounded_md()
                                        .bg(skin.base.opacity(0.45))
                                        .w_full()
                                        .justify_start()
                                        .accessibility_label(format!("Draft {path}:{line_label}"))
                                        .child(
                                            div()
                                                .v_flex()
                                                .gap_2()
                                                .p_2()
                                                .text_left()
                                                .line_height(px(18.))
                                                .w_full()
                                                .child(
                                                    div()
                                                        .text_size(px(11.))
                                                        .text_color(skin.accent)
                                                        .font_family(crate::theme::code_font())
                                                        .child(format!(
                                                            "Local draft · {line_label}"
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(crate::theme::code_font())
                                                        .text_size(px(12.))
                                                        .text_ellipsis()
                                                        .child(path),
                                                )
                                                .child(
                                                    div()
                                                        .text_color(skin.muted)
                                                        .text_ellipsis()
                                                        .child(
                                                            d.body
                                                                .chars()
                                                                .take(100)
                                                                .collect::<String>(),
                                                        ),
                                                ),
                                        )
                                        .on_click(cx.listener(move |a, _, w, c| {
                                            a.select_draft(id.clone(), w, c)
                                        })),
                                );
                            }
                            1 => {
                                let t = roots[index];
                                let root = t.root_id;
                                let count = active
                                    .snapshot
                                    .comments
                                    .iter()
                                    .filter(|c| c.root_id == root)
                                    .count();
                                let plain =
                                    visible_markdown(&t.body).replace("**", "").replace('`', "");
                                let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
                                let mut preview = plain.chars().take(180).collect::<String>();
                                if plain.chars().count() > 180 {
                                    preview.push('…');
                                }
                                let filename = t.path.rsplit('/').next().unwrap_or(&t.path);
                                let location = thread_location(&active.snapshot, t);
                                let location_label = match &location {
                                    ThreadLocation::Line(_) => {
                                        format!("{}:{}", filename, t.line.unwrap_or(0))
                                    }
                                    ThreadLocation::File(_) => {
                                        format!("{} · file comment", filename)
                                    }
                                    ThreadLocation::Outdated => format!("{} · outdated", filename),
                                };
                                let go_label = match &location {
                                    ThreadLocation::Line(_) => Some("Go to line ↗"),
                                    ThreadLocation::File(_) => Some("Go to file ↗"),
                                    ThreadLocation::Outdated => None,
                                };
                                let card = div()
                                    .v_flex()
                                    .flex_shrink_0()
                                    .w_full()
                                    .border_1()
                                    .border_color(skin.border)
                                    .rounded_md()
                                    .bg(skin.base.opacity(0.45))
                                    .overflow_hidden()
                                    .child(
                                        Button::new(("overview-thread", index))
                                            .tooltip(t.path.clone())
                                            .ghost()
                                            .cursor_pointer()
                                            .h_auto()
                                            .w_full()
                                            .justify_start()
                                            .accessibility_label(format!(
                                                "Thread {} {}",
                                                t.author, t.path
                                            ))
                                            .child(
                                                div()
                                                    .v_flex()
                                                    .gap_1p5()
                                                    .p_3()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_left()
                                                    .child(
                                                        div()
                                                            .h_flex()
                                                            .justify_between()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(skin.accent)
                                                                    .child(t.author.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .h_flex()
                                                                    .gap_2()
                                                                    .text_size(px(11.))
                                                                    .text_color(skin.muted)
                                                                    .child(format!(
                                                                        "{} messages",
                                                                        count
                                                                    ))
                                                                    .when_some(
                                                                        t.created_at.as_deref(),
                                                                        |d, at| {
                                                                            d.child(
                                                                                short_timestamp(at),
                                                                            )
                                                                        },
                                                                    ),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded_sm()
                                                            .bg(skin.raised)
                                                            .font_family(crate::theme::code_font())
                                                            .text_size(px(11.))
                                                            .text_ellipsis()
                                                            .when(
                                                                matches!(
                                                                    location,
                                                                    ThreadLocation::Outdated
                                                                ),
                                                                |d| d.text_color(skin.warning),
                                                            )
                                                            .child(location_label),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.))
                                                            .line_height(px(18.))
                                                            .text_color(skin.text)
                                                            .whitespace_normal()
                                                            .child(preview),
                                                    ),
                                            )
                                            .on_click(cx.listener(move |a, _, w, c| {
                                                a.show_thread(root, w, c)
                                            })),
                                    )
                                    .child(
                                        div()
                                            .h_flex()
                                            .justify_end()
                                            .gap_1()
                                            .px_2()
                                            .py_1()
                                            .border_t_1()
                                            .border_color(skin.border)
                                            .bg(skin.surface.opacity(0.6))
                                            .when_some(go_label, |d, go_label| {
                                                d.child(
                                                    Button::new(("overview-goto", index))
                                                        .ghost()
                                                        .xsmall()
                                                        .cursor_pointer()
                                                        .text_color(skin.muted)
                                                        .label(go_label)
                                                        .tooltip(
                                                            "Show this thread location in the diff",
                                                        )
                                                        .on_click(cx.listener(
                                                            move |a, _, w, c| {
                                                                a.jump_to_thread(root, w, c)
                                                            },
                                                        )),
                                                )
                                            })
                                            .child(
                                                Button::new(("overview-open", index))
                                                    .ghost()
                                                    .xsmall()
                                                    .cursor_pointer()
                                                    .text_color(skin.muted)
                                                    .label("Open thread")
                                                    .tooltip("Read and reply")
                                                    .on_click(cx.listener(move |a, _, w, c| {
                                                        a.show_thread(root, w, c)
                                                    })),
                                            ),
                                    );
                                body = body.child(card);
                            }
                            _ => {
                                let c = &active.snapshot.overview.conversation[index];
                                body = body.child(
                                    div()
                                        .v_flex()
                                        .gap_2()
                                        .p_2()
                                        .bg(skin.raised)
                                        .rounded_md()
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_color(skin.accent)
                                                        .child(c.author.clone()),
                                                )
                                                .when_some(c.created_at.as_deref(), |d, at| {
                                                    d.child(
                                                        div()
                                                            .text_size(px(11.))
                                                            .text_color(skin.muted)
                                                            .child(short_timestamp(at)),
                                                    )
                                                }),
                                        )
                                        .child(
                                            TextView::markdown(
                                                format!("conversation-{index}"),
                                                visible_markdown(&c.body),
                                            )
                                            .selectable(true)
                                            .text_size(px(12.)),
                                        ),
                                );
                            }
                        }
                    }
                    if total == 0 {
                        body = body.child(
                            div()
                                .text_color(skin.muted)
                                .child("This saved review contains no comments."),
                        );
                    }
                    if total > 20 {
                        body = body.child(
                            div()
                                .h_flex()
                                .gap_2()
                                .child(
                                    Button::new("comments-prev")
                                        .ghost()
                                        .small()
                                        .label("Previous")
                                        .disabled(page == 0)
                                        .on_click(cx.listener(|a, _, _, c| {
                                            a.comment_page = a.comment_page.saturating_sub(1);
                                            c.notify();
                                        })),
                                )
                                .child(format!(
                                    "{}–{} of {total}",
                                    start + 1,
                                    (start + 20).min(total)
                                ))
                                .child(
                                    Button::new("comments-next")
                                        .ghost()
                                        .small()
                                        .label("Next")
                                        .disabled(start + 20 >= total)
                                        .on_click(cx.listener(|a, _, _, c| {
                                            a.comment_page += 1;
                                            c.notify();
                                        })),
                                ),
                        );
                    }
                }
                SESSIONS_TAB => {
                    if let Some(sessions) = &active.snapshot.overview.sessions {
                        body = body.child(self.sessions_tab(sessions, cx));
                    }
                }
                3 => {
                    if self.annotations.is_empty() {
                        body = body.child(
                            div()
                                .text_size(px(12.))
                                .text_color(skin.muted)
                                .child("No annotations for this review."),
                        );
                    }
                    for (index, n) in self.annotations.iter().enumerate() {
                        let color = skin.severity(n.severity);
                        let place = match &n.anchor {
                            Anchor::File { path } => path.clone(),
                            Anchor::Lines {
                                path, start, end, ..
                            } if start == end => format!("{path}:{start}"),
                            Anchor::Lines {
                                path, start, end, ..
                            } => format!("{path}:{start}–{end}"),
                        };
                        body = body.child(
                            Button::new(("annotation", index))
                                .ghost()
                                .small()
                                .cursor_pointer()
                                .justify_start()
                                .child(
                                    div()
                                        .v_flex()
                                        .items_start()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .h_flex()
                                                .gap_2()
                                                .child(div().size(px(8.)).rounded_full().bg(color))
                                                .child(
                                                    div().text_size(px(12.)).child(n.title.clone()),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(skin.muted)
                                                .font_family(crate::theme::code_font())
                                                .child(format!("{place} · {}", n.source)),
                                        ),
                                )
                                .on_click(
                                    cx.listener(move |a, _, w, c| {
                                        a.jump_to_annotation(index, w, c)
                                    }),
                                ),
                        );
                    }
                }
                _ => {
                    let overview = &active.snapshot.overview;
                    body=body.child(div().text_size(px(11.)).text_color(skin.muted).whitespace_normal().child(if overview.captured_at.is_some(){"This revision includes the saved status. Reload directly for current status."}else{"The saved review did not capture the checks; reload it from the provider to bring them in."}));
                    for kind in ["Gate", "Workflow", "Check", "Status", "Pipeline", "Job"] {
                        let checks: Vec<_> =
                            overview.checks.iter().filter(|c| c.kind == kind).collect();
                        if checks.is_empty() {
                            continue;
                        }
                        let done = checks.iter().filter(|c| c.status == "completed").count();
                        body = body
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(skin.muted)
                                    .child(format!("{} · {done}/{} completed", kind, checks.len())),
                            )
                            .child(
                                div().h(px(3.)).w_full().bg(skin.raised).child(
                                    div()
                                        .h_full()
                                        .w(relative(done as f32 / checks.len() as f32))
                                        .bg(skin.accent),
                                ),
                            );
                        for (i, check) in checks.iter().enumerate() {
                            let status = check.conclusion.as_deref().unwrap_or(&check.status);
                            let color = match status {
                                "success" => skin.positive,
                                "failure" | "timed_out" | "error" => skin.negative,
                                "in_progress" | "running" | "created" | "manual" | "queued"
                                | "pending" | "waiting" => skin.warning,
                                _ => skin.muted,
                            };
                            let mut row = div()
                                .h_flex()
                                .gap_2()
                                .py_1()
                                .child(div().text_color(color).child("●"))
                                .child(
                                    div()
                                        .v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().text_ellipsis().child(check.name.clone()))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(color)
                                                .child(status.replace('_', " ")),
                                        ),
                                );
                            if let Some(url) = &check.url {
                                let url = url.clone();
                                row = row.child(
                                    Button::new(format!("check-{kind}-{i}"))
                                        .ghost()
                                        .small()
                                        .cursor_pointer()
                                        .label("↗")
                                        .accessibility_label("Open check details")
                                        .on_click(move |_, _, cx| cx.open_url(&url)),
                                );
                            }
                            body = body.child(row);
                        }
                    }
                    for notice in &overview.notices {
                        body = body.child(
                            div()
                                .text_size(px(11.))
                                .text_color(skin.warning)
                                .whitespace_normal()
                                .child(notice.clone()),
                        );
                    }
                    if overview.captured_at.is_some()
                        && overview.checks.is_empty()
                        && overview.notices.is_empty()
                    {
                        body = body.child("This revision reported no checks.");
                    }
                }
            }
        }
        pane.child(body)
            .w(px(self.overview_width))
            .flex_shrink_0()
            .into_any_element()
    }
    /// A local compare's commits, oldest first, each with the agent trailers it carries.
    fn commit_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let skin = self.skin();
        let list = self.active.as_ref()?.snapshot.overview.commits.as_ref()?;
        let mut section = div().v_flex().gap_1().flex_shrink_0().child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("Commits · {}", list.commits.len())),
                )
                .when(!list.commits.is_empty(), |d| {
                    d.child(
                        Button::new("commit-groups")
                            .ghost()
                            .xsmall()
                            .cursor_pointer()
                            .label(if self.group_by_commit {
                                "Show files by folder"
                            } else {
                                "Group files by commit"
                            })
                            .on_click(cx.listener(|a, _, _, c| a.toggle_commit_groups(c))),
                    )
                }),
        );
        if list.truncated {
            section = section.child(
                div()
                    .text_size(px(11.))
                    .text_color(skin.warning)
                    .whitespace_normal()
                    .child(format!(
                        "List truncated: the range has more than {COMMIT_LIMIT} commits, and only the newest {COMMIT_LIMIT} are listed."
                    )),
            );
        }
        if list.commits.is_empty() {
            section = section.child(
                div()
                    .text_size(px(11.))
                    .text_color(skin.muted)
                    .child("This range has no commits."),
            );
        }
        for (index, c) in list.commits.iter().enumerate() {
            let opens = list.open_request(index).is_some();
            section = section.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .w_full()
                    .text_size(px(12.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(crate::theme::code_font())
                            .text_color(skin.muted)
                            .child(c.short_sha().to_owned()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .child(c.subject.clone()),
                    )
                    .children(c.chips().into_iter().map(|chip| {
                        div()
                            .flex_shrink_0()
                            .px_1()
                            .rounded_sm()
                            .bg(skin.accent.opacity(0.12))
                            .text_color(skin.accent)
                            .text_size(px(10.))
                            .child(chip)
                    }))
                    .when(opens, |d| {
                        d.child(
                            Button::new(("commit-open", index))
                                .ghost()
                                .xsmall()
                                .cursor_pointer()
                                .label("Open this commit")
                                .tooltip(format!(
                                    "Open {} alone as a new local review",
                                    c.short_sha()
                                ))
                                .on_click(cx.listener(move |a, _, _, c| a.open_commit(index, c))),
                        )
                    }),
            );
        }
        Some(section.into_any_element())
    }
    /// The overview's tabs. Sessions comes last and only for reviews that carry them, so other
    /// providers keep the same four tabs at the same positions.
    fn overview_tabs(&self) -> &'static [&'static str] {
        let sessions = self
            .active
            .as_ref()
            .is_some_and(|a| a.snapshot.overview.sessions.is_some());
        overview_tab_labels(sessions)
    }
    /// The selected tab, or the first one when the selection belongs to a review with more tabs.
    fn shown_overview_tab(&self) -> usize {
        if self.overview_tab < self.overview_tabs().len() {
            self.overview_tab
        } else {
            0
        }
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
    fn sessions_tab(&self, sessions: &AgentSessions, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let caution = matches!(
            sessions.coverage,
            SessionCoverage::Incomplete | SessionCoverage::Unavailable
        );
        let mut list = div().v_flex().gap_2().flex_shrink_0().child(
            div()
                .text_size(px(12.))
                .text_color(if caution { skin.warning } else { skin.muted })
                .whitespace_normal()
                .child(sessions.coverage_line()),
        );
        for (index, row) in sessions.rows.iter().enumerate() {
            let when = match (&row.last_activity_at, &row.started_at) {
                (Some(active), _) => short_timestamp(active),
                (None, Some(started)) => format!("started {}", short_timestamp(started)),
                (None, None) => String::new(),
            };
            let id = row.id.clone();
            list = list.child(
                div()
                    .v_flex()
                    .gap_1()
                    .p_2()
                    .w_full()
                    .flex_shrink_0()
                    .border_1()
                    .border_color(skin.border)
                    .rounded_md()
                    .bg(skin.base.opacity(0.45))
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(row.agent.is_none(), |d| d.text_color(skin.muted))
                                    .child(row.agent.clone().unwrap_or("Unknown agent".into())),
                            )
                            .child(div().text_size(px(11.)).text_color(skin.muted).child(when)),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .items_center()
                            .text_size(px(11.))
                            .text_color(skin.muted)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_ellipsis()
                                    .child(row.model.clone().unwrap_or("Unknown model".into())),
                            )
                            .child(
                                div()
                                    .font_family(crate::theme::code_font())
                                    .child(row.short_id()),
                            )
                            .child(
                                Button::new(("session-copy", index))
                                    .ghost()
                                    .xsmall()
                                    .cursor_pointer()
                                    .label("Copy ID")
                                    .tooltip(row.id.clone())
                                    .accessibility_label("Copy session ID")
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        c.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                                        a.status = "Copied session ID".into();
                                        c.notify();
                                    })),
                            ),
                    ),
            );
        }
        if self.entire_change_url().is_some() {
            list = list.child(
                div().child(
                    Button::new("sessions-open-entire")
                        .ghost()
                        .small()
                        .cursor_pointer()
                        .label("Open Change in Entire")
                        .tooltip("Full session records live on Entire")
                        .on_click(cx.listener(|a, _, w, c| a.command(Command::OpenInEntire, w, c))),
                ),
            );
        }
        list.into_any_element()
    }
    /// A compare's releases, oldest first: each narrows the tree or opens as its own compare.
    fn release_timeline(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let skin = self.skin();
        let snapshot = &self.active.as_ref()?.snapshot;
        let refs = snapshot.remote.as_ref()?.compare.as_ref()?;
        let releases = &snapshot.overview.releases;
        if releases.is_empty() {
            return self.releases_pending.as_ref().map(|_| {
                div()
                    .text_size(px(12.))
                    .text_color(skin.muted)
                    .child("Loading releases…")
                    .into_any_element()
            });
        }
        let mut timeline = div().v_flex().gap_2().flex_shrink_0().child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(format!("Releases · {}", releases.len())),
                )
                .when(self.release_filter.is_some(), |d| {
                    d.child(
                        Button::new("release-all")
                            .ghost()
                            .xsmall()
                            .cursor_pointer()
                            .label("Show all files")
                            .tooltip("Stop narrowing the file tree to one release")
                            .on_click(cx.listener(|a, _, _, c| a.filter_release(None, c))),
                    )
                }),
        );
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
            let mut card = div()
                .v_flex()
                .gap_1()
                .p_2()
                .w_full()
                .flex_shrink_0()
                .border_1()
                .border_color(if selected { skin.accent } else { skin.border })
                .rounded_md()
                .bg(if selected {
                    skin.accent.opacity(0.08)
                } else {
                    skin.base.opacity(0.45)
                })
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().size(px(8.)).rounded_full().bg(if selected {
                            skin.accent
                        } else {
                            skin.muted
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_ellipsis()
                                .font_family(crate::theme::code_font())
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(name.clone()),
                        )
                        .when_some(r.date.as_deref(), |d, at| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(skin.muted)
                                    .child(short_timestamp(at)),
                            )
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(skin.muted)
                        .child(format!("{} commits · {} files", r.commits, r.files.len()))
                        .child(
                            div()
                                .text_color(skin.positive)
                                .child(format!("+{additions}")),
                        )
                        .child(
                            div()
                                .text_color(skin.negative)
                                .child(format!("−{deletions}")),
                        ),
                );
            let mut actions = div()
                .h_flex()
                .gap_1()
                // A release whose files the compare leaves out would narrow the tree to nothing.
                .when(!r.files.is_empty(), |d| {
                    d.child(
                        Button::new(("release-files", index))
                            .ghost()
                            .xsmall()
                            .cursor_pointer()
                            .label(if selected {
                                "Show all files"
                            } else {
                                "Show its files"
                            })
                            .when(selected, |b| b.text_color(skin.accent))
                            .tooltip(format!("Narrow the file tree to the files {name} touched"))
                            .on_click(cx.listener(move |a, _, _, c| {
                                let next = (a.release_filter != Some(index)).then_some(index);
                                a.filter_release(next, c)
                            })),
                    )
                })
                .child(
                    Button::new(("release-open", index))
                        .ghost()
                        .xsmall()
                        .cursor_pointer()
                        .label("Open this step")
                        .tooltip("Open this release's changes as a compare of their own")
                        .on_click(cx.listener(move |a, _, _, c| a.open_release_step(index, c))),
                );
            if r.notes.is_some() {
                actions = actions.child(
                    Button::new(("release-notes", index))
                        .ghost()
                        .xsmall()
                        .cursor_pointer()
                        .label(if open_notes { "Hide notes" } else { "Notes" })
                        .on_click(cx.listener(move |a, _, _, c| {
                            if !a.release_notes.remove(&index) {
                                a.release_notes.insert(index);
                            }
                            c.notify();
                        })),
                );
            }
            if let Some(url) = r.url.clone() {
                actions = actions.child(
                    Button::new(("release-link", index))
                        .ghost()
                        .xsmall()
                        .cursor_pointer()
                        .label("↗")
                        .tooltip(url.clone())
                        .accessibility_label("Open the release page")
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            card = card.child(actions);
            if let Some(notes) = r.notes.as_deref().filter(|_| open_notes) {
                card = card.child(
                    TextView::markdown(format!("release-notes-{index}"), visible_markdown(notes))
                        .selectable(true)
                        .text_size(px(12.)),
                );
            }
            timeline = timeline.child(card);
        }
        Some(timeline.into_any_element())
    }
}

const SESSIONS_TAB: usize = 4;

fn overview_tab_labels(sessions: bool) -> &'static [&'static str] {
    const TABS: [&str; 5] = [
        "Description",
        "Comments",
        "Checks",
        "Annotations",
        "Sessions",
    ];
    if sessions {
        &TABS
    } else {
        &TABS[..SESSIONS_TAB]
    }
}

/// Moves one tab left or right, wrapping over the `count` tabs on show.
fn step_tab(current: usize, count: usize, forward: bool) -> usize {
    if forward {
        (current + 1) % count
    } else {
        (current + count - 1) % count
    }
}

#[cfg(test)]
mod tab_tests {
    use super::{SESSIONS_TAB, overview_tab_labels, step_tab};

    #[test]
    fn sessions_tab_shows_only_for_reviews_with_sessions() {
        assert_eq!(
            overview_tab_labels(false),
            ["Description", "Comments", "Checks", "Annotations"]
        );
        assert_eq!(overview_tab_labels(true).len(), 5);
        assert_eq!(overview_tab_labels(true)[SESSIONS_TAB], "Sessions");
    }

    #[test]
    fn left_and_right_wrap_over_the_visible_tabs() {
        for count in [4, 5] {
            assert_eq!(step_tab(count - 1, count, true), 0);
            assert_eq!(step_tab(0, count, false), count - 1);
            assert_eq!(step_tab(1, count, true), 2);
            assert_eq!(step_tab(2, count, false), 1);
        }
    }
}

/// This is provider coverage, not an inference from an empty saved list or
/// provider notice/error text. Replace it with typed capture state when Entire
/// discussion reads are integrated into the service and saved snapshots.
fn conversation_coverage_notice(provider: Option<&ProviderId>) -> Option<&'static str> {
    (provider == Some(&ProviderId::ENTIRE)).then_some(
        "Entire discussions and findings are not imported into this saved review. The counts below describe saved content only, not the complete remote conversation. Local drafts remain available.",
    )
}

#[cfg(test)]
mod coverage_tests {
    use super::conversation_coverage_notice;
    use diffz_core::domain::ProviderId;

    #[test]
    fn entire_conversation_coverage_is_explicit_independent_of_saved_counts() {
        // Counts/drafts deliberately are not inputs: coverage must remain
        // visible both for an empty snapshot and for one with local drafts.
        let notice = conversation_coverage_notice(Some(&ProviderId::ENTIRE)).unwrap();
        assert!(notice.contains("discussions and findings are not imported"));
        assert!(notice.contains("saved content only"));
        assert!(notice.contains("Local drafts remain available"));
    }

    #[test]
    fn conversation_coverage_does_not_relabel_other_providers_or_local_reviews() {
        for provider in [None, Some(&ProviderId::GITHUB), Some(&ProviderId::GITLAB)] {
            assert_eq!(conversation_coverage_notice(provider), None);
        }
    }
}
