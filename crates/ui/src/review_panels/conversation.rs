use super::{
    comments::press,
    item::{Body, Item, item, path_budget, path_tail},
};
use crate::{
    app::{
        Workbench,
        conversation::{Load, list_status, placement_summary},
    },
    design::{
        ButtonStyle, NoticeTone, Role, SPACE_4, SPACE_8, SPACE_12, Segment, TypeStyle as _, button,
        markdown, note, notice, section_heading, section_label, segmented,
    },
    theme::{Ground, Ink, Tone},
};
use diffz_core::{
    discussion::{
        AuthorFilter, ConversationGroup, ConversationKind, ConversationRow, DiscussionDetail,
        FindingFilter, Placement,
    },
    review_details::{short_timestamp, visible_markdown},
};
use gpui_kit::component::{Sizable as _, Size, spinner::Spinner};
use gpui_kit::{prelude::*, *};

const PAGE: usize = 20;
const MAX_PATCH_LINES: usize = 200;

impl Workbench {
    /// The Comments tab's section for an Entire Change: a typed load state, filters,
    /// and rows grouped by file. Nothing here is saved with the review.
    pub(crate) fn entire_conversation(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Surface;
        let state = &self.conversation;
        let mut heading =
            section_heading("entire-heading", "Findings and discussions", skin).first();
        if !matches!(state.list, Load::Loading) {
            heading = heading.action(
                button(
                    "entire-conversation-load",
                    match state.list {
                        Load::NotLoaded => "Load",
                        Load::Failed(_) => "Try again",
                        _ => "Reload",
                    },
                    skin,
                )
                .on(on)
                .on_click(cx.listener(|a, _, _, c| a.load_conversation(c))),
            );
        }
        let mut pane = div()
            .flex()
            .flex_col()
            .gap(SPACE_8)
            .flex_shrink_0()
            .child(heading);
        let status = list_status(&state.list);
        pane = pane.child(match &state.list {
            Load::Loading => div()
                .flex()
                .items_center()
                .gap(SPACE_8)
                .px(SPACE_8)
                .child(
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(skin.ink(Ink::Muted, skin.ground(on))),
                )
                .child(note("entire-conversation-status", status, skin, on))
                .into_any_element(),
            Load::Failed(_) => notice(
                "entire-conversation-status",
                NoticeTone::Warning,
                status,
                skin,
            )
            .into_any_element(),
            Load::Loaded(r) if r.more => notice(
                "entire-conversation-status",
                NoticeTone::Warning,
                status,
                skin,
            )
            .into_any_element(),
            _ => note("entire-conversation-status", status, skin, on).into_any_element(),
        });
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
                        ("Agents", AuthorFilter::Agents),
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
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(SPACE_8)
                    .child(div().flex_1().min_w_0().child(note(
                        "entire-placement",
                        summary,
                        skin,
                        on,
                    )))
                    .child(
                        button(
                            "entire-finding-marks",
                            if state.marks_hidden {
                                "Show on diff"
                            } else {
                                "Hide from diff"
                            },
                            skin,
                        )
                        .style(ButtonStyle::Quiet)
                        .on(on)
                        .on_click(cx.listener(|a, _, _, c| a.toggle_finding_marks(c))),
                    ),
            );
        }
        let hidden = loaded.rows.len() - visible.len();
        if hidden > 0 {
            pane = pane.child(note(
                "entire-hidden",
                format!("{hidden} hidden by these filters"),
                skin,
                on,
            ));
        }
        let pages = visible.len().div_ceil(PAGE).max(1);
        let page = state.page.min(pages - 1);
        let budget = path_budget(self.overview_width);
        let mut group: Option<&ConversationGroup> = None;
        for (shown, &(index, row)) in visible.iter().skip(page * PAGE).take(PAGE).enumerate() {
            if group != Some(&row.group) {
                group = Some(&row.group);
                let label = match &row.group {
                    ConversationGroup::File(path) => path_tail(path, "", budget),
                    ConversationGroup::Change => "Findings on the whole Change".into(),
                    ConversationGroup::Discussions => "Discussions".into(),
                };
                pane = pane.child(section_label(("entire-group", shown), label, skin, on));
            }
            pane = pane.child(self.conversation_row(index, row, budget, cx));
            if state.selected == Some(index) {
                pane = pane.child(self.conversation_detail(index, row));
            }
        }
        if pages > 1 {
            pane =
                pane.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(SPACE_8)
                        .child(div().flex_1().flex().children((page > 0).then(|| {
                            button("entire-conversation-prev", "Previous", skin)
                                .style(ButtonStyle::Quiet)
                                .on(on)
                                .on_click(cx.listener(move |a, _, _, c| {
                                    a.conversation.page = page.saturating_sub(1);
                                    c.notify();
                                }))
                        })))
                        .child(note(
                            "entire-conversation-range",
                            format!(
                                "{}–{} of {}",
                                page * PAGE + 1,
                                ((page + 1) * PAGE).min(visible.len()),
                                visible.len()
                            ),
                            skin,
                            on,
                        ))
                        .child(div().flex_1().flex().justify_end().children(
                            (page + 1 < pages).then(|| {
                                button("entire-conversation-next", "Next", skin)
                                    .style(ButtonStyle::Quiet)
                                    .on(on)
                                    .on_click(cx.listener(move |a, _, _, c| {
                                        a.conversation.page = page + 1;
                                        c.notify();
                                    }))
                            }),
                        )),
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
        let on = Ground::Surface;
        let options: Vec<_> = options.into_iter().collect();
        let chosen = options.iter().position(|o| o.1).unwrap_or(0);
        let values: Vec<F> = options.iter().map(|o| o.2).collect();
        let this = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .gap(SPACE_4)
            .child(
                div()
                    .px(SPACE_8)
                    .ty(Role::CaptionStrong)
                    .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                    .child(name),
            )
            .child(
                div().flex().child(
                    segmented(name, name, skin)
                        .on(on)
                        .segments(options.iter().map(|o| Segment::new(o.0)))
                        .chosen(chosen)
                        .on_pick(move |ix, _, cx| {
                            let _ = this.update(cx, |a, cx| {
                                set(a, values[ix]);
                                a.conversation.page = 0;
                                a.merge_annotations();
                                cx.notify();
                            });
                        }),
                ),
            )
            .into_any_element()
    }

    fn conversation_row(
        &self,
        index: usize,
        row: &ConversationRow,
        budget: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let mut entry = Item::new(("entire-conversation-row", index), bounded(&row.author, 80));
        entry.label = format!("{} by {}", row.title, row.author).into();
        entry.time = Some(short_timestamp(&row.last_activity));
        entry.chips.push(("Entire".into(), Some(Tone::Accent)));
        entry.chips.push((
            match row.kind {
                ConversationKind::Finding => "Finding",
                ConversationKind::Discussion => "Discussion",
                ConversationKind::Unknown => "Unknown kind",
            }
            .into(),
            None,
        ));
        if let Some(f) = &row.finding {
            if let Some(severity) = f.severity.as_deref().filter(|s| !s.is_empty()) {
                entry.chips.push((
                    bounded(severity, 32).into(),
                    match severity {
                        "high" => Some(Tone::Danger),
                        "medium" => Some(Tone::Warn),
                        _ => None,
                    },
                ));
            }
            entry.chips.push((bounded(&f.status, 32).into(), None));
            if f.stale_outcome == "stale" {
                entry.chips.push(("stale".into(), Some(Tone::Warn)));
            }
        } else if row.resolved {
            entry.chips.push(("resolved".into(), None));
        }
        entry.body = Some(Body::Plain(bounded(&row.title, 200)));
        let hidden = self.conversation.marks_hidden;
        let suffix = if hidden { " (hidden)" } else { "" };
        let placement = row.placement.as_ref().map(|p| match p {
            Placement::Lines { path, start, end } if start == end => {
                format!(
                    "On the diff at {}{suffix}",
                    path_tail(path, &format!(":{start}"), budget)
                )
            }
            Placement::Lines { path, start, end } => format!(
                "On the diff at {}{suffix}",
                path_tail(path, &format!(":{start}–{end}"), budget)
            ),
            Placement::File { path } => {
                format!("Marks the file {}{suffix}", path_tail(path, "", budget))
            }
            Placement::Change => "On the whole Change".into(),
            Placement::Unplaced(why) => format!("Not on the diff: {}.", why.reason()),
        });
        entry
            .notes
            .extend(placement.map(|text| bounded(&text, 300)));
        entry
            .notes
            .push(match (&row.discussion_id, row.message_count) {
                (None, _) => "no reply thread".to_string(),
                (Some(_), n) => diffz_core::plural::count(
                    usize::try_from(n).unwrap_or(usize::MAX),
                    "message",
                    "messages",
                ),
            });
        entry.selected = self.conversation.selected == Some(index);
        entry.press = Some(press(cx, move |a, _, c| a.select_conversation(index, c)));
        item(entry, skin, budget)
    }

    /// The selected row: the finding's text and suggested changes, read-only,
    /// then its reply thread.
    fn conversation_detail(&self, index: usize, row: &ConversationRow) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Surface;
        let ink = skin.ink(Ink::Text, skin.ground(on));
        let muted = skin.ink(Ink::Muted, skin.ground(on));
        let mut detail = div()
            .flex()
            .flex_col()
            .gap(SPACE_8)
            .ml(SPACE_12)
            .pl(SPACE_8)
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
                detail = detail.child(note(
                    ("entire-finding-place", index),
                    match row.placement {
                        Some(Placement::Lines { .. } | Placement::File { .. }) => {
                            format!(
                                "{place} in the code Entire reviewed, which is this diff's head"
                            )
                        }
                        _ => format!(
                            "{place} in the code Entire reviewed, which may differ from this diff"
                        ),
                    },
                    skin,
                    on,
                ));
            }
            if let Some(body) = f.body.as_deref().filter(|b| !b.trim().is_empty()) {
                detail = detail.child(markdown(
                    format!("entire-finding-{index}"),
                    visible_markdown(body),
                    skin,
                    on,
                ));
            }
            for (c, change) in f.suggested_changes.iter().enumerate() {
                detail = detail.child(note(
                    ("entire-change", index * 1000 + c),
                    format!(
                        "Suggested change · {} · read-only",
                        bounded(&change.change_type, 40)
                    ),
                    skin,
                    on,
                ));
                if let Some(instruction) = change.instruction.as_deref() {
                    detail = detail.child(
                        div()
                            .ty(Role::Body)
                            .text_color(ink)
                            .whitespace_normal()
                            .child(bounded(instruction, 4000)),
                    );
                }
                if let Some(patch) = change.patch.as_deref() {
                    let fill = skin.control(on);
                    let mut code = div()
                        .flex()
                        .flex_col()
                        .p(SPACE_8)
                        .rounded(crate::design::RADIUS_SM)
                        .bg(fill)
                        .ty(Role::Caption)
                        .mono();
                    let total = patch.lines().count();
                    for line in patch.lines().take(MAX_PATCH_LINES) {
                        code = code.child(
                            div()
                                .whitespace_nowrap()
                                .text_color(if line.starts_with('+') && !line.starts_with("+++") {
                                    skin.tone_ink(Tone::Ok, fill)
                                } else if line.starts_with('-') && !line.starts_with("---") {
                                    skin.tone_ink(Tone::Danger, fill)
                                } else {
                                    skin.ink(Ink::Text, fill)
                                })
                                .child(if line.is_empty() {
                                    " ".into()
                                } else {
                                    line.to_string()
                                }),
                        );
                    }
                    if total > MAX_PATCH_LINES {
                        code = code.child(div().text_color(skin.ink(Ink::Muted, fill)).child(
                            format!(
                                "{} more",
                                diffz_core::plural::count(total - MAX_PATCH_LINES, "line", "lines")
                            ),
                        ));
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
                .flex()
                .items_center()
                .gap(SPACE_8)
                .child(Spinner::new().with_size(Size::XSmall).color(muted))
                .child(note(
                    ("entire-thread-status", index),
                    "Loading messages…",
                    skin,
                    on,
                )),
            Load::Failed(e) => div().child(notice(
                ("entire-thread-status", index),
                NoticeTone::Warning,
                e.clone(),
                skin,
            )),
            Load::Loaded(thread) => self.conversation_thread(index, thread),
        });
        detail.into_any_element()
    }

    fn conversation_thread(&self, index: usize, thread: &DiscussionDetail) -> Div {
        let skin = self.skin();
        let on = Ground::Surface;
        let mut list = div().flex().flex_col().gap(SPACE_8);
        if thread.messages.is_empty() {
            return list.child(note(
                ("entire-thread-empty", index),
                "No messages returned for this thread.",
                skin,
                on,
            ));
        }
        let message = |id: String, author: &str, at: &str, body: &str, reply: bool| {
            div()
                .flex()
                .flex_col()
                .gap(SPACE_4)
                .when(reply, |d| d.ml(SPACE_12))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(SPACE_8)
                        .child(
                            div()
                                .ty(Role::Heading)
                                .text_color(skin.ink(Ink::Text, skin.ground(on)))
                                .child(bounded(
                                    if author.trim().is_empty() {
                                        "unknown"
                                    } else {
                                        author
                                    },
                                    80,
                                )),
                        )
                        .child(
                            div()
                                .ty(Role::Caption)
                                .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                                .child(short_timestamp(at)),
                        ),
                )
                .child(markdown(id, visible_markdown(body), skin, on))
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
