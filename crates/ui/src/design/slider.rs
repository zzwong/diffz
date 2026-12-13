//! A labelled percentage range. The thumb and the keyboard share one stop.
use super::{
    CONTROL_HEIGHT, RADIUS_MD, Role as Ty, SPACE_2, SPACE_8, TOGGLE_KNOB, TypeStyle, focus_ring,
    tab_stop,
};
use crate::theme::{Ground, Ink, Skin};
use gpui_kit::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

pub(crate) type SetPercent = Rc<dyn Fn(u8, &mut Window, &mut App)>;

/// A scrub surface can share the slider's keyboard stop. Capture from the press,
/// without waiting for GPUI's drag threshold or a second motion event.
pub(crate) fn scrub(
    element: Stateful<Div>,
    focus: &FocusHandle,
    set: SetPercent,
    track: impl Fn(Bounds<Pixels>, &Window) -> Bounds<Pixels> + 'static,
) -> Stateful<Div> {
    capture_scrub(
        element,
        focus,
        move |phase, value, w, c| {
            if phase != ScrubPhase::Abort {
                set((value * 100.).round() as u8, w, c);
            }
        },
        track,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScrubPhase {
    Start,
    Move,
    Finish,
    Abort,
}

pub(super) fn capture_scrub(
    element: Stateful<Div>,
    focus: &FocusHandle,
    set: impl Fn(ScrubPhase, f32, &mut Window, &mut App) + 'static,
    track: impl Fn(Bounds<Pixels>, &Window) -> Bounds<Pixels> + 'static,
) -> Stateful<Div> {
    let focus = focus.clone();
    let capture = canvas(
        |bounds, window, cx| {
            let pressed = window.use_keyed_state("scrubbing", cx, |_, _| Cell::new(false));
            (
                window.insert_hitbox(bounds, HitboxBehavior::Normal),
                pressed,
            )
        },
        move |bounds, (hit, pressed), window, _| {
            let bounds = track(bounds, window);
            if bounds.size.width <= px(0.) {
                return;
            }
            let update = Rc::new(move |phase, x: Pixels, w: &mut Window, c: &mut App| {
                let fraction = (x - bounds.left()) / bounds.size.width;
                set(phase, fraction.clamp(0., 1.), w, c);
            });
            let start = update.clone();
            let down = pressed.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, w, c| {
                if phase.bubble() && e.button == MouseButton::Left && hit.is_hovered(w) {
                    down.read(c).set(true);
                    focus.focus(w, c);
                    start(ScrubPhase::Start, e.position.x, w, c);
                    c.stop_propagation();
                }
            });
            let drag = update.clone();
            let active = pressed.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, c| {
                if phase.capture() && active.read(c).get() {
                    if e.pressed_button == Some(MouseButton::Left) {
                        drag(ScrubPhase::Move, e.position.x, w, c);
                    } else {
                        active.read(c).set(false);
                        drag(ScrubPhase::Abort, e.position.x, w, c);
                    }
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, w, c| {
                if phase.capture()
                    && e.button == MouseButton::Left
                    && pressed.read(c).replace(false)
                {
                    update(ScrubPhase::Finish, e.position.x, w, c);
                    c.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset_0();
    element.relative().cursor_col_resize().child(capture)
}

pub(super) fn rail(mut bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    bounds.origin.x += TOGGLE_KNOB / 2.;
    bounds.size.width = (bounds.size.width - TOGGLE_KNOB).max(px(0.));
    bounds
}

pub(crate) fn slider(
    id: &'static str,
    label: &'static str,
    value: u8,
    focus: &FocusHandle,
    skin: Skin,
    ground: Ground,
    set: SetPercent,
) -> Stateful<Div> {
    let value = value.min(100);
    let fill = skin.ground(ground);
    let text = skin.ink(Ink::Text, fill);
    let track = scrub(
        slider_track(id, value as f32 / 100., skin, ground),
        focus,
        set.clone(),
        |bounds, _| rail(bounds),
    );
    slider_stop(id, focus, skin, ground)
        .aria_label(label)
        .aria_value(format!("{value}%"))
        .aria_numeric_value(value.into())
        .aria_min_numeric_value(0.)
        .aria_max_numeric_value(100.)
        .aria_numeric_value_step(1.)
        .on_a11y_action(accesskit::Action::Increment, {
            let inc = set.clone();
            move |_, w, c| inc((value + 1).min(100), w, c)
        })
        .on_a11y_action(accesskit::Action::Decrement, {
            let dec = set.clone();
            move |_, w, c| dec(value.saturating_sub(1), w, c)
        })
        .on_a11y_action(accesskit::Action::SetValue, {
            let set = set.clone();
            move |data, w, c| {
                if let Some(accesskit::ActionData::NumericValue(v)) = data
                    && v.is_finite()
                {
                    set(v.round().clamp(0., 100.) as u8, w, c);
                }
            }
        })
        .on_key_down(move |e, window, cx| {
            if e.keystroke.modifiers.modified() {
                return;
            }
            let next = match e.keystroke.key.as_str() {
                "home" => 0,
                "end" => 100,
                "left" | "down" => value.saturating_sub(1),
                "right" | "up" => (value + 1).min(100),
                _ => return,
            };
            set(next, window, cx);
            window.prevent_default();
            cx.stop_propagation();
        })
        .debug_selector(|| "percent-slider".into())
        .ty(Ty::Control)
        .text_color(text)
        .whitespace_nowrap()
        .child(label)
        .child(track)
        .child(
            div()
                .w(SPACE_8 * 5.)
                .text_right()
                .child(format!("{value}%")),
        )
}

pub(super) fn slider_track(
    id: &'static str,
    fraction: f32,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let fill = skin.ground(ground);
    let muted = skin.ink(Ink::Muted, fill);
    let thumb = skin.focus_ring(ground);
    div()
        .id((id, 0usize))
        .flex_1()
        .min_w_0()
        .h_full()
        .debug_selector(|| "slider-rail".into())
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let rail = rail(bounds);
                    let y = rail.center().y;
                    let x = rail.left() + rail.size.width * fraction;
                    window.paint_quad(quad(
                        Bounds::new(
                            point(rail.left(), y - SPACE_2 / 2.),
                            size(rail.size.width, SPACE_2),
                        ),
                        SPACE_2,
                        muted,
                        px(0.),
                        muted,
                        BorderStyle::Solid,
                    ));
                    window.paint_quad(quad(
                        Bounds::new(
                            point(x - TOGGLE_KNOB / 2., y - TOGGLE_KNOB / 2.),
                            size(TOGGLE_KNOB, TOGGLE_KNOB),
                        ),
                        TOGGLE_KNOB / 2.,
                        thumb,
                        SPACE_2,
                        fill,
                        BorderStyle::Solid,
                    ));
                },
            )
            .size_full(),
        )
}

pub(super) fn slider_stop(
    id: &'static str,
    focus: &FocusHandle,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    tab_stop(div().id(id), Some(focus))
        .role(Role::Slider)
        .w_full()
        .h(CONTROL_HEIGHT)
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(SPACE_8)
        .rounded(RADIUS_MD)
        .focus_visible(move |s| s.shadow(focus_ring(skin, ground)))
}
