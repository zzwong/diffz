//! Smooth scrolling for everything under the pointer. One layer at the root of a window
//! sees each scroll event first. It turns mouse wheel notches into a glide, and coasts
//! after a touchpad swipe on platforms that send no momentum of their own. Both arrive at
//! the scroll container under the pointer as ordinary small scroll events, so no list or
//! panel needs its own support.
use super::CLIENT_INERTIA;
use crate::design::motion;
use diffz_core::{
    domain::Motion,
    scroll::{Glide, Kinetic, LIFT_GAP_MS},
};
use gpui_kit::{prelude::*, *};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

/// One wheel line in logical pixels, as GPUI's lists count it.
const LINE: f32 = 20.;
/// macOS speeds up a wheel spin itself, and Windows sends touchpads through as wheels.
const ACCELERATE: bool = cfg!(target_os = "linux");
/// A finger resting on the pad moves the pointer, which catches a coast.
const CATCH_DISTANCE: f32 = 3.;

/// What the event being delivered right now is, for views that track gestures themselves.
#[derive(Default)]
struct Delivery {
    synthetic: bool,
    claimed: bool,
}
impl Global for Delivery {}

/// Whether the current scroll event is a step of a glide or coast, not a finger.
pub(crate) fn synthetic(cx: &App) -> bool {
    cx.try_global::<Delivery>().is_some_and(|d| d.synthetic)
}

/// Called by a view that coasts on its own, or must not coast at all.
pub(crate) fn claim(cx: &mut App) {
    cx.default_global::<Delivery>().claimed = true;
}

#[derive(Default)]
struct State {
    glide: Point<Glide>,
    kinetic: Point<Kinetic>,
    /// Where the last notch or finger movement was.
    position: Point<Pixels>,
    finger: bool,
    ticking: bool,
    lift: Option<Task<()>>,
    epoch: Option<Instant>,
    keys: Option<Subscription>,
}

impl State {
    fn now(&mut self, cx: &App) -> f64 {
        let now = cx.background_executor().now();
        now.duration_since(*self.epoch.get_or_insert(now))
            .as_secs_f64()
            * 1000.
    }

    fn stop(&mut self) {
        self.glide.x.cancel();
        self.glide.y.cancel();
        self.kinetic.x.cancel();
        self.kinetic.y.cancel();
        self.finger = false;
        self.lift = None;
    }

    fn coasting(&self) -> bool {
        self.kinetic.x.coasting() || self.kinetic.y.coasting()
    }

    fn moving(&self) -> bool {
        self.coasting() || self.glide.x.gliding() || self.glide.y.gliding()
    }
}

#[derive(Clone, Default)]
pub(crate) struct SmoothScroll(Rc<RefCell<State>>);

impl SmoothScroll {
    /// The layer that listens. It must be the first child of the window's root, so that it
    /// hears an event before anything else does.
    pub(crate) fn layer(&self) -> impl IntoElement {
        let this = self.clone();
        canvas(
            |_, _, _| (),
            move |_, _, window, cx| {
                let scroll = this.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        scroll.scrolled(event, window, cx);
                    }
                });
                let pressed = this.clone();
                window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        pressed.0.borrow_mut().stop();
                    }
                });
                let moved = this.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                    if phase == DispatchPhase::Capture {
                        let mut state = moved.0.borrow_mut();
                        let distance = (event.position - state.position).magnitude() as f32;
                        if !state.coasting() {
                            // Steps carry a position; an old one would undo the pointer's hover.
                            state.position = event.position;
                        } else if distance > CATCH_DISTANCE {
                            state.stop();
                        }
                    }
                });
                // A dialog or a binding can take a key before any listener here hears it.
                let (handle, typed) = (window.window_handle(), Rc::downgrade(&this.0));
                this.0.borrow_mut().keys.get_or_insert_with(|| {
                    cx.intercept_keystrokes(move |_, window, _| {
                        if window.window_handle() == handle
                            && let Some(state) = typed.upgrade()
                        {
                            state.borrow_mut().stop();
                        }
                    })
                });
            },
        )
        .absolute()
        .size_0()
    }

    #[cfg(test)]
    pub(crate) fn coasting(&self) -> bool {
        self.0.borrow().coasting()
    }

    fn scrolled(&self, event: &ScrollEvent, window: &mut Window, cx: &mut App) {
        if synthetic(cx) || event.source == ScrollSource::Touch {
            return;
        }
        let mut state = self.0.borrow_mut();
        // A magnified window pans on the way here, so its events cannot be sent again.
        if motion::for_input(window, cx) == Motion::Off
            || event.modifiers.modified()
            || !window.magnification().is_identity()
        {
            state.stop();
            return;
        }
        let now = state.now(cx);
        match event.delta {
            ScrollDelta::Lines(lines) => {
                state.kinetic.x.cancel();
                state.kinetic.y.cancel();
                state.finger = false;
                state.lift = None;
                state.position = event.position;
                state.glide.x.notch(now, lines.x * LINE, ACCELERATE);
                state.glide.y.notch(now, lines.y * LINE, ACCELERATE);
                drop(state);
                cx.stop_propagation();
                self.run(window);
            }
            ScrollDelta::Pixels(delta) if CLIENT_INERTIA => {
                state.glide.x.cancel();
                state.glide.y.cancel();
                let lifted = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled)
                    || delta.is_zero();
                if lifted {
                    drop(state);
                    self.lifted(window, cx);
                    return;
                }
                cx.default_global::<Delivery>().claimed = false;
                state.position = event.position;
                state.finger = true;
                state.kinetic.x.finger(now, f32::from(delta.x));
                state.kinetic.y.finger(now, f32::from(delta.y));
                // X11 and some compositors never report the lift; a silence decides it.
                let this = self.clone();
                state.lift = Some(window.spawn(cx, async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(LIFT_GAP_MS as u64))
                        .await;
                    let _ = cx.update(|window, cx| this.lifted(window, cx));
                }));
            }
            ScrollDelta::Pixels(_) => state.stop(),
        }
    }

    fn lifted(&self, window: &mut Window, cx: &mut App) {
        let mut state = self.0.borrow_mut();
        if !std::mem::take(&mut state.finger) {
            return;
        }
        let claimed = cx.try_global::<Delivery>().is_some_and(|d| d.claimed);
        if claimed || motion::for_input(window, cx) == Motion::Off {
            state.stop();
            return;
        }
        let now = state.now(cx);
        let x = state.kinetic.x.lift(now);
        let y = state.kinetic.y.lift(now);
        drop(state);
        if x || y {
            self.run(window);
        }
    }

    fn run(&self, window: &Window) {
        if !std::mem::replace(&mut self.0.borrow_mut().ticking, true) {
            self.next(window);
        }
    }

    fn next(&self, window: &Window) {
        let this = self.clone();
        window.on_next_frame(move |window, cx| this.tick(window, cx));
    }

    fn tick(&self, window: &mut Window, cx: &mut App) {
        let mut state = self.0.borrow_mut();
        if motion::for_input(window, cx) == Motion::Off || !window.magnification().is_identity() {
            state.stop();
        }
        if !state.moving() {
            state.ticking = false;
            return;
        }
        let now = state.now(cx);
        let mut step = |axis: fn(&mut State) -> (&mut Glide, &mut Kinetic)| {
            let (glide, kinetic) = axis(&mut state);
            glide.tick(now).unwrap_or(0.) + kinetic.tick(now).unwrap_or(0.)
        };
        let delta = point(
            step(|s| (&mut s.glide.x, &mut s.kinetic.x)),
            step(|s| (&mut s.glide.y, &mut s.kinetic.y)),
        );
        let position = state.position;
        drop(state);
        if delta.x != 0. || delta.y != 0. {
            let event = ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(delta.map(px)),
                ..Default::default()
            };
            cx.default_global::<Delivery>().synthetic = true;
            window.dispatch_event(event.to_platform_input(), cx);
            cx.default_global::<Delivery>().synthetic = false;
        }
        self.next(window);
    }
}
