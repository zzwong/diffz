//! The tooltip: a small card on the raised ground with the overlay frame's border and shadow,
//! Caption text and, after a " · ", the key or hint in the muted ink. A full label wraps instead.
//!
//! GPUI places a tooltip at the pointer and flips it to the pointer's other side at a window
//! edge, so on a bar of neighbouring buttons it lands on the next button. A tooltip for a
//! control therefore moves itself to sit under the control, or above it at the bottom of the
//! window. A tooltip for a row of a list stays beside the pointer, which clears the cursor and
//! costs the row no element to measure it.
use super::glyphs::{with_arrows, wrapping_arrows};
use super::tokens::{Role as Ty, *};
use super::type_style::TypeStyle;
use crate::theme::{Ground, Ink, Skin};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::ElementExt;
use gpui_kit::{Role, prelude::*, *};
use std::{cell::Cell, rc::Rc};

/// The card's height: one Caption line, the vertical padding and the border.
pub const TIP_HEIGHT: Pixels = px(26.);
/// The space between a control and its tooltip.
const TIP_GAP: Pixels = SPACE_4;
/// The space between a tooltip and the window's edge, and between a tooltip and the pointer
/// of a region, where it clears the cursor.
const TIP_EDGE: Pixels = SPACE_4;
const TIP_POINTER_GAP: Pixels = SPACE_12;

/// How far the tooltip card moves, vertically, from where GPUI puts it: at the pointer, or
/// above the pointer when that would run past the bottom of the window.
pub(super) fn tooltip_shift(
    trigger: Option<Bounds<Pixels>>,
    pointer: Point<Pixels>,
    window_height: Pixels,
) -> Pixels {
    let flipped = pointer.y + px(1.) + TIP_HEIGHT > window_height
        && pointer.y - TIP_HEIGHT - px(1.) >= px(0.);
    let placed = if flipped {
        pointer.y - TIP_HEIGHT - px(1.)
    } else {
        pointer.y + px(1.)
    };
    let wanted = match trigger {
        None if flipped => pointer.y - TIP_POINTER_GAP - TIP_HEIGHT,
        None => pointer.y + TIP_POINTER_GAP,
        Some(trigger) => {
            let below = trigger.bottom() + TIP_GAP;
            if below + TIP_HEIGHT + TIP_EDGE <= window_height {
                below
            } else {
                (trigger.top() - TIP_GAP - TIP_HEIGHT).max(px(0.))
            }
        }
    };
    wanted - placed
}

/// The words of a tooltip and what follows the last " · ": the shortcut or the hint.
fn split_hint(text: &str) -> (&str, Option<&str>) {
    match text.rsplit_once(" · ") {
        Some((words, hint)) => (words, Some(hint)),
        None => (text, None),
    }
}

fn tooltip_frame(id: impl Into<ElementId>, skin: Skin) -> Stateful<Div> {
    let fill = skin.ground(Ground::Raised);
    div()
        .id(id)
        .role(Role::Tooltip)
        .px(SPACE_8)
        .bg(fill)
        .border_1()
        .border_color(skin.border)
        .rounded(RADIUS_LG)
        .shadow(floating_card_shadow())
        .ty(Ty::Caption)
        .text_color(skin.ink(Ink::Text, fill))
}

/// A name can contain the hint separator or have no word breaks at all.
pub(super) fn label_tooltip_card(
    id: impl Into<ElementId>,
    text: &SharedString,
    skin: Skin,
) -> Stateful<Div> {
    let ink = skin.ink(Ink::Text, skin.ground(Ground::Raised));
    tooltip_frame(id, skin)
        .max_w(ANCHORED_MAX_WIDTH)
        .py(SPACE_4)
        .whitespace_normal()
        .child(wrapping_arrows(text, ink).test_text(text.clone()))
}

/// The tooltip card, as the gallery draws it and as a trigger shows it.
pub fn tooltip_card(id: impl Into<ElementId>, text: &str, skin: Skin) -> Stateful<Div> {
    let fill = skin.ground(Ground::Raised);
    let text_ink = skin.ink(Ink::Text, fill);
    let muted = skin.ink(Ink::Muted, fill);
    let (words, hint) = split_hint(text);
    tooltip_frame(id, skin)
        .debug_selector(|| format!("tooltip-{words}"))
        .flex()
        .items_center()
        .gap(SPACE_8)
        .h(TIP_HEIGHT)
        .whitespace_nowrap()
        .child(with_arrows(words, text_ink))
        .when_some(hint, |d, hint| {
            d.child(div().text_color(muted).child(hint.to_owned()))
        })
}

// GPUI prepaints the tooltip after the content, outside its scroll clip.
// A disclosure watches the actual card rectangle, not the last hover event.
pub(crate) type TipBounds = Cell<Option<Bounds<Pixels>>>;

#[derive(Default)]
struct TipObservers(std::collections::HashMap<WindowId, std::rc::Weak<TipBounds>>);
impl Global for TipObservers {}

pub(crate) fn watch_tip(window: &Window, cx: &mut App) -> Rc<TipBounds> {
    let observers = &mut cx.default_global::<TipObservers>().0;
    observers.retain(|_, observer| observer.strong_count() != 0);
    let observer = observers
        .entry(window.window_handle().window_id())
        .or_default();
    let bounds = observer.upgrade().unwrap_or_default();
    *observer = Rc::downgrade(&bounds);
    // Switching input modality redraws before dispatch. Keep the frame the
    // reader saw until dispatch finishes, even if the key hides the tip.
    if bounds.get().is_some() {
        let previous = bounds.clone();
        cx.defer(move |_| previous.set(None));
    }
    bounds
}

/// The control last pressed. Its tip stays away until the pointer leaves, so it never covers
/// the panel or menu the press opened.
#[derive(Default)]
struct Pressed(Option<(WindowId, Bounds<Pixels>)>);
impl Global for Pressed {}

fn is_pressed(at: Point<Pixels>, window: &Window, cx: &App) -> bool {
    cx.try_global::<Pressed>()
        .and_then(|pressed| pressed.0)
        .is_some_and(|(id, bounds)| {
            id == window.window_handle().window_id() && bounds.contains(&at)
        })
}

fn watch_press() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, _| {
            let id = window.window_handle().window_id();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                if phase.capture() && bounds.contains(&event.position) {
                    cx.set_global(Pressed(Some((id, bounds))));
                }
            });
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase.capture()
                    && cx
                        .try_global::<Pressed>()
                        .and_then(|pressed| pressed.0)
                        .is_some_and(|(at, held)| at == id && !held.contains(&event.position))
                {
                    cx.set_global(Pressed(None));
                }
            });
        },
    )
    .absolute()
    .size_full()
}

#[derive(Clone)]
enum TipText {
    Hint(SharedString),
    Label(SharedString),
}

struct Tip {
    text: TipText,
    skin: Skin,
    shift: Pixels,
    anchored: bool,
}

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.anchored && is_pressed(window.mouse_position(), window, cx) {
            return div();
        }
        let card = match &self.text {
            TipText::Hint(text) => tooltip_card("tooltip", text, self.skin),
            // A press can arrive over the card without a preceding pointer move.
            TipText::Label(text) => label_tooltip_card("tooltip", text, self.skin).occlude(),
        };
        // The wrapper keeps the size GPUI measures; the card moves inside it.
        div().child(
            card.relative()
                .top(self.shift)
                .on_prepaint(|bounds, window, cx| {
                    if let Some(observer) = cx
                        .try_global::<TipObservers>()
                        .and_then(|tips| tips.0.get(&window.window_handle().window_id()))
                        .and_then(std::rc::Weak::upgrade)
                    {
                        cx.defer(move |_| observer.set(Some(bounds.dilate(px(1.)))));
                    }
                }),
        )
    }
}

/// A button centred in the first bar must clear its bottom padding and the entire next bar.
pub(super) fn next_bar_clearance() -> Pixels {
    (BAR_HEIGHT - CONTROL_HEIGHT) / 2. + BAR_HEIGHT
}

/// Extend only the bottom of the anchor: if the card flips up, it still hugs the control.
fn anchor(mut bounds: Bounds<Pixels>, clearance: Pixels) -> Bounds<Pixels> {
    bounds.size.height += clearance;
    bounds
}

/// Gives a control a tooltip immediately below it.
pub fn with_tooltip<E>(el: E, text: SharedString, skin: Skin) -> E
where
    E: StatefulInteractiveElement + ParentElement + Sized,
{
    with_tooltip_clearance(el, text, skin, px(0.))
}

/// Leaves `clearance` below the control before the usual gap.
pub(super) fn with_tooltip_clearance<E>(
    el: E,
    text: SharedString,
    skin: Skin,
    clearance: Pixels,
) -> E
where
    E: StatefulInteractiveElement + ParentElement + Sized,
{
    anchored_tip(el, TipText::Hint(text), skin, clearance)
}

/// Full text for a caption in the title bar, clear of the toolbar even when it stacks.
pub fn with_title_bar_tooltip<E>(el: E, text: SharedString, skin: Skin, toolbar: Pixels) -> E
where
    E: StatefulInteractiveElement + ParentElement,
{
    let clearance = (BAR_HEIGHT - px(Ty::Caption.line_height())) / 2. + toolbar;
    anchored_tip(el, TipText::Label(text), skin, clearance)
}

fn anchored_tip<E>(el: E, text: TipText, skin: Skin, clearance: Pixels) -> E
where
    E: StatefulInteractiveElement + ParentElement,
{
    let bounds = Rc::new(Cell::new(None));
    let seen = bounds.clone();
    el.child(watch_press())
        .on_prepaint(move |b, _, _| seen.set(Some(anchor(b, clearance))))
        .tooltip(move |window, cx| tip_view(text.clone(), skin, bounds.get(), window, cx))
}

/// Gives a row or other region the tooltip `text`, beside the pointer.
pub fn with_pointer_tooltip<E>(el: E, text: SharedString, skin: Skin) -> E
where
    E: StatefulInteractiveElement,
{
    el.tooltip(move |window, cx| tip_view(TipText::Hint(text.clone()), skin, None, window, cx))
}

fn tip_view(
    text: TipText,
    skin: Skin,
    trigger: Option<Bounds<Pixels>>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    let shift = tooltip_shift(
        trigger,
        window.mouse_position(),
        window.viewport_size().height,
    );
    cx.new(|_| Tip {
        text,
        skin,
        shift,
        anchored: trigger.is_some(),
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::{TIP_HEIGHT, anchor, next_bar_clearance, split_hint, tooltip_shift};
    use gpui_kit::{Bounds, Pixels, Point, point, px, size};

    fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    /// Where the card's top ends up, given where GPUI put the tooltip. The flip mirrors
    /// `prepaint_tooltip` in GPUI's window.rs; if that rule changes, `tooltip_shift` follows.
    fn card_top(trigger: Bounds<Pixels>, pointer: Point<Pixels>, window_height: f32) -> f32 {
        let window_height = px(window_height);
        let flipped = pointer.y + px(1.) + TIP_HEIGHT > window_height;
        let gpui_top = if flipped {
            pointer.y - TIP_HEIGHT - px(1.)
        } else {
            pointer.y + px(1.)
        };
        f32::from(gpui_top + tooltip_shift(Some(trigger), pointer, window_height))
    }

    #[test]
    fn only_a_button_that_requests_clearance_skips_the_next_bar() {
        for y in [5., 205.] {
            let button = bounds(100., y, 80., 26.);
            let pointer = point(px(110.), px(y + 1.));
            let extended = anchor(button, next_bar_clearance());
            assert_eq!(card_top(extended, pointer, 900.), y + 71.);
            assert_eq!(card_top(anchor(button, px(0.)), pointer, 900.), y + 30.);
        }
        let button = anchor(bounds(100., 205., 80., 26.), next_bar_clearance());
        assert_eq!(card_top(button, point(px(110.), px(206.)), 290.), 175.);
    }

    #[test]
    fn an_ordinary_button_gets_its_tooltip_below_the_bar_buttons() {
        let button = bounds(1200., 5., 80., 26.);
        for y in [6., 18., 30.] {
            let top = card_top(button, point(px(1240.), px(y)), 900.);
            assert_eq!(top, 35., "pointer at {y}");
        }
    }

    #[test]
    fn a_button_at_the_bottom_gets_its_tooltip_above_it() {
        let button = bounds(10., 866., 80., 26.);
        let top = card_top(button, point(px(40.), px(878.)), 900.);
        assert_eq!(top, 866. - 4. - 26.);
    }

    #[test]
    fn a_row_keeps_its_tooltip_beside_the_pointer() {
        let pointer = point(px(40.), px(120.));
        let shifted = px(121.) + tooltip_shift(None, pointer, px(900.));
        assert_eq!(f32::from(shifted), 132.);
        let bottom = point(px(40.), px(890.));
        let above = px(890. - 26. - 1.) + tooltip_shift(None, bottom, px(900.));
        assert_eq!(f32::from(above), 890. - 12. - 26.);
    }

    #[test]
    fn the_hint_after_the_last_separator_is_split_off() {
        assert_eq!(
            split_hint("Toggle file tree · Ctrl+B"),
            ("Toggle file tree", Some("Ctrl+B"))
        );
        assert_eq!(split_hint("Close"), ("Close", None));
        assert_eq!(split_hint("a · b · c"), ("a · b", Some("c")));
    }
}
