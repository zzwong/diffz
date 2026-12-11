use crate::app::{
    Workbench,
    conversation::{Load, list_status, placement_summary},
};
use diffz_core::{
    discussion::{
        AuthorFilter, ConversationGroup, ConversationKind, ConversationRow, DiscussionDetail,
        FindingFilter, Placement,
    },
    review_details::{short_timestamp, visible_markdown},
};
use gpui_kit::component::{Disableable, Sizable, StyledExt, button::*, text::TextView};
use gpui_kit::{prelude::*, *};

const PAGE: usize = 20;
const MAX_PATCH_LINES: usize = 200;

impl Workbench {
    /// The Comments tab's section for an Entire Change: a typed load state, filters,
    /// and rows grouped by file. Nothing here is saved with the review.
    pub(crate) fn entire_conversation(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let state = &self.conversation;
        let warn = matches!(state.list, Load::Failed(_))
            || matches!(&state.list, Load::Loaded(r) if r.more);
        let mut pane = div()
            .v_flex()
            .gap_2()
            .flex_shrink_0()
            .pb_2()
            .border_b_1()
            .border_color(skin.border)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Findings and discussions on Entire"),
                    )
                    .child(
                        Button::new("entire-conversation-load")
                            .ghost()
                            .small()
                            .cursor_pointer()
                            .label(match state.list {
                                Load::NotLoaded => "Load",
                                Load::Loading => "Loading…",
                                Load::Failed(_) => "Try again",
                                Load::Loaded(_) => "Reload",
                            })
                            .disabled(matches!(state.list, Load::Loading))
                            .on_click(cx.listener(|a, _, _, c| a.load_conversation(c))),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(if warn { skin.warning } else { skin.muted })
                    .whitespace_normal()
                    .child(list_status(&state.list)),
            );
        let Load::Loaded(loaded) = &state.list else {
            return pane.into_any_element();
        };
        if loaded.rows.is_empty() {
            return pane.into_any_element();
        }
        pane = pane
            .child(
                self.conversation_filter(
                    "Authors",
                    [
                        ("All", AuthorFilter::All),
                        ("Agents and automation", AuthorFilter::Agents),
                        ("People", AuthorFilter::People),
                    ]
                    .map(|(label, f)| (label, state.authors == f, f)),
                    |a, f| a.conversation.authors = f,
                    cx,
                ),
            )
            .child(
                self.conversation_filter(
                    "Findings",
                    [
                        ("Open, not stale", FindingFilter::OpenCurrent),
                        ("All", FindingFilter::All),
                    ]
                    .map(|(label, f)| (label, state.findings == f, f)),
                    |a, f| a.conversation.findings = f,
                    cx,
                ),
            );
        let visible = state.visible();
        if let Some(summary) =
            placement_summary(visible.iter().map(|(_, r)| *r), state.marks_hidden)
        {
            pane = pane.child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(skin.muted)
                            .whitespace_normal()
                            .child(summary),
                    )
                    .child(
                        Button::new("entire-finding-marks")
                            .ghost()
                            .xsmall()
                            .cursor_pointer()
                            .label(if state.marks_hidden {
                                "Show on diff"
                            } else {
                                "Hide from diff"
                            })
                            .on_click(cx.listener(|a, _, _, c| a.toggle_finding_marks(c))),
                    ),
            );
        }
        let hidden = loaded.rows.len() - visible.len();
        if hidden > 0 {
            pane = pane.child(
                div()
                    .text_size(px(11.))
                    .text_color(skin.muted)
                    .child(format!("{hidden} hidden by these filters")),
            );
        }
        let pages = visible.len().div_ceil(PAGE).max(1);
        let page = state.page.min(pages - 1);
        let mut group: Option<&ConversationGroup> = None;
        for &(index, row) in visible.iter().skip(page * PAGE).take(PAGE) {
            if group != Some(&row.group) {
                group = Some(&row.group);
                pane = pane.child(
                    div()
                        .pt_1()
                        .text_size(px(11.))
                        .text_color(skin.muted)
                        .font_family(crate::theme::code_font())
                        .text_ellipsis()
                        .child(match &row.group {
                            ConversationGroup::File(path) => path.clone(),
                            ConversationGroup::Change => "Findings on the whole Change".into(),
                            ConversationGroup::Discussions => "Discussions".into(),
                        }),
                );
            }
            pane = pane.child(self.conversation_row(index, row, cx));
            if state.selected == Some(index) {
                pane = pane.child(self.conversation_detail(index, row));
            }
        }
        if pages > 1 {
            pane = pane.child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(
                        Button::new("entire-conversation-prev")
                            .ghost()
                            .small()
                            .label("Previous")
                            .disabled(page == 0)
                            .on_click(cx.listener(move |a, _, _, c| {
                                a.conversation.page = page.saturating_sub(1);
                                c.notify();
                            })),
                    )
                    .child(format!(
                        "{}–{} of {}",
                        page * PAGE + 1,
                        ((page + 1) * PAGE).min(visible.len()),
                        visible.len()
                    ))
                    .child(
                        Button::new("entire-conversation-next")
                            .ghost()
                            .small()
                            .label("Next")
                            .disabled(page + 1 >= pages)
                            .on_click(cx.listener(move |a, _, _, c| {
                                a.conversation.page = page + 1;
                                c.notify();
                            })),
                    ),
            );
        }
        pane.into_any_element()
    }

    fn conversation_filter<F: Copy + 'static>(
        &self,
        name: &'static str,
        options: impl IntoIterator<Item = (&'static str, bool, F)>,
        set: fn(&mut Workbench, F),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let mut row = div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .text_size(px(11.))
            .child(div().text_color(skin.muted).child(format!("{name}:")));
        for (i, (label, chosen, value)) in options.into_iter().enumerate() {
            row = row.child(
                Button::new((name, i))
                    .ghost()
                    .xsmall()
                    .cursor_pointer()
                    .label(label)
                    .when(chosen, |b| {
                        b.bg(skin.accent.opacity(0.15)).text_color(skin.accent)
                    })
                    .on_click(cx.listener(move |a, _, _, c| {
                        set(a, value);
                        a.conversation.page = 0;
                        a.merge_annotations();
                        c.notify();
                    })),
            );
        }
        row.into_any_element()
    }

    fn conversation_row(
        &self,
        index: usize,
        row: &ConversationRow,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let mut tags = div().h_flex().flex_wrap().gap_2().text_size(px(11.)).child(
            div().text_color(skin.accent).child(match row.kind {
                ConversationKind::Finding => "Finding",
                ConversationKind::Discussion => "Discussion",
                ConversationKind::Unknown => "Unknown kind",
            }),
        );
        if let Some(f) = &row.finding {
            if let Some(severity) = f.severity.as_deref().filter(|s| !s.is_empty()) {
                tags = tags.child(
                    div()
                        .text_color(match severity {
                            "high" => skin.negative,
                            "medium" => skin.warning,
                            _ => skin.muted,
                        })
                        .child(bounded(severity, 32)),
                );
            }
            tags = tags.child(div().text_color(skin.muted).child(bounded(&f.status, 32)));
            if f.stale_outcome == "stale" {
                tags = tags.child(div().text_color(skin.warning).child("stale"));
            }
        } else if row.resolved {
            tags = tags.child(div().text_color(skin.muted).child("resolved"));
        }
        let hidden = self.conversation.marks_hidden;
        let suffix = if hidden { " (hidden)" } else { "" };
        let placement = row.placement.as_ref().map(|p| match p {
            Placement::Lines { path, start, end } if start == end => {
                (!hidden, format!("On the diff at {path}:{start}{suffix}"))
            }
            Placement::Lines { path, start, end } => (
                !hidden,
                format!("On the diff at {path}:{start}–{end}{suffix}"),
            ),
            Placement::File { path } => (!hidden, format!("Marks the file {path}{suffix}")),
            Placement::Change => (false, "On the whole Change".into()),
            Placement::Unplaced(why) => (false, format!("Not on the diff: {}.", why.reason())),
        });
        let messages = match (&row.discussion_id, row.message_count) {
            (None, _) => "no reply thread".to_string(),
            (Some(_), 1) => "1 message".into(),
            (Some(_), n) => format!("{n} messages"),
        };
        Button::new(("entire-conversation-row", index))
            .ghost()
            .cursor_pointer()
            .h_auto()
            .w_full()
            .flex_shrink_0()
            .justify_start()
            .border_1()
            .border_color(if self.conversation.selected == Some(index) {
                skin.accent
            } else {
                skin.border
            })
            .rounded_md()
            .bg(skin.base.opacity(0.45))
            .accessibility_label(format!("{} by {}", row.title, row.author))
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .p_2()
                    .w_full()
                    .min_w_0()
                    .text_left()
                    .child(tags)
                    .child(
                        div()
                            .text_size(px(12.))
                            .whitespace_normal()
                            .child(bounded(&row.title, 200)),
                    )
                    .when_some(placement, |d, (placed, text)| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(if placed { skin.accent } else { skin.muted })
                                .whitespace_normal()
                                .child(bounded(&text, 300)),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(skin.muted)
                            .text_ellipsis()
                            .child(format!(
                                "{} · {messages} · {}",
                                bounded(&row.author, 80),
                                short_timestamp(&row.last_activity)
                            )),
                    ),
            )
            .on_click(cx.listener(move |a, _, _, c| a.select_conversation(index, c)))
            .into_any_element()
    }

    /// The selected row: the finding's text and suggested changes, read-only,
    /// then its reply thread.
    fn conversation_detail(&self, index: usize, row: &ConversationRow) -> AnyElement {
        let skin = self.skin();
        let mut detail = div()
            .v_flex()
            .gap_2()
            .ml_3()
            .pl_2()
            .border_l_1()
            .border_color(skin.border)
            .flex_shrink_0();
        if let Some(f) = &row.finding {
            if let Some(path) = &f.location.file_path {
                let place = match (f.location.start_line, f.location.end_line) {
                    (Some(a), Some(b)) if b > a => format!("{path}:{a}–{b}"),
                    (Some(a), _) => format!("{path}:{a}"),
                    _ => path.clone(),
                };
                detail = detail.child(
                    div()
                        .text_size(px(11.))
                        .text_color(skin.muted)
                        .font_family(crate::theme::code_font())
                        .whitespace_normal()
                        .child(match row.placement {
                            Some(Placement::Lines { .. } | Placement::File { .. }) => {
                                format!("{place} in the code Entire reviewed, which is this diff's head")
                            }
                            _ => format!(
                                "{place} in the code Entire reviewed, which may differ from this diff"
                            ),
                        }),
                );
            }
            if let Some(body) = f.body.as_deref().filter(|b| !b.trim().is_empty()) {
                detail = detail.child(
                    TextView::markdown(format!("entire-finding-{index}"), visible_markdown(body))
                        .selectable(true)
                        .text_size(px(12.)),
                );
            }
            for change in &f.suggested_changes {
                detail = detail.child(div().text_size(px(11.)).text_color(skin.muted).child(
                    format!(
                        "Suggested change · {} · read-only",
                        bounded(&change.change_type, 40)
                    ),
                ));
                if let Some(instruction) = change.instruction.as_deref() {
                    detail = detail.child(
                        div()
                            .text_size(px(12.))
                            .whitespace_normal()
                            .child(bounded(instruction, 4000)),
                    );
                }
                if let Some(patch) = change.patch.as_deref() {
                    let mut code = div()
                        .v_flex()
                        .p_2()
                        .rounded_sm()
                        .bg(skin.raised)
                        .font_family(crate::theme::code_font())
                        .text_size(px(11.));
                    let total = patch.lines().count();
                    for line in patch.lines().take(MAX_PATCH_LINES) {
                        code = code.child(
                            div()
                                .whitespace_nowrap()
                                .text_color(if line.starts_with('+') && !line.starts_with("+++") {
                                    skin.positive
                                } else if line.starts_with('-') && !line.starts_with("---") {
                                    skin.negative
                                } else {
                                    skin.text
                                })
                                .child(if line.is_empty() {
                                    " ".into()
                                } else {
                                    line.to_string()
                                }),
                        );
                    }
                    if total > MAX_PATCH_LINES {
                        code = code.child(
                            div()
                                .text_color(skin.muted)
                                .child(format!("{} more lines", total - MAX_PATCH_LINES)),
                        );
                    }
                    detail = detail.child(code);
                }
            }
        }
        if row.discussion_id.is_none() {
            return detail.into_any_element();
        }
        detail = detail.child(match &self.conversation.thread {
            Load::NotLoaded | Load::Loading => div()
                .text_size(px(11.))
                .text_color(skin.muted)
                .child("Loading messages…"),
            Load::Failed(e) => div()
                .text_size(px(11.))
                .text_color(skin.warning)
                .whitespace_normal()
                .child(e.clone()),
            Load::Loaded(thread) => self.conversation_thread(index, thread),
        });
        detail.into_any_element()
    }

    fn conversation_thread(&self, index: usize, thread: &DiscussionDetail) -> Div {
        let skin = self.skin();
        let mut list = div().v_flex().gap_2();
        if thread.messages.is_empty() {
            return list.child(
                div()
                    .text_size(px(11.))
                    .text_color(skin.muted)
                    .child("No messages returned for this thread."),
            );
        }
        let message = |id: String, author: &str, at: &str, body: &str, reply: bool| {
            div()
                .v_flex()
                .gap_1()
                .when(reply, |d| d.ml_3())
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(skin.muted)
                        .child(format!(
                            "{} · {}",
                            bounded(
                                if author.trim().is_empty() {
                                    "unknown"
                                } else {
                                    author
                                },
                                80
                            ),
                            short_timestamp(at)
                        )),
                )
                .child(
                    TextView::markdown(id, visible_markdown(body))
                        .selectable(true)
                        .text_size(px(12.)),
                )
        };
        for (m, msg) in thread.messages.iter().enumerate() {
            list = list.child(message(
                format!("entire-message-{index}-{m}"),
                &msg.author,
                &msg.created_at,
                &msg.body,
                false,
            ));
            for (r, reply) in msg.replies.iter().enumerate() {
                list = list.child(message(
                    format!("entire-reply-{index}-{m}-{r}"),
                    &reply.author,
                    &reply.created_at,
                    &reply.body,
                    true,
                ));
            }
        }
        list
    }
}

fn bounded(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}
