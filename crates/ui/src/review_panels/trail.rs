use crate::{
    app::{ApprovalRead, Workbench},
    commands::Command,
    design::{
        ButtonStyle, NoticeTone, ROW_HEIGHT_TWO_LINE, Role, SPACE_6, SPACE_8, SPACE_12, Status,
        TypeStyle as _, button, card, chip, disclosure, list_row, markdown, note, notice,
        panel_empty, panel_loading, section_heading, status_mark,
    },
    theme::{Ground, Ink, Tone},
};
use diffz_core::{
    domain::ProviderId,
    review_details::{short_timestamp, visible_markdown},
    trail::{self, Reviewer},
};
use gpui_kit::{prelude::*, *};

/// The shape that tells a reviewer's state without colour. Only a current approval is Done;
/// an unknown state waits.
pub(super) fn reviewer_status(reviewer: &Reviewer) -> Status {
    if reviewer.approved() {
        Status::Done
    } else if reviewer.status == "changes_requested" {
        Status::Failed
    } else if reviewer.stale {
        Status::Stale
    } else {
        Status::Waiting
    }
}

/// One approval event as an entry of the history's frame: a row with who did what, when and for
/// which commit, and the start of what they wrote under it.
fn approval_row(
    index: usize,
    event: &trail::ApprovalEvent,
    head: &str,
    skin: crate::theme::Skin,
) -> impl IntoElement {
    let commit: String = event.commit.as_deref().map_or_else(
        || "commit unavailable".into(),
        |c| c.chars().take(10).collect(),
    );
    let body = event
        .body
        .as_deref()
        .filter(|b| !b.trim().is_empty())
        .map(|b| super::item::preview(&visible_markdown(b), 300));
    let mut row = list_row(
        ("approval", index),
        format!("{} {}", event.author, event.action()),
        skin,
    )
    .on(Ground::Raised)
    .detail(format!("{} · {commit}", short_timestamp(&event.created_at)))
    .tooltip(event.describe());
    if event.on_earlier_commit(head) {
        row = row.chips([chip(
            ("approval-earlier", index),
            "On an earlier commit",
            Some(Tone::Warn),
            skin,
            Ground::Raised,
        )]);
    }
    // The comment can be a sentence or more, so it wraps under its row instead of being cut
    // to the end of the detail line.
    let mut entry = div()
        .id(("approval-entry", index))
        .test_support()
        .flex()
        .flex_col()
        .child(row);
    if let Some(body) = body {
        entry = entry.child(
            div()
                .px(SPACE_8)
                .pb(SPACE_8)
                .ty(Role::Caption)
                .text_color(skin.ink(Ink::Muted, skin.ground(Ground::Raised)))
                .whitespace_normal()
                .child(body),
        );
    }
    entry
}

impl Workbench {
    /// The parent Trail's title and intent, shown above the Change description.
    pub(super) fn trail_intent(&self, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let skin = self.skin();
        let on = Ground::Raised;
        let active = self.active.as_ref()?;
        let trail = active.snapshot.overview.trail.as_ref()?;
        let title = if trail.title.is_empty() {
            "Untitled Trail".to_string()
        } else {
            trail.title.clone()
        };
        let intent = match trail.intent.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                markdown("trail-intent", visible_markdown(text), skin, on).into_any_element()
            }
            _ => panel_empty("trail-intent-empty", "This Trail has no intent.", skin, on)
                .into_any_element(),
        };
        let changes = button("trail-changes", "Other Changes…", skin)
            .style(ButtonStyle::Quiet)
            .on(on)
            .tooltip("Choose another Change in this Trail")
            .on_click(cx.listener(|a, _, w, c| a.command(Command::TrailChanges, w, c)));
        let content = div()
            .flex()
            .flex_col()
            .px(SPACE_12)
            .py(SPACE_8)
            .child(
                section_heading("trail-heading", "Trail intent", skin)
                    .on(on)
                    .first()
                    .action(active.description_list.item("trail-action", changes)),
            )
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(SPACE_6)
                    .pb(SPACE_8)
                    .child(
                        div()
                            .flex_shrink_0()
                            .ty(Role::Caption)
                            .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                            .child(format!("#{}", trail.number)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .ty(Role::Heading)
                            .text_color(skin.ink(Ink::Text, skin.ground(on)))
                            .whitespace_normal()
                            .child(title),
                    ),
            )
            .child(intent);
        Some(vec![
            card("trail-card", "Trail intent", skin)
                .row(content)
                .into_any_element(),
        ])
    }

    /// Reviewer states saved with the Change, and its approval history on request.
    pub(super) fn reviewers(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let snapshot = &active.snapshot;
        let Some(remote) = snapshot
            .remote
            .as_ref()
            .filter(|r| r.provider == ProviderId::ENTIRE)
        else {
            return Vec::new();
        };
        let mut out: Vec<AnyElement> =
            vec![section_heading("reviewers-heading", "Reviewers", skin).into_any_element()];
        match &snapshot.overview.reviewers {
            None => out.push(
                panel_empty(
                    "reviewers-missing",
                    "The saved review did not capture reviewer states; reload it from Entire to bring them in.",
                    skin,
                    on,
                )
                .into_any_element(),
            ),
            Some(rows) if rows.is_empty() => out.push(
                panel_empty(
                    "reviewers-none",
                    "Entire reports no reviewers for this Change.",
                    skin,
                    on,
                )
                .into_any_element(),
            ),
            Some(rows) => out.push(
                card("reviewers", "Reviewers", skin)
                    .rows(rows.iter().enumerate().map(|(i, reviewer)| {
                        let (who, subtitle) = match &reviewer.name {
                            Some(name) => (
                                name.clone(),
                                format!("{} · {}", reviewer.login, reviewer.state()),
                            ),
                            None => (reviewer.login.clone(), reviewer.state()),
                        };
                        list_row(("reviewer", i), who, skin)
                            .on(Ground::Raised)
                            .leading(status_mark(
                                ("reviewer-mark", i),
                                reviewer_status(reviewer),
                                skin,
                                Ground::Raised,
                            ))
                            .detail(subtitle)
                    }))
                    .into_any_element(),
            ),
        }
        if let Some(text) = trail::approval_note(Some(remote)) {
            out.push(note("approval-note", text, skin, on).into_any_element());
        }
        let view = self
            .approvals
            .as_ref()
            .filter(|v| v.snapshot == snapshot.id && v.open);
        let this = cx.entity().downgrade();
        let history = disclosure("approval-history", "Approval history", view.is_some(), skin)
            .on(on)
            .panel_item()
            .on_toggle(move |_, _, cx| {
                let _ = this.update(cx, |a, cx| a.toggle_approvals(cx));
            });
        let mut item = active
            .description_list
            .item("history-action", history)
            .expanded(view.is_some());
        if matches!(view.map(|v| &v.read), Some(ApprovalRead::Read(events)) if !events.is_empty()) {
            // The caveat wraps above the first event, after the loading row goes away.
            item = item.reveal_below(ROW_HEIGHT_TWO_LINE * 3.);
        }
        out.push(item.into_any_element());
        let Some(view) = view else {
            return out;
        };
        match &view.read {
            ApprovalRead::Loading => out.push(
                panel_loading("approvals-loading", "Reading approval history…", skin, on)
                    .into_any_element(),
            ),
            ApprovalRead::Unavailable(reason) => out.push(
                notice(
                    "approvals-unavailable",
                    NoticeTone::Warning,
                    trail::history_unavailable(reason),
                    skin,
                )
                .into_any_element(),
            ),
            ApprovalRead::Read(events) if events.is_empty() => out.push(
                panel_empty("approvals-empty", trail::EMPTY_HISTORY, skin, on).into_any_element(),
            ),
            ApprovalRead::Read(events) => {
                out.push(
                    note("approvals-caveat", trail::HISTORY_CAVEAT, skin, on).into_any_element(),
                );
                out.push(
                    card("approvals", "Approval history", skin)
                        .rows(
                            events
                                .iter()
                                .enumerate()
                                .map(|(i, event)| approval_row(i, event, &remote.head, skin)),
                        )
                        .into_any_element(),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn reviewer(status: &str, stale: bool) -> Reviewer {
        Reviewer {
            login: "alice".into(),
            name: None,
            status: status.into(),
            stale,
        }
    }

    #[test]
    fn each_reviewer_state_has_its_own_shape() {
        let states = [
            reviewer_status(&reviewer("approved", false)),
            reviewer_status(&reviewer("changes_requested", false)),
            reviewer_status(&reviewer("approved", true)),
            reviewer_status(&reviewer("pending", false)),
        ];
        assert_eq!(
            states,
            [Status::Done, Status::Failed, Status::Stale, Status::Waiting]
        );
        for (i, a) in states.iter().enumerate() {
            for b in &states[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn an_unknown_state_waits_and_never_reads_as_done() {
        assert_eq!(
            reviewer_status(&reviewer("future_state", false)),
            Status::Waiting
        );
        assert_eq!(
            reviewer_status(&reviewer("future_state", true)),
            Status::Stale
        );
    }
}
