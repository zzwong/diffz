//! Both input paths resolve the moving endpoint, never the start of a range.
use super::*;
#[cfg(test)]
mod tests;
use crate::{
    commands::Command,
    design::{Modal, NoticeTone, key_hints, list_row, modal, notice, severity_label},
    theme::Ground,
    viewport::Target,
};
use diffz_core::annotation::{Anchor, Annotation, Severity};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) struct MarkerPanel {
    id: usize,
    choices: Vec<Target>,
    labels: Vec<Option<(String, String)>>,
    cursor: usize,
    scroll: ScrollHandle,
    size: std::cell::Cell<Size<Pixels>>,
    report: Option<usize>,
}

#[cfg(test)]
impl MarkerPanel {
    fn visible(&self, index: usize) -> bool {
        let Some(mut bounds) = self.scroll.bounds_for_item(index) else {
            return false;
        };
        bounds.origin += self.scroll.offset();
        bounds.intersect(&self.scroll.bounds()) == bounds
    }
}

fn report_detail(n: &Annotation) -> String {
    let Anchor::Lines {
        side, start, end, ..
    } = n.anchor
    else {
        return n.source.clone();
    };
    let kind = if n.source == diffz_core::discussion::SOURCE {
        "Finding"
    } else {
        "Annotation"
    };
    format!(
        "{kind} · {} · {} · {}",
        severity_label(n.severity),
        n.source,
        side.span(start, end)
    )
}

impl Workbench {
    pub(crate) fn clear_marker_hint(&mut self) {
        if let Some((hint, _)) = self.marker_hint.take()
            && self.status == hint
        {
            self.status.clear();
        }
    }

    pub(crate) fn check_marker_hint(&mut self, window: &Window) {
        let Some((_, end)) = &self.marker_hint else {
            return;
        };
        if !self.diff_focus.is_focused(window)
            || self.panel != Panel::None
            || self.showing_home
            || self.context_menu
            || self.files_peek.shown()
            || self.rich_active()
            || self
                .viewport
                .as_ref()
                .is_none_or(|v| !v.borrow().marker_hint_current(end.as_ref()))
        {
            self.clear_marker_hint();
        }
    }

    pub(crate) fn step_marker(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scoped() || self.panel != Panel::None || self.context_menu {
            return;
        }
        let Some(v) = &self.viewport else { return };
        let mut v = v.borrow_mut();
        self.status = v
            .step_marker(forward)
            .unwrap_or_else(|| "No marked lines in this file.".into());
        self.marker_hint = Some((
            self.status.clone(),
            v.selection.as_ref().map(|s| s.end.clone()),
        ));
        self.diff_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn keep_marker_selection(&self, view: &Viewport, point: &SourcePoint) -> bool {
        // A blocked click during discard still selects the clicked line, so C
        // cannot silently open a different range under that marker.
        view.selects_marker(point)
            && !self.pending_discard.as_ref().is_some_and(|(snapshot, id)| {
                snapshot == &point.snapshot
                    && view.marker_targets().contains(&Target::Draft(id.clone()))
            })
    }

    pub(crate) fn open_marker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.scoped()
            || self.panel != Panel::None
            || self.context_menu
            || self.media.viewer.is_some()
        {
            return true;
        }
        self.clear_marker_hint();
        let (Some(view), Some(active)) = (&self.viewport, &self.active) else {
            return false;
        };
        let mut v = view.borrow_mut();
        let Some(point) = v.selection.as_ref().map(|s| s.end.clone()) else {
            return false;
        };
        let mut choices = v.marker_targets();
        if choices.is_empty() {
            return false;
        }
        if v.reveal_marker_opener() {
            cx.notify();
        }
        let direct = matches!(choices.as_slice(), [Target::Draft(_) | Target::Thread(_)]);
        if !direct {
            choices.extend(v.comment_choices());
        }
        drop(v);
        // A disappearing draft cannot turn the same press into a new draft
        // or open a different conversation at this location.
        if active
            .drafts
            .iter()
            .any(|d| self.discarding(d) && choices.contains(&Target::Draft(d.id.clone())))
        {
            return true;
        }
        // The draft panel records its opener before dismissing a floating Files tree.
        if direct {
            self.open_draft_panel(
                SourceSelection {
                    start: point.clone(),
                    end: point,
                },
                choices.pop(),
                window,
                cx,
            );
            return true;
        }
        if self.files_peek.shown() {
            self.reset_files_peek();
        }
        let roots: Vec<_> = choices
            .iter()
            .filter_map(|t| match t {
                Target::Thread(root) => Some(*root),
                _ => None,
            })
            .collect();
        if roots.len() > 1 {
            choices.push(Target::Together(roots));
        }
        self.return_focus = Some(self.diff_focus.clone());
        let report = match choices.as_slice() {
            [Target::Report(i)] => Some(*i),
            _ => None,
        };
        // A new list can reuse the same row indices while a mouse button is down.
        static NEXT_PANEL: AtomicUsize = AtomicUsize::new(0);
        self.marker_panel = Some(MarkerPanel {
            id: NEXT_PANEL.fetch_add(1, Ordering::Relaxed),
            // Parse Markdown once per picker, not on every cursor move.
            labels: choices
                .iter()
                .map(|target| self.marker_name(target))
                .collect(),
            choices,
            cursor: 0,
            scroll: ScrollHandle::new(),
            size: Default::default(),
            report,
        });
        self.set_panel(Panel::Markers);
        self.panel_focus.focus(window, cx);
        // Mouse-down also gives the source focus after its listener returns.
        cx.defer_in(window, |a, w, c| {
            if a.panel == Panel::Markers {
                a.panel_focus.focus(w, c);
            }
        });
        cx.notify();
        true
    }

    fn choose_marker(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.marker_panel else {
            return;
        };
        if self.panel != Panel::Markers || menu.report.is_some() {
            return;
        }
        let Some(choice) = menu.choices.get(index).cloned() else {
            return;
        };
        if let Target::Report(i) = choice {
            menu.report = Some(i);
            menu.scroll = ScrollHandle::new();
            self.panel_focus.focus(window, cx);
        } else {
            let Some(view) = &self.viewport else { return };
            let Some(point) = view.borrow().selection.as_ref().map(|s| s.end.clone()) else {
                return;
            };
            let mut selection = SourceSelection {
                start: point.clone(),
                end: point,
            };
            // A unified row may have split since the choice was offered.
            // Use the named coordinate, not the side under the cursor now.
            if let Target::NewComment(side, line) = choice {
                selection.end.side = side;
                selection.end.line = line;
                selection.end.byte_column = 0;
                selection.start = selection.end.clone();
                let mut v = view.borrow_mut();
                v.selection = Some(selection.clone());
                v.reveal_marker_opener();
            }
            self.marker_panel = None;
            self.diff_focus.focus(window, cx);
            self.open_draft_panel(selection, Some(choice), window, cx);
        }
        cx.notify();
    }

    pub(crate) fn marker_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = &mut self.marker_panel else {
            return false;
        };
        if menu.report.is_some() {
            let page = menu.scroll.bounds().size.height * 0.8;
            let mut offset = menu.scroll.offset();
            offset.y = match key {
                "down" | "pagedown" => offset.y - page,
                "up" | "pageup" => offset.y + page,
                "home" => px(0.),
                "end" => -menu.scroll.max_offset().y,
                _ => return false,
            };
            menu.scroll.set_offset(offset);
        } else {
            let len = menu.choices.len();
            menu.cursor = match key {
                "up" => (menu.cursor + len - 1) % len,
                "down" => (menu.cursor + 1) % len,
                "home" => 0,
                "end" => len - 1,
                "enter" | "space" => {
                    let index = menu.cursor;
                    self.choose_marker(index, window, cx);
                    return true;
                }
                _ => return false,
            };
            self.panel_focus.focus(window, cx);
            menu.scroll.scroll_to_item(menu.cursor);
        }
        cx.notify();
        true
    }

    fn marker_name(&self, choice: &Target) -> Option<(String, String)> {
        let a = self.active.as_ref()?;
        let preview =
            |label: String, body: &str| match diffz_core::review_details::review_summary(body, 100)
            {
                Some(text) => format!("{label} · {text}"),
                None => label,
            };
        Some(match choice {
            Target::Draft(id) => {
                let d = a.drafts.iter().find(|d| &d.id == id)?;
                (
                    preview("Resume Draft".into(), &d.body),
                    d.side.span(d.start_line, d.line),
                )
            }
            Target::Thread(root) => {
                let c = &a.snapshot.comments[a.threads.group(*root)?.root];
                (
                    preview(format!("Conversation · {}", c.author), &c.body),
                    c.side?.span(c.start_line.unwrap_or(c.line?), c.line?),
                )
            }
            Target::NewComment(side, line) => ("New Comment…".into(), side.span(*line, *line)),
            Target::Together(_) => (
                "Read Conversations Together".into(),
                "All threads on this line".into(),
            ),
            Target::Report(i) => {
                let n = self.annotations.get(*i)?;
                (n.title.clone(), report_detail(n))
            }
        })
    }

    pub(crate) fn marker_panel_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(menu) = &self.marker_panel else {
            return div().into_any_element();
        };
        let skin = self.skin();
        let owner = cx.entity().downgrade();
        let title = if menu.report.is_some() {
            "Line report"
        } else {
            "On this line"
        };
        let id = menu.id;
        let mut frame = modal(("marker-panel", id), title, Modal::Picker, skin)
            .focus(&self.panel_focus)
            .track_scroll(&menu.scroll)
            .esc_handled_elsewhere()
            .on_dismiss(move |w, c| {
                let _ = owner.update(c, |a, c| a.command(Command::Cancel, w, c));
            });
        if let Some(i) = menu.report {
            let n = &self.annotations[i];
            let tone = match n.severity {
                Severity::Warning => NoticeTone::Warning,
                Severity::Error => NoticeTone::Danger,
                _ => NoticeTone::Neutral,
            };
            let mut text = report_detail(n);
            if let Some(body) = &n.body {
                text.push_str("\n\n");
                text.push_str(body);
            }
            return frame
                .child(
                    notice("marker-report", tone, text, skin)
                        .title(n.title.clone())
                        .on(Ground::Raised),
                )
                .into_any_element();
        }
        if menu.size.replace(window.viewport_size()) != window.viewport_size() {
            menu.scroll.scroll_to_item(menu.cursor);
        }
        for (i, label) in menu.labels.iter().enumerate() {
            let Some((title, detail)) = label.clone() else {
                continue;
            };
            frame = frame.child(
                list_row(("marker-choice", i), title, skin)
                    .on(Ground::Raised)
                    .pickable()
                    .detail(detail)
                    .arrow_driven()
                    .cursor(i == menu.cursor && self.panel_focus.is_focused(window))
                    .on_click(cx.listener(move |a, _, w, c| {
                        // Before repaint the release still reaches the old listener.
                        if a.marker_panel.as_ref().is_some_and(|menu| menu.id == id) {
                            a.choose_marker(i, w, c);
                        }
                    })),
            );
        }
        frame
            .footer(key_hints(
                "marker-keys",
                &[("↑ ↓", "Move"), ("Esc", "Close")],
                "Open",
                skin,
                Ground::Raised,
            ))
            .into_any_element()
    }
}
