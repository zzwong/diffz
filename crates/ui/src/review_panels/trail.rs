use crate::{
    app::{ApprovalRead, Workbench},
    commands::Command,
};
use diffz_core::{domain::ProviderId, review_details::visible_markdown, trail};
use gpui_kit::component::{Sizable, StyledExt, button::*, text::TextView};
use gpui_kit::{prelude::*, *};

impl Workbench {
    /// The parent Trail's title and intent, shown above the Change description.
    pub(super) fn trail_intent(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let skin = self.skin();
        let trail = self.active.as_ref()?.snapshot.overview.trail.as_ref()?;
        let intent = match trail.intent.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                TextView::markdown("trail-intent", visible_markdown(text))
                    .selectable(true)
                    .text_size(px(13.))
                    .into_any_element()
            }
            _ => div()
                .text_color(skin.muted)
                .child("This Trail has no intent.")
                .into_any_element(),
        };
        let title = if trail.title.is_empty() {
            "Untitled Trail".to_string()
        } else {
            trail.title.clone()
        };
        Some(
            div()
                .v_flex()
                .gap_2()
                .p_3()
                .flex_shrink_0()
                .border_1()
                .border_color(skin.border)
                .rounded_md()
                .bg(skin.base.opacity(0.45))
                .child(
                    div()
                        .h_flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(skin.muted)
                                        .child(format!("Trail #{} · intent", trail.number)),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_normal()
                                        .child(title),
                                ),
                        )
                        .child(
                            Button::new("trail-changes")
                                .ghost()
                                .small()
                                .cursor_pointer()
                                .label("Other Changes…")
                                .tooltip("Choose another Change in this Trail")
                                .on_click(
                                    cx.listener(|a, _, w, c| {
                                        a.command(Command::TrailChanges, w, c)
                                    }),
                                ),
                        ),
                )
                .child(intent)
                .into_any_element(),
        )
    }

    /// Reviewer states saved with the Change, and its approval history on request.
    pub(super) fn reviewers(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let skin = self.skin();
        let snapshot = &self.active.as_ref()?.snapshot;
        let remote = snapshot
            .remote
            .as_ref()
            .filter(|r| r.provider == ProviderId::ENTIRE)?;
        let small = |text: String, color: Hsla| {
            div()
                .text_size(px(11.))
                .text_color(color)
                .whitespace_normal()
                .child(text)
        };
        let mut section = div().v_flex().gap_1().flex_shrink_0().child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .child("Reviewers"),
        );
        match &snapshot.overview.reviewers {
            None => {
                section = section.child(small(
                    "The saved review did not capture reviewer states; reload it from Entire to bring them in.".into(),
                    skin.muted,
                ))
            }
            Some(rows) if rows.is_empty() => {
                section = section.child(small(
                    "Entire reports no reviewers for this Change.".into(),
                    skin.muted,
                ))
            }
            Some(rows) => {
                for reviewer in rows {
                    let color = if reviewer.approved() {
                        skin.positive
                    } else if reviewer.status == "changes_requested" {
                        skin.negative
                    } else if reviewer.stale {
                        skin.warning
                    } else {
                        skin.muted
                    };
                    let who = match &reviewer.name {
                        Some(name) => format!("{name} ({})", reviewer.login),
                        None => reviewer.login.clone(),
                    };
                    section = section.child(
                        div()
                            .h_flex()
                            .gap_2()
                            .py_0p5()
                            .child(div().text_color(color).child("●"))
                            .child(
                                div()
                                    .v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().text_ellipsis().child(who))
                                    .child(small(reviewer.state(), color)),
                            ),
                    );
                }
            }
        }
        if let Some(note) = trail::approval_note(Some(remote)) {
            section = section.child(small(note.into(), skin.warning));
        }
        let view = self
            .approvals
            .as_ref()
            .filter(|v| v.snapshot == snapshot.id && v.open);
        section = section.child(
            div().h_flex().child(
                Button::new("approval-history")
                    .ghost()
                    .small()
                    .cursor_pointer()
                    .label(if view.is_some() {
                        "Hide approval history"
                    } else {
                        "Show approval history"
                    })
                    .on_click(cx.listener(|a, _, _, c| a.toggle_approvals(c))),
            ),
        );
        let Some(view) = view else {
            return Some(section.into_any_element());
        };
        match &view.read {
            ApprovalRead::Loading => {
                section = section.child(small("Reading approval history…".into(), skin.muted));
            }
            ApprovalRead::Unavailable(reason) => {
                section = section.child(small(trail::history_unavailable(reason), skin.warning));
            }
            ApprovalRead::Read(events) if events.is_empty() => {
                section = section.child(small(trail::EMPTY_HISTORY.into(), skin.muted));
            }
            ApprovalRead::Read(events) => {
                section = section.child(small(trail::HISTORY_CAVEAT.into(), skin.muted));
                for event in events {
                    let earlier = event.on_earlier_commit(&remote.head);
                    let mut row = div().v_flex().py_0p5().child(small(
                        event.summary(&remote.head),
                        if earlier { skin.warning } else { skin.text },
                    ));
                    if let Some(body) = event.body.as_deref().filter(|b| !b.trim().is_empty()) {
                        let plain = visible_markdown(body)
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        let mut preview: String = plain.chars().take(300).collect();
                        if plain.chars().count() > 300 {
                            preview.push('…');
                        }
                        row = row.child(small(preview, skin.muted));
                    }
                    section = section.child(row);
                }
            }
        }
        Some(section.into_any_element())
    }
}
