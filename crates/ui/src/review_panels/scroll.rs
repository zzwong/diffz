use crate::design::{
    Button, ClickHandler, PanelPress, ROW_HEIGHT_TWO_LINE, SPACE_4, SPACE_8, SPACE_12,
};
use gpui_kit::IntoElement;
use gpui_kit::{prelude::*, *};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Targets = Rc<RefCell<Vec<(FocusHandle, Bounds<Pixels>)>>>;
type RevealRequest = (WeakFocusHandle, u64);

/// A context list owns its scroll position separately from the persistent header
/// and the other views that use the same panel.
#[derive(Clone)]
pub(crate) struct PanelList {
    pub(super) focus: FocusHandle,
    pub(crate) scroll: ScrollHandle,
    targets: Option<Targets>,
    page_changed: Rc<Cell<bool>>,
    pub(super) reveal: Rc<Cell<Option<RevealRequest>>>,
    keyboard: Rc<RefCell<Option<WeakFocusHandle>>>,
    scroll_override: Rc<Cell<bool>>,
}

impl PanelList {
    pub(crate) fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            targets: None,
            page_changed: Default::default(),
            reveal: Default::default(),
            keyboard: Default::default(),
            scroll_override: Default::default(),
        }
    }

    pub(crate) fn comments(cx: &App) -> Self {
        Self {
            targets: Some(Targets::default()),
            ..Self::new(cx)
        }
    }

    /// Only list content goes away. Close and the selector stay in the header.
    pub(crate) fn return_focus(&self, selector: &FocusHandle, window: &mut Window, cx: &mut App) {
        if self.focus.contains_focused(window, cx) {
            selector.focus(window, cx);
        }
    }

    pub(super) fn track_input<E: InteractiveElement>(&self, pane: E) -> E {
        let wheel = self.clone();
        let pointer = self.clone();
        let keys = self.clone();
        pane.on_scroll(move |_, _, _| wheel.manual_scroll())
            .capture_any_mouse_down(move |_, _, _| {
                pointer.reveal.take();
                pointer.keyboard.take();
            })
            .capture_key_down(move |event, window, cx| {
                // Expanding a disclosure with the keyboard can leave focus on
                // the same stop that previously received a pointer press.
                if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    keys.scroll_override.set(false);
                    keys.keyboard
                        .replace(window.focused(cx).map(|f| f.downgrade()));
                }
            })
    }

    fn manual_scroll(&self) {
        self.reveal.take();
        self.scroll_override.set(true);
    }

    pub(super) fn keyboard_focus(&self, focus: &FocusHandle, window: &Window) -> bool {
        focus.is_focused(window) && self.keyboard.borrow().as_ref().is_some_and(|f| f == focus)
    }

    pub(super) fn begin_frame(&self) {
        if let Some(targets) = &self.targets {
            targets.borrow_mut().clear();
        }
    }

    pub(super) fn reset_page(&self, window: &mut Window, cx: &mut App) {
        self.scroll.set_offset(Default::default());
        self.focus.focus(window, cx);
        self.page_changed.set(true);
    }

    fn restore_page_focus(&self, window: &mut Window) {
        if !self.page_changed.replace(false) {
            return;
        }
        // Native frame callbacks scheduled from the pager click run *before*
        // layout. Schedule from the replacement list, once its targets exist.
        let list = self.clone();
        window.on_next_frame(move |window, cx| {
            if list.focus.is_focused(window) {
                list.focus_visible("home", px(0.), window, cx);
            }
        });
        window.request_animation_frame();
    }

    fn focus_visible(&self, key: &str, shift: Pixels, window: &mut Window, cx: &mut App) {
        let Some(targets) = &self.targets else { return };
        let viewport = self.scroll.bounds();
        let aim = match key {
            "home" => viewport.top(),
            "end" => viewport.bottom(),
            _ => viewport.center().y,
        };
        // Two tall cards can straddle a page. Only reveal a new opener at
        // the advancing edge: refocusing won't reveal the old one, and
        // scrolling back to it would stall repeated page keys.
        let entering = match key {
            "pagedown" => aim..viewport.bottom(),
            "pageup" => viewport.top()..aim,
            _ => aim..aim,
        };
        let target = targets
            .borrow()
            .iter()
            .filter(|(_, b)| b.size.height <= viewport.size.height - SPACE_12 * 2.)
            .filter(|(focus, b)| {
                fits(*b, viewport, shift)
                    || (!focus.is_focused(window) && entering.contains(&(b.center().y + shift)))
            })
            .min_by_key(|(_, b)| {
                (
                    !fits(*b, viewport, shift),
                    (b.center().y + shift - aim).abs(),
                )
            })
            .map(|(focus, _)| focus.clone());
        // Long messages and passive comments can fill a whole page. The
        // scroll region can receive the next key without opening anything.
        target.as_ref().unwrap_or(&self.focus).focus(window, cx);
    }

    pub(crate) fn scroll_key(&self, key: &str, window: &mut Window, cx: &mut App) -> bool {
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
        self.manual_scroll();
        offset.y = offset.y.clamp(-self.scroll.max_offset().y, px(0.));
        // Page through cards, never through their secondary actions. Header
        // focus and lists without page targets (Checks) keep scroll-only keys.
        if self.focus.contains_focused(window, cx) {
            self.focus_visible(key, offset.y - self.scroll.offset().y, window, cx);
        }
        self.scroll.set_offset(offset);
        true
    }

    pub(crate) fn item(&self, id: impl Into<ElementId>, control: impl IntoElement) -> PanelItem {
        PanelItem {
            id: id.into(),
            destination: None,
            control: Control::Plain(control.into_any_element()),
            activation: if self.targets.is_some() {
                Activation::Navigate
            } else {
                Activation::Reveal
            },
            list: self.clone(),
            below: SPACE_12,
        }
    }

    pub(super) fn action(&self, id: ElementId, button: Button, press: ClickHandler) -> PanelItem {
        PanelItem {
            id,
            destination: None,
            control: Control::Action(Box::new(button), press),
            activation: Activation::Navigate,
            list: self.clone(),
            below: SPACE_12,
        }
    }

    pub(super) fn page_item(
        &self,
        id: impl Into<ElementId>,
        focus_key: Option<ElementId>,
        build: impl FnOnce(&FocusHandle) -> AnyElement + 'static,
    ) -> PanelItem {
        PanelItem {
            id: id.into(),
            control: Control::Target(focus_key, Box::new(build)),
            activation: Activation::FocusList,
            list: self.clone(),
            below: SPACE_12,
            destination: None,
        }
    }
}

fn fits(control: Bounds<Pixels>, viewport: Bounds<Pixels>, shift: Pixels) -> bool {
    let top = control.top() + shift;
    let height = control
        .size
        .height
        .min(viewport.size.height - SPACE_12 * 2.);
    top >= viewport.top() + SPACE_4 && top + height <= viewport.bottom() - SPACE_4
}

enum Control {
    Plain(AnyElement),
    Action(Box<Button>, ClickHandler),
    Target(
        Option<ElementId>,
        Box<dyn FnOnce(&FocusHandle) -> AnyElement>,
    ),
}

#[derive(PartialEq)]
enum Activation {
    Navigate,
    Reveal,
    FocusList,
    GuardedByChild,
}

#[derive(IntoElement)]
pub(crate) struct PanelItem {
    id: ElementId,
    control: Control,
    list: PanelList,
    below: Pixels,
    destination: Option<(FocusHandle, bool)>,
    activation: Activation,
}

impl PanelItem {
    pub(crate) fn navigation(mut self) -> Self {
        self.activation = Activation::Navigate;
        self
    }

    pub(super) fn focus_list_when_hidden(mut self) -> Self {
        self.activation = Activation::FocusList;
        self
    }

    /// Summary shortcuts and media prompts measure their own action, not
    /// the surrounding text or the entire picture.
    pub(crate) fn guarded_by_child(mut self) -> Self {
        self.activation = Activation::GuardedByChild;
        self
    }

    /// A source link can focus its destination before the panel has mounted,
    /// when the previous frame's focus tree cannot yet identify the row.
    pub(super) fn destination(mut self, focus: &FocusHandle, reveal: bool) -> Self {
        self.destination = Some((focus.clone(), reveal));
        self
    }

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
        let key = match &self.control {
            Control::Target(Some(key), _) => key,
            _ => &self.id,
        };
        let state = window.use_keyed_state(key.clone(), cx, |_, cx| {
            (
                cx.focus_handle(),
                cx.focus_handle(),
                Rc::new(Cell::new(None)),
            )
        });
        let (scope, handle, previous) = state.read(cx);
        let scope = scope.clone();
        let destination = self.destination.filter(|(f, _)| f.is_focused(window));
        let requested = destination.as_ref().is_some_and(|(_, reveal)| *reveal);
        // The summary and pager each have several stops inside one row.
        let focused = window
            .focused(cx)
            .filter(|focus| destination.is_some() || scope.contains(focus, window));
        // A release's primary row filters locally. Its accessory buttons
        // can start a remote read or open a browser and keep the full guard.
        let activation = if self.activation == Activation::Navigate
            && matches!(self.control, Control::Target(..))
            && focused.as_ref().is_some_and(|f| f != handle)
        {
            Activation::Reveal
        } else {
            self.activation
        };
        let previous = previous.clone();
        let (control, target) = match self.control {
            Control::Plain(control) => (control, None),
            Control::Action(button, press) => {
                let opener = handle.clone();
                let button = button.focus_handle(handle).on_click(move |event, w, cx| {
                    opener.focus(w, cx);
                    press(event, w, cx);
                });
                (button.into_any_element(), None)
            }
            Control::Target(_, build) => (
                build(handle),
                self.list
                    .targets
                    .clone()
                    .map(|targets| (targets, handle.clone())),
            ),
        };
        let mut wrapper = div().child(control);
        let shown = Rc::new(Cell::new(false));
        // Keep the press only for the focused stop. Sibling buttons can share
        // the same row, but a key released elsewhere must not arm a later visit.
        let press = focused
            .as_ref()
            .filter(|_| activation == Activation::Reveal)
            .map(|focus| window.use_keyed_state(focus, cx, |_, _| PanelPress::default()));
        let focused = focused.map(|focus| focus.downgrade());
        if let Some(press) = &press {
            wrapper = PanelPress::guard(wrapper, &self.list.scroll, press);
        } else if activation == Activation::FocusList {
            // Leave wheel reading alone, including its Tab position. Guard
            // both ends of a keyboard press in case the list moved between them.
            let guard = |shown: Rc<Cell<bool>>| {
                let list = self.list.focus.clone();
                move |key: &str, window: &mut Window, cx: &mut App| {
                    if !shown.get() && matches!(key, "enter" | "space") {
                        list.focus(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }
            };
            let down = guard(shown.clone());
            let up = guard(shown.clone());
            wrapper = wrapper
                .capture_key_down(move |e, w, c| down(&e.keystroke.key, w, c))
                .capture_key_up(move |e, w, c| up(&e.keystroke.key, w, c));
        }
        let navigation = (activation == Activation::Navigate)
            .then(|| (self.list.scroll.clone(), self.list.page_changed.clone()));
        wrapper
            .on_children_prepainted(move |bounds, window, cx| {
                let control = bounds[0];
                if let Some(press) = &press {
                    PanelPress::observe(press, control, &self.list.scroll, window, cx);
                }
                if let Some((targets, handle)) = &target {
                    targets.borrow_mut().push((handle.clone(), control));
                }
                self.list.restore_page_focus(window);
                let scroll = &self.list.scroll;
                let viewport = scroll.bounds();
                shown.set(fits(control, viewport, px(0.)));
                let Some(focus) = &focused else {
                    previous.set(None);
                    return;
                };
                // Content coordinates stay fixed during a wheel scroll. Reflow
                // above a focused row changes its position even without a key.
                let geometry = (
                    viewport,
                    control.top() - window.pixel_snap_point(window.element_offset()).y,
                    control.size,
                    self.below,
                );
                let last = previous.replace(Some((focus.clone(), geometry, shown.get())));
                let paged = self.list.targets.is_some();
                let resized = last
                    .as_ref()
                    .is_some_and(|(_, (old, ..), _)| *old != viewport);
                // Scrolling pauses keyboard following without changing how the
                // stop gained focus. Once resize reveals it, later pictures can
                // still grow above it, even if the pointer has moved.
                let new_focus = last.as_ref().is_none_or(|(old, ..)| old != focus);
                if new_focus || (resized && !paged) {
                    self.list.scroll_override.set(false);
                }
                if new_focus {
                    self.list
                        .keyboard
                        .replace(window.last_input_was_keyboard().then(|| focus.clone()));
                }
                // A resize alone must not undo wheel scrolling through a page.
                let unchanged = last.is_some_and(|(old, bounds, visible)| {
                    old == *focus && (bounds == geometry || (!visible && (paged || !resized)))
                });
                let keyboard = !self.list.scroll_override.get()
                    && self.list.keyboard.borrow().as_ref() == Some(focus);
                if unchanged || !(requested || paged || keyboard || resized) {
                    return;
                }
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
                // A second image may finish before the reveal paints. Record
                // where this scroll puts the row, not where it started.
                let visible = fits(control, viewport, offset.y - scroll.offset().y);
                previous.set(Some((focus.clone(), geometry, visible)));
                scroll.set_offset(offset);
                window.request_animation_frame();
            })
            .id(self.id)
            .when_some(navigation, |row, (scroll, changed)| {
                let row = crate::design::navigation_row(row, &scroll, move || !changed.get());
                crate::design::match_navigation_key(row, window, cx)
            })
            .test_support()
            .track_focus(&scope)
    }
}
