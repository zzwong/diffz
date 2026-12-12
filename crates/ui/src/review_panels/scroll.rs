use crate::design::{ROW_HEIGHT_TWO_LINE, SPACE_8, SPACE_12};
use gpui_kit::{prelude::*, *};
use std::cell::Cell;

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
            expanded: false,
            layout_revision: 0,
        }
    }
}

#[derive(IntoElement)]
pub(super) struct PanelItem {
    id: ElementId,
    control: AnyElement,
    scroll: ScrollHandle,
    expanded: bool,
    layout_revision: usize,
}

impl PanelItem {
    /// Loading content can move the focused item without changing its handle.
    pub(super) fn layout_revision(mut self, revision: usize) -> Self {
        self.layout_revision = revision;
        self
    }

    pub(super) fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }
}

impl RenderOnce for PanelItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The scope observes the control's own tab stop. A wheel scroll or a
        // redraw with the same focused control must not pull the list back.
        let state = window.use_keyed_state(self.id.clone(), cx, |_, cx| {
            (cx.focus_handle(), Cell::new(None))
        });
        let (scope, previous) = state.read(cx);
        let focused = scope
            .contains_focused(window, cx)
            .then_some((self.expanded, self.layout_revision));
        let changed = previous.replace(focused) != focused;
        let mut item = div().child(self.control);
        if changed && focused.is_some() && window.last_input_was_keyboard() {
            item = item.on_children_prepainted(move |bounds, window, _| {
                let scroll = &self.scroll;
                let viewport = scroll.bounds();
                let control = bounds[0];
                // Keep the ring clear of both edges and show the first child
                // when a disclosure opens at the bottom of the viewport.
                let below = if self.expanded {
                    ROW_HEIGHT_TWO_LINE + SPACE_8
                } else {
                    SPACE_12
                };
                let top = control.top() - SPACE_12;
                let bottom = control.bottom() + below;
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
        }
        item.id(self.id).test_support().track_focus(scope)
    }
}
