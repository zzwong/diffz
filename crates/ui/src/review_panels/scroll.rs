use crate::design::{ROW_HEIGHT_TWO_LINE, SPACE_8, SPACE_12};
use gpui_kit::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

/// A context list owns its scroll position separately from the persistent header
/// and the other views that use the same panel.
#[derive(Clone)]
pub(crate) struct PanelList {
    pub(super) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
}

impl PanelList {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Only list content goes away. Close and the selector stay in the header.
    pub(crate) fn return_focus(&self, selector: &FocusHandle, window: &mut Window, cx: &mut App) {
        if self.focus.contains_focused(window, cx) {
            selector.focus(window, cx);
        }
    }

    pub(super) fn scroll_key(&self, key: &str) -> bool {
        let mut offset = self.scroll.offset();
        let page = self.scroll.bounds().size.height * 0.8;
        match key {
            "pagedown" => offset.y -= page,
            "pageup" => offset.y += page,
            "home" => offset.y = px(0.),
            "end" => offset.y = -self.scroll.max_offset().y,
            _ => return false,
        }
        self.scroll.set_offset(offset);
        true
    }

    pub(super) fn item(&self, id: impl Into<ElementId>, control: impl IntoElement) -> PanelItem {
        PanelItem {
            id: id.into(),
            control: control.into_any_element(),
            scroll: self.scroll.clone(),
            below: SPACE_12,
        }
    }
}

#[derive(IntoElement)]
pub(super) struct PanelItem {
    id: ElementId,
    control: AnyElement,
    scroll: ScrollHandle,
    below: Pixels,
}

impl PanelItem {
    pub(super) fn expanded(self, expanded: bool) -> Self {
        if expanded {
            self.reveal_below(ROW_HEIGHT_TWO_LINE + SPACE_8)
        } else {
            self
        }
    }

    pub(super) fn reveal_below(mut self, space: Pixels) -> Self {
        self.below = space;
        self
    }
}

impl RenderOnce for PanelItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // One row can contain several tab stops. Track the actual descendant
        // so moving between them reveals the row but scrolling alone never does.
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| {
            (cx.focus_handle(), Rc::new(Cell::new(None)))
        });
        let (scope, previous) = state.read(cx);
        let mut item = div().child(self.control);
        if let Some(focus) = window
            .focused(cx)
            .filter(|focus| scope.contains(focus, window))
        {
            let focus = focus.downgrade();
            let previous = previous.clone();
            let keyboard = window.last_input_was_keyboard();
            item = item.on_children_prepainted(move |bounds, window, _| {
                let scroll = &self.scroll;
                let viewport = scroll.bounds();
                let control = bounds[0];
                // Compare content coordinates: a resize or reflow can move
                // focus out of view, but a deliberate scroll must stay put.
                let layout = Some((
                    viewport,
                    control.origin.y - window.pixel_snap_point(window.element_offset()).y,
                    control.size,
                    self.below,
                    focus.clone(),
                ));
                let last = previous.replace(layout.clone());
                // Dragging a window edge changes input modality without
                // changing the focused control.
                let resized = last.as_ref().is_some_and(|(old, ..)| *old != viewport);
                if last == layout || !(keyboard || resized) {
                    return;
                }
                // The focused control takes priority over its preview in a short viewport.
                let top = control.top() - SPACE_12;
                let bottom = (control.bottom() + self.below).min(top + viewport.size.height);
                let mut offset = scroll.offset();
                if top < viewport.top() {
                    offset.y += viewport.top() - top;
                } else if bottom > viewport.bottom() {
                    offset.y -= bottom - viewport.bottom();
                } else {
                    return;
                }
                scroll.set_offset(offset);
                window.request_animation_frame();
            });
        } else {
            previous.set(None);
        }
        item.id(self.id).test_support().track_focus(scope)
    }
}
