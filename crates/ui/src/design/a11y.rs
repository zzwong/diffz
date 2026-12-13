//! Accessibility pieces the blocks share: a wrapper that marks a control disabled for
//! assistive technology, and the arrow-key walk through a menu's rows.
//! Ported from rex-ox `crates/gui/src/a11y.rs` at 049eea12.
use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

/// GPUI's `Div` builder has no disabled property for accessibility. This keeps the same
/// layout node and handlers and writes the flag when the node is built.
pub struct Control {
    inner: Stateful<Div>,
    enabled: bool,
    hover: Option<Rc<Cell<bool>>>,
}

impl Control {
    pub fn new(inner: Stateful<Div>, enabled: bool) -> Self {
        Self {
            inner,
            enabled,
            hover: None,
        }
    }

    /// A child canvas needs the row's hit test in this paint pass, even when
    /// scrolling moves a different row under a stationary pointer.
    pub(super) fn track_hover(mut self, hover: Rc<Cell<bool>>) -> Self {
        self.hover = Some(hover);
        self
    }

    /// Observe the actual focusable node, not a wrapper around the button.
    pub(super) fn into_enabled(self) -> Stateful<Div> {
        assert!(self.enabled);
        self.inner
    }

    /// Enabled controls use the inner element's accessibility node unchanged.
    pub fn observed(self) -> AnyElement {
        #[cfg(test)]
        if self.enabled {
            return self.inner.test_support().into_any_element();
        }
        self.into_any_element()
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn map(self, map: impl FnOnce(Stateful<Div>) -> Stateful<Div>) -> Self {
        Self {
            inner: map(self.inner),
            ..self
        }
    }
}

impl ParentElement for Control {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

impl Element for Control {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.inner)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(hover) = &self.hover {
            hover.set(prepaint.as_ref().is_some_and(|hit| hit.is_hovered(window)));
        }
        self.inner
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }

    fn a11y_role(&self) -> Option<Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
        if !self.enabled {
            node.set_disabled();
            node.remove_action(accesskit::Action::Click);
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut A11ySubtreeBuilder,
    ) {
        Element::a11y_synthetic_children(&mut self.inner, prepaint, builder);
    }
}

/// Moves focus to the next or previous stop inside `scope`, wrapping at its ends. GPUI
/// walks every tab stop in the window, so stops outside are skipped until focus comes back
/// inside. With no stop inside, `scope` itself takes focus.
pub fn cycle_focus(scope: &FocusHandle, backwards: bool, window: &mut Window, cx: &mut App) {
    let advance = if backwards {
        Window::focus_prev
    } else {
        Window::focus_next
    };
    let mut visited = Vec::new();
    loop {
        advance(window, cx);
        if scope.contains_focused(window, cx) {
            break;
        }
        let focus = window.focused(cx);
        if visited.contains(&focus) {
            scope.focus(window, cx);
            break;
        }
        visited.push(focus);
    }
}
