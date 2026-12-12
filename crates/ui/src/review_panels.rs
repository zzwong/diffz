use crate::{
    app::Workbench,
    commands::Command,
    design::{
        Role, SPACE_2, SPACE_8, SPACE_12, TypeStyle as _, list_row, markdown, menu, menu_row, note,
        panel_empty, panel_header, section_heading, title_selector,
    },
    theme::{Ground, Ink},
};
use diffz_core::review_details::visible_markdown;
use gpui_kit::{prelude::*, *};

mod comments;
mod conversation;
mod description;
mod item;
mod kind;
mod lists;
mod scroll;
mod thread;
mod trail;

pub(crate) use kind::ContextKind;
use kind::{kinds_for, resolve, step};
pub(crate) use lists::CheckGroup;
pub(crate) use scroll::PanelList;

impl Workbench {
    /// The kinds the open review has.
    pub(crate) fn available_kinds(&self) -> &'static [ContextKind] {
        kinds_for(
            self.active
                .as_ref()
                .is_some_and(|a| a.snapshot.overview.sessions.is_some()),
        )
    }

    /// The kind on show: the chosen one, or Description when the review lacks it.
    pub(crate) fn shown_kind(&self) -> ContextKind {
        resolve(self.context_kind, self.available_kinds())
    }

    /// A number the panel already holds for `kind`, without reading anything.
    fn kind_count(&self, kind: ContextKind) -> Option<usize> {
        let active = self.active.as_ref()?;
        let overview = &active.snapshot.overview;
        match kind {
            ContextKind::Description => None,
            ContextKind::Comments => Some(self.comment_total()),
            ContextKind::Checks => Some(overview.checks.len()),
            ContextKind::Annotations => Some(self.annotations.len()),
            ContextKind::Sessions => overview.sessions.as_ref().map(|s| s.rows.len()),
        }
    }

    pub(crate) fn toggle_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_menu {
            self.context_menu = false;
            self.context_selector.focus(window, cx);
        } else {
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
        self.context_kind = kind;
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

    fn context_menu(&self, shown: ContextKind, cx: &mut Context<Self>) -> Option<AnyElement> {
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

    pub(crate) fn inspector(&self, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let shown = self.shown_kind();
        let (content, list) = if let Some(active) = &self.active {
            match shown {
                ContextKind::Description => (
                    self.description_tab(cx),
                    self.media.description.as_ref().map(|d| &d.list),
                ),
                ContextKind::Comments => (self.comments_tab(cx), None),
                ContextKind::Checks => (self.checks_tab(cx), Some(&active.checks_list)),
                ContextKind::Annotations => (self.annotations_tab(cx), None),
                ContextKind::Sessions => (self.sessions_tab(cx), None),
            }
        } else {
            (Vec::new(), None)
        };
        let key_list = list.cloned();
        div()
            .id("review-overview")
            .test_support()
            .track_focus(&self.overview_focus)
            .tab_group()
            .on_hover(cx.listener(|a, hovered: &bool, _, _| a.overview_hovered = *hovered))
            .on_key_down(cx.listener(move |a, e: &KeyDownEvent, w, c| {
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
                        a.context_kind = step(shown, a.available_kinds(), key == "right");
                    }
                    // An unlinked list may have no tab stops below the header.
                    key => {
                        let Some(list) = &key_list else { return };
                        if a.context_menu
                            || e.keystroke.modifiers.modified()
                            || !list.scroll_key(key)
                        {
                            return;
                        }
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
                    .gap(SPACE_8)
                    .p(SPACE_12)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .test_support()
                    .when_some(list, |d, list| {
                        d.track_scroll(&list.scroll).track_focus(&list.focus)
                    })
                    .children(content),
            )
            .children(self.context_menu(shown, cx))
            .w(px(self.overview_width))
            .flex_shrink_0()
            .into_any_element()
    }

    fn description_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let mut out: Vec<AnyElement> = Vec::new();
        let mut head = div().flex().flex_col().gap(SPACE_2).child(
            div()
                .ty(Role::Title)
                .text_color(skin.ink(Ink::Text, skin.ground(on)))
                .whitespace_normal()
                .child(active.snapshot.title.clone()),
        );
        if let Some(remote) = &active.snapshot.remote {
            head = head.child(note(
                "review-state",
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
                skin,
                on,
            ));
        }
        out.push(head.into_any_element());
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
            Some(_) if let Some(d) = &self.media.description => self.description_blocks(d,cx),
            Some(description) => markdown(
                "pr-description",
                visible_markdown(description),
                skin,
                on,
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
