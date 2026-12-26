//! Pointer menus borrow the tree projection or the exact source selection
//! that was visible at the press. A replacement review cannot inherit a click.
use super::*;
use crate::design::{AnchorSlot, list_row, menu, menu_row};
use diffz_core::file_tree::TreeRow;
use std::sync::Arc;

pub(crate) struct QuickMenu {
    target: Target,
    position: Point<Pixels>,
    opener: FocusHandle,
}

enum Target {
    File {
        rows: Arc<Vec<TreeRow>>,
        index: usize,
        reviewed: bool,
    },
    Source {
        selection: SourceSelection,
        whole_line: bool,
    },
}

#[derive(Clone, Copy)]
enum Action {
    Open,
    Review,
    Run(Command),
}

impl Workbench {
    pub(crate) fn menu_open(&self) -> bool {
        self.context_menu || self.quick_menu.is_some()
    }

    pub(crate) fn can_open_quick_menu(&self) -> bool {
        !self.showing_home
            && self.panel == Panel::None
            && !self.menu_open()
            && self.media.viewer.is_none()
            && self.resizing_panel.is_none()
    }

    pub(crate) fn file_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_open_quick_menu() {
            return;
        }
        let rows = self.tree().rows.clone();
        let Some(id) = rows.get(index).and_then(|row| row.file.as_ref()) else {
            return;
        };
        let reviewed = self
            .active
            .as_ref()
            .is_some_and(|a| a.view.preferences.reviewed(id));
        self.open_quick_menu(
            Target::File {
                rows,
                index,
                reviewed,
            },
            position,
            w,
            cx,
        );
    }

    pub(super) fn source_menu(
        &mut self,
        mut point: SourcePoint,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.displayed_viewport() else {
            return;
        };
        let mut view = view.borrow_mut();
        let inside = view.selection.as_ref().is_some_and(|s| {
            let at = |p: &SourcePoint| (p.line, p.byte_column);
            let (a, b) = (at(&s.start), at(&s.end));
            s.start.side == point.side
                && s.end.side == point.side
                && s.start.file == point.file
                && (a.min(b)..a.max(b)).contains(&at(&point))
        });
        if !inside {
            point.byte_column = 0;
            view.select_source_line(point);
        }
        let Some(selection) = view.selection.clone() else {
            return;
        };
        drop(view);
        self.open_quick_menu(
            Target::Source {
                selection,
                whole_line: !inside,
            },
            position,
            w,
            cx,
        );
    }

    fn open_quick_menu(
        &mut self,
        target: Target,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_marker_hint();
        self.media.suspend_panel();
        let opener = w
            .focused(cx)
            .filter(|_| !self.files_peek.shown())
            .unwrap_or_else(|| self.diff_focus.clone());
        self.quick_menu = Some(QuickMenu {
            target,
            position,
            opener,
        });
        self.context_menu_focus.focus(w, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn dismiss_quick_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.quick_menu.take() {
            menu.opener.focus(w, cx);
            cx.notify();
        }
    }

    pub(super) fn quick_menu_valid(&self) -> bool {
        let Some(menu) = &self.quick_menu else {
            return true;
        };
        if self.showing_home || self.panel != Panel::None || self.media.viewer.is_some() {
            return false;
        }
        match &menu.target {
            Target::File { rows, .. } => Arc::ptr_eq(rows, &self.tree().rows),
            Target::Source { selection, .. } => self.displayed_viewport().is_some_and(|view| {
                let view = view.borrow();
                view.file == selection.start.file
                    && view.snapshot.id == selection.start.snapshot
                    && view
                        .selection
                        .as_ref()
                        .is_some_and(|s| s.start == selection.start && s.end == selection.end)
            }),
        }
    }

    fn choose_quick_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if !self.quick_menu_valid() {
            self.dismiss_quick_menu(w, cx);
            return;
        }
        let Some(menu) = self.quick_menu.take() else {
            return;
        };
        match menu.target {
            Target::File { index, .. } => self.activate_tree(index, w, cx, true),
            Target::Source { .. } => self.diff_focus.focus(w, cx),
        }
        match action {
            Action::Open => (),
            Action::Review => self.toggle_reviewed(cx),
            Action::Run(command) => self.command(command, w, cx),
        }
        cx.notify();
    }

    pub(super) fn quick_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let quick = self.quick_menu.as_ref()?;
        let skin = self.skin();
        let anchor = AnchorSlot::new();
        anchor.report(Bounds::new(quick.position, Size::default()));
        let this = cx.entity().downgrade();
        let mut actions = menu("quick-menu", "Actions", &anchor, skin)
            .focus(&self.context_menu_focus)
            .on_dismiss(move |w, c| {
                let _ = this.update(c, |a, c| a.dismiss_quick_menu(w, c));
            });
        let item = |id, label, action| {
            menu_row(list_row(id, label, skin))
                .on_click(cx.listener(move |a, _, w, c| a.choose_quick_action(action, w, c)))
        };
        match &quick.target {
            Target::File { reviewed, .. } => {
                actions = actions.child(item("quick-open", "Open File", Action::Open));
                if !self.scoped() {
                    actions = actions
                        .child(item(
                            "quick-file-comment",
                            "Comment on File…",
                            Action::Run(Command::CommentFile),
                        ))
                        .child(item(
                            "quick-review",
                            if *reviewed {
                                "Mark Unreviewed"
                            } else {
                                "Mark Reviewed"
                            },
                            Action::Review,
                        ));
                }
            }
            Target::Source { whole_line, .. } => {
                actions = actions.child(item(
                    "quick-copy",
                    if *whole_line {
                        "Copy Line"
                    } else {
                        "Copy Selection"
                    },
                    Action::Run(Command::Copy),
                ));
                if !self.scoped() {
                    actions = actions.child(item(
                        "quick-comment",
                        "Comment…",
                        Action::Run(Command::Comment),
                    ));
                }
            }
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(actions)
                .into_any_element(),
        )
    }
}
