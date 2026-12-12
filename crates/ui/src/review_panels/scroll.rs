use crate::design::{ROW_HEIGHT_TWO_LINE, SPACE_8, SPACE_12};
use gpui_kit::{prelude::*, *};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Targets = Rc<RefCell<Vec<(FocusHandle, Bounds<Pixels>)>>>;

/// A context list owns its scroll position separately from the persistent header
/// and the other views that use the same panel.
#[derive(Clone)]
pub(crate) struct PanelList {
    pub(super) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    targets: Targets,
}

impl PanelList {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            targets: Default::default(),
        }
    }

    /// Only list content goes away. Close and the selector stay in the header.
    pub(crate) fn return_focus(&self, selector: &FocusHandle, window: &mut Window, cx: &mut App) {
        if self.focus.contains_focused(window, cx) {
            selector.focus(window, cx);
        }
    }

    pub(super) fn begin_frame(&self) {
        self.targets.borrow_mut().clear();
    }

    pub(super) fn scroll_key(&self, key: &str, window: &mut Window, cx: &mut App) -> bool {
        let mut offset = self.scroll.offset();
        let viewport = self.scroll.bounds();
        let page = viewport.size.height * 0.8;
        match key {
            "pagedown" => offset.y -= page,
            "pageup" => offset.y += page,
            "home" => offset.y = px(0.),
            "end" => offset.y = -self.scroll.max_offset().y,
            _ => return false,
        }
        offset.y = offset.y.clamp(-self.scroll.max_offset().y, px(0.));
        // Page through cards, never through their secondary actions. Header
        // focus and lists without page targets (Checks) keep scroll-only keys.
        if self.focus.contains_focused(window, cx) {
            let aim = match key {
                "home" => viewport.top(),
                "end" => viewport.bottom(),
                _ => viewport.center().y,
            } + self.scroll.offset().y
                - offset.y;
            let target = self
                .targets
                .borrow()
                .iter()
                .min_by_key(|(_, b)| (b.center().y - aim).abs())
                .map(|(focus, _)| focus.clone());
            if let Some(target) = target {
                target.focus(window, cx);
            }
        }
        self.scroll.set_offset(offset);
        true
    }

    pub(super) fn item(&self, id: impl Into<ElementId>, control: impl IntoElement) -> PanelItem {
        PanelItem {
            id: id.into(),
            control: Control::Plain(control.into_any_element()),
            scroll: self.scroll.clone(),
            expanded: false,
        }
    }

    pub(super) fn page_item(
        &self,
        id: impl Into<ElementId>,
        build: impl FnOnce(&FocusHandle) -> AnyElement + 'static,
    ) -> PanelItem {
        PanelItem {
            id: id.into(),
            control: Control::Target(self.targets.clone(), Box::new(build)),
            scroll: self.scroll.clone(),
            below: SPACE_12,
        }
    }
}

enum Control {
    Plain(AnyElement),
    Target(Targets, Box<dyn FnOnce(&FocusHandle) -> AnyElement>),
}

#[derive(IntoElement)]
pub(super) struct PanelItem {
    id: ElementId,
    control: Control,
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
            (
                cx.focus_handle(),
                cx.focus_handle(),
                Rc::new(Cell::new(None)),
            )
        });
        let (scope, handle, previous) = state.read(cx);
        let focused = scope.contains_focused(window, cx);
        let previous = previous.clone();
        let (control, target) = match self.control {
            Control::Plain(control) => (control, None),
            Control::Target(targets, build) => (build(handle), Some((targets, handle.clone()))),
        };
        div()
            .child(control)
            .on_children_prepainted(move |bounds, window, _| {
                let control = bounds[0];
                if let Some((targets, handle)) = &target {
                    targets.borrow_mut().push((handle.clone(), control));
                }
                let scroll = &self.scroll;
                let viewport = scroll.bounds();
                // Compare content coordinates: wheel scrolling moves the control
                // and offset together. Reflow above it changes only its position.
                let geometry = focused.then_some((
                    self.expanded,
                    viewport.size,
                    control.size,
                    (control.top() - viewport.top() - scroll.offset().y).round(),
                ));
                if previous.replace(geometry) == geometry
                    || !focused
                    || !window.last_input_was_keyboard()
                {
                    return;
                }
                let below = if self.expanded {
                    ROW_HEIGHT_TWO_LINE + SPACE_8
                } else {
                    SPACE_12
                };
                let top = control.top() - SPACE_12;
                let bottom = (control.bottom() + self.below).min(top + viewport.size.height);
                let mut offset = scroll.offset();
                if top < viewport.top() || bottom - top > viewport.size.height {
                    offset.y += viewport.top() - top;
                } else if bottom > viewport.bottom() {
                    offset.y -= bottom - viewport.bottom();
                } else {
                    return;
                }
                scroll.set_offset(offset);
                window.request_animation_frame();
            })
            .id(self.id)
            .test_support()
            .track_focus(scope)
    }
}
