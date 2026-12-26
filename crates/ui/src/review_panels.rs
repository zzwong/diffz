use crate::{
    app::Workbench,
    commands::Command,
    design::{
        SPACE_4, SPACE_8, SPACE_12, description_text, description_title, list_row, menu, menu_row,
        panel_empty, panel_header, panel_summary, section_heading, summary_cell, title_selector,
    },
    theme::Ground,
};
use diffz_core::{
    domain::{LocalCapture, ProviderId, Snapshot},
    plural::count,
    review_details::{ReviewDecision, is_checkpoint_annotation, visible_markdown},
};
use gpui_kit::{prelude::*, *};

mod artifacts;
mod comments;
mod conversation;
mod description;
mod evidence;
#[cfg(test)]
pub(crate) use evidence::evidence_rows;
mod findings;
mod item;
pub(crate) use item::preview;
mod kind;
mod lists;
mod scroll;
mod thread;
mod trail;

pub(crate) use kind::{ContextKind, kinds_for};
use kind::{resolve, step};
pub(crate) use lists::CheckGroup;
pub(crate) use scroll::PanelList;

/// Only LocalGit appends a pair of short object IDs. Hosted titles are free text.
fn title_parts(snapshot: &Snapshot) -> (&str, Option<&str>) {
    let title = snapshot.title.as_str();
    if let Some(name) = crate::chrome::hosted_title(snapshot) {
        return (name, None);
    }
    if let Some(local) = &snapshot.local
        && local.capture == LocalCapture::Compare
        && let Some((name, pair)) = title.rsplit_once(" · ")
        && let Some((base, head)) = pair.split_once(" → ")
        && [base, head]
            .iter()
            .all(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return (name, Some(pair));
    }
    (title, None)
}

/// A check result is not a review decision. A closed or draft review keeps
/// its lifecycle state even if the snapshot also carries an earlier verdict.
fn review_summary(snapshot: &Snapshot) -> (&'static str, String) {
    let remote = snapshot.remote.as_ref();
    let status = match remote {
        Some(r) if r.compare.is_some() => "Read-only compare",
        Some(r) if r.merged => "Merged review",
        Some(r) if !r.open => "Closed review",
        Some(r) if r.draft => "Draft review",
        _ => match snapshot.overview.decision {
            Some(ReviewDecision::ChangesRequested) => "Changes requested",
            // GitHub and older GitLab snapshots can represent a single vote.
            Some(ReviewDecision::Approved) => "Approval recorded",
            None if remote.is_some() => "Open review",
            None => "Local review",
        },
    };
    let files = count(snapshot.patch.files.len(), "file", "files");
    let sentence = if let Some(remote) = remote {
        let head: String = remote.head.chars().take(10).collect();
        if remote.provider == ProviderId::ENTIRE {
            format!("The comment count for {head} excludes findings and discussions.")
        } else {
            format!("This review covers {files} at {head}.")
        }
    } else {
        format!("This review covers {files}.")
    };
    (status, sentence)
}

impl Workbench {
    /// The kinds the open review has.
    pub(crate) fn available_kinds(&self) -> &'static [ContextKind] {
        let artifacts = self.is_github_pr_review();
        let sessions = self.active.as_ref().is_some_and(|a| {
            a.snapshot.overview.sessions.is_some()
                || a.snapshot
                    .remote
                    .as_ref()
                    .is_some_and(|r| r.provider == ProviderId::ENTIRE)
        });
        kinds_for(artifacts, sessions)
    }

    /// The kind on show: the chosen one, or Description when the review lacks it.
    pub(crate) fn shown_kind(&self) -> ContextKind {
        resolve(self.context_kind, self.available_kinds())
    }

    /// A number the panel already holds for `kind`, without reading anything.
    pub(crate) fn kind_count(&self, kind: ContextKind) -> Option<usize> {
        let active = self.active.as_ref()?;
        let overview = &active.snapshot.overview;
        match kind {
            ContextKind::Description | ContextKind::Lenses => None,
            ContextKind::Evidence => self.evidence_count(),
            ContextKind::Comments => Some(self.comment_total()),
            ContextKind::Checks => overview.check_results().map(|v| v.checks.len()),
            ContextKind::Annotations => Some(
                self.report.unplaced()
                    + self
                        .annotations
                        .iter()
                        .filter(|annotation| !is_checkpoint_annotation(annotation))
                        .count(),
            ),
            ContextKind::Artifacts => match &self.artifacts.list {
                crate::app::conversation::Load::Loaded(list) => Some(list.items.len()),
                _ => None,
            },
            ContextKind::Sessions => overview.sessions.as_ref().map(|s| s.rows.len()),
        }
    }

    pub(crate) fn toggle_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu {
            self.context_menu = false;
            self.context_selector.focus(window, cx);
        } else {
            self.media.suspend_panel();
            self.context_menu = true;
            self.context_menu_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn choose_kind(
        &mut self,
        kind: ContextKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind != self.shown_kind() {
            self.media.leave_panel();
        }
        self.context_kind = kind;
        if kind == ContextKind::Lenses {
            self.lenses.open = true;
            self.ensure_generated_paths_input(window, cx);
        } else if kind == ContextKind::Artifacts {
            self.ensure_artifacts_loaded(cx);
        }
        self.context_menu = false;
        self.context_selector.focus(window, cx);
        cx.notify();
    }

    /// The header's title: the kind on show, as a control that opens the menu of kinds.
    pub(crate) fn context_selector(
        &self,
        shown: ContextKind,
        cx: &mut Context<Self>,
    ) -> crate::design::TitleSelector {
        title_selector("context-selector", shown.label(), self.skin())
            .on(Ground::Surface)
            .open(self.context_menu)
            .anchor(&self.context_anchor)
            .focus_handle(&self.context_selector)
            .on_click(cx.listener(|a, _, window, cx| a.toggle_context_menu(window, cx)))
    }

    fn context_header(
        &self,
        shown: ContextKind,
        cx: &mut Context<Self>,
    ) -> crate::design::PanelHeader {
        let skin = self.skin();
        let this = cx.entity().downgrade();
        panel_header("context-header", shown.label(), skin)
            .on(Ground::Surface)
            .selector(self.context_selector(shown, cx))
            .close_tip(crate::commands::tip("Close overview", Command::Inspector))
            .on_close(move |window, cx| {
                let _ = this.update(cx, |a, cx| a.command(Command::Inspector, window, cx));
            })
    }

    pub(crate) fn context_menu(
        &self,
        shown: ContextKind,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.context_menu {
            return None;
        }
        let skin = self.skin();
        let this = cx.entity().downgrade();
        let mut menu = menu(
            "context-menu",
            "Show in this panel",
            &self.context_anchor,
            skin,
        )
        .focus(&self.context_menu_focus)
        .return_focus(Some(self.context_selector.clone()))
        .on_dismiss({
            let this = this.clone();
            move |_, cx| {
                let _ = this.update(cx, |a, cx| {
                    a.context_menu = false;
                    cx.notify();
                });
            }
        });
        for (index, &kind) in self.available_kinds().iter().enumerate() {
            let this = this.clone();
            let mut row = list_row(("context-kind", index), kind.label(), skin)
                .current(kind == shown)
                .on_click(move |_, window, cx| {
                    let _ = this.update(cx, |a, cx| a.choose_kind(kind, window, cx));
                });
            if let Some(count) = self.kind_count(kind) {
                row = row.tail(count.to_string());
            }
            menu = menu.child(menu_row(row));
        }
        Some(menu.into_any_element())
    }

    pub(crate) fn inspector_width(&self, window: &Window) -> Pixels {
        // The outer edge belongs to the inspector allocation. Keep the
        // splitter and the source lane at their measured coordinates.
        if self.floating_inspector(window) {
            px(self.overview_width)
        } else {
            px(self.overview_width) - SPACE_8 - px(1.)
        }
    }

    pub(crate) fn inspector(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let shown = self.shown_kind();
        let (content, list) = if let Some(active) = &self.active {
            match shown {
                ContextKind::Description => (
                    self.description_tab(window, cx),
                    Some(&active.description_list),
                ),
                ContextKind::Comments => {
                    active.comments_list.begin_frame();
                    (self.comments_tab(cx), Some(&active.comments_list))
                }
                ContextKind::Evidence => {
                    (self.evidence_tab(window, cx), Some(&active.evidence_list))
                }
                ContextKind::Checks => (self.checks_tab(cx), Some(&active.checks_list)),
                ContextKind::Annotations => {
                    let mut body = self.report_panel(cx);
                    body.extend(self.annotations_tab(cx));
                    (body, Some(&active.annotations_list))
                }
                ContextKind::Lenses => (self.lens_navigation(cx), None),
                ContextKind::Artifacts => {
                    (self.artifacts_tab(window, cx), Some(&active.artifacts_list))
                }
                ContextKind::Sessions => (self.sessions_tab(cx), Some(&active.sessions_list)),
            }
        } else {
            (Vec::new(), None)
        };
        let docked_lens = shown == ContextKind::Lenses
            && self.lenses.open
            && !self.wide_lens()
            && !self.inline_lenses(window);
        // Opposite scroll inputs can restore the painted offset before the
        // next frame. Cancel the press on input, not just on a layout change.
        let interrupt_posters = move |app: &Self| {
            if shown == ContextKind::Description
                && let Some(d) = &app.media.description
            {
                d.interrupt_posters();
            }
        };
        let key_list = list.cloned();
        div()
            .id("review-overview")
            .test_support()
            .track_focus(&self.overview_focus)
            .tab_group()
            .on_hover(cx.listener(|a, hovered: &bool, _, _| a.overview_hovered = *hovered))
            .on_key_down(cx.listener(move |a, e: &KeyDownEvent, w, c| {
                if a.panel != crate::app::Panel::None || a.media.viewer.is_some() || a.context_menu
                {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "down" => {
                        w.focus_next(c);
                    }
                    "up" => {
                        w.focus_prev(c);
                    }
                    key @ ("left" | "right") => {
                        let shown = a.shown_kind();
                        if let Some(list) = &key_list {
                            list.return_focus(&a.context_selector, w, c);
                        }
                        a.media.leave_panel();
                        a.context_kind = step(shown, a.available_kinds(), key == "right");
                        if a.context_kind == ContextKind::Artifacts {
                            a.ensure_artifacts_loaded(c);
                        }
                    }
                    // An unlinked list may have no tab stops below the header.
                    key => {
                        let Some(list) = &key_list else { return };
                        if e.keystroke.modifiers.modified() || !list.scroll_key(key, w, c) {
                            return;
                        }
                        interrupt_posters(a);
                    }
                }
                c.stop_propagation();
                c.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(skin.surface)
            .border_l_1()
            .border_color(skin.border)
            .child(self.context_header(shown, cx))
            .child(
                div()
                    .id(format!("overview-scroll-{}", shown.id()))
                    .flex()
                    .flex_col()
                    .p(SPACE_12)
                    .gap(if shown == ContextKind::Lenses {
                        SPACE_4
                    } else {
                        SPACE_8
                    })
                    .when(docked_lens, |d| d.max_h(relative(0.50)))
                    .when(!docked_lens, |d| d.flex_1())
                    .min_h_0()
                    .overflow_y_scroll()
                    .test_support()
                    .on_scroll(cx.listener(move |app, _, _, _| interrupt_posters(app)))
                    .when_some(list, |d, list| {
                        list.track_input(d.track_scroll(&list.scroll).track_focus(&list.focus))
                    })
                    .children(content),
            )
            .when(docked_lens, |d| {
                d.child(self.lens_body(self.inspector_width(window).into(), false, cx))
            })
            .children(self.context_menu(shown, cx))
            .w(self.inspector_width(window))
            .flex_shrink_0()
            .into_any_element()
    }

    fn description_tab(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let (status, sentence) = review_summary(&active.snapshot);
        let cells = [
            ContextKind::Comments,
            ContextKind::Checks,
            ContextKind::Annotations,
        ]
        .into_iter()
        .filter_map(|kind| {
            let count = self.kind_count(kind)?;
            Some(summary_cell(
                format!("summary-{}", kind.id()),
                kind.label(),
                count,
                skin,
                on,
                cx.listener(move |app, _, window, cx| app.choose_kind(kind, window, cx)),
            ))
        });
        let summary = panel_summary(
            status,
            sentence,
            cells,
            &active.description_list.scroll,
            skin,
            on,
        );
        let (title, revisions) = title_parts(&active.snapshot);
        let mut out = vec![
            active
                .description_list
                .item("review-summary", summary)
                .guarded_by_child()
                .into_any_element(),
            description_title(title, revisions, skin, on)
                .test_support()
                .into_any_element(),
        ];
        let mut sections = false;
        for part in [self.release_timeline(cx), self.commit_list(cx)]
            .into_iter()
            .flatten()
        {
            sections = true;
            out.extend(part);
        }
        let trail = self.trail_intent(cx);
        if let Some(trail) = trail {
            sections = true;
            out.extend(trail);
        }
        if sections {
            out.push(
                section_heading(
                    "description-heading",
                    if active.snapshot.overview.trail.is_some() {
                        "Change description"
                    } else {
                        "Description"
                    },
                    skin,
                )
                .into_any_element(),
            );
        }
        out.push(match &active.snapshot.overview.description {
            Some(description) if description.trim().is_empty() => {
                panel_empty("description-empty", "This review has no description.", skin, on)
                    .into_any_element()
            }
            Some(_) if let Some(d) = &self.media.description => {
                self.description_blocks(d, &active.description_list, window, cx)
            }
            Some(description) => description_text(
                0,
                visible_markdown(description).into(),
                skin,
            )
            .into_any_element(),
            None if active.snapshot.remote.is_some() => panel_empty(
                "description-missing",
                "The saved review did not capture the pull request description; reload it from the provider to bring it in.",
                skin,
                on,
            )
            .into_any_element(),
            None => panel_empty(
                "description-local",
                "Local review; no pull request details.",
                skin,
                on,
            )
            .into_any_element(),
        });
        out.extend(self.reviewers(cx));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{ReviewDecision, Snapshot, review_summary};
    use diffz_adapters::fixtures;
    use diffz_core::patch::parse_patch;

    #[test]
    fn passing_checks_cannot_supply_a_review_decision() {
        let patch = parse_patch(fixtures::patch("F18").unwrap(), Default::default()).unwrap();
        let mut snapshot = Snapshot::new("Sample".into(), patch, None, vec![]);
        fixtures::decorate(&mut snapshot, "F18");
        snapshot
            .overview
            .checks
            .retain(|check| check.conclusion.as_deref() == Some("success"));
        assert_eq!(snapshot.overview.checks.len(), 1);
        assert_eq!(review_summary(&snapshot).0, "Changes requested");
        snapshot.overview.decision = None;
        assert_eq!(review_summary(&snapshot).0, "Local review");
        snapshot.overview.decision = Some(ReviewDecision::Approved);
        assert_eq!(review_summary(&snapshot).0, "Approval recorded");
    }
}
