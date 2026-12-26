//! Wheel and touchpad scrolling shared by the source and rich views: gesture tracking,
//! inertia after the finger lifts, and the pull that turns to a neighbouring file at an
//! edge. The pure state machines live in `diffz_core::scroll`; this file feeds them
//! platform events and applies their output to whichever view is showing.
mod smooth;

use crate::app::{Panel, Workbench};
use crate::design::motion;
use diffz_core::{domain::Motion, scroll::LIFT_GAP_MS};
use gpui_kit::{prelude::*, *};
use std::time::{Duration, Instant};

pub(crate) use smooth::{SmoothScroll, claim};

/// Whether the platform leaves inertia to the application. macOS synthesises momentum
/// events itself; Wayland and X11 deliver raw finger deltas and then nothing.
const CLIENT_INERTIA: bool = !cfg!(target_os = "macos");
/// A gesture that begins within this long of the previous one ending does not count as a
/// separate, deliberate gesture at a file edge.
const FRESH_GAP: Duration = Duration::from_millis(350);

#[derive(Default)]
pub(crate) struct GestureState {
    boundary: diffz_core::scroll::BoundaryScroll,
    last_wheel: Option<Instant>,
    kinetic: diffz_core::scroll::Kinetic,
    active: bool,
    lift_task: Option<Task<()>>,
    coast_ticking: bool,
    epoch: Option<Instant>,
}

impl GestureState {
    pub(crate) fn pull(&self) -> (i8, f32) {
        (self.boundary.pulling(), self.boundary.progress())
    }

    #[cfg(test)]
    pub(crate) fn coasting(&self) -> bool {
        self.kinetic.coasting()
    }

    pub(crate) fn reset_boundary(&mut self) {
        self.boundary = Default::default();
    }

    fn now_ms(&mut self, now: Instant) -> f64 {
        now.duration_since(*self.epoch.get_or_insert(now))
            .as_secs_f64()
            * 1000.
    }

    pub(crate) fn cancel(&mut self) {
        self.kinetic.cancel();
        self.active = false;
        self.lift_task = None;
    }
}

/// The view a wheel event or coast step applies to.
pub(crate) enum ScrollTarget {
    Source,
    Rich(ListState),
}

impl Workbench {
    // Reading beside a draft must not turn the file or move focus out of the form.
    fn scroll_beside_form(&self, window: &Window) -> bool {
        (self.panel == Panel::Line && self.thread_root.is_none())
            || self.review_dock(window).is_some()
    }

    pub(crate) fn allow_inertia(&self, window: &Window, cx: &App) -> bool {
        CLIENT_INERTIA
            && motion::for_input(window, cx) != Motion::Off
            && !self.showing_home
            && self.quick_menu.is_none()
            && self.media.viewer.is_none()
            && (self.panel == Panel::None || self.scroll_beside_form(window))
    }

    /// Drop release velocity, not direct finger input or a pending view save.
    pub(crate) fn stop_inertia(&mut self, cx: &mut Context<Self>) {
        let coasting = self.gesture.kinetic.coasting();
        self.gesture.kinetic.cancel();
        if coasting {
            self.scroll_settled(cx);
        }
    }

    /// Both views route their `on_scroll` here.
    pub(crate) fn wheel(
        &mut self,
        event: &ScrollEvent,
        target: ScrollTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if diffz_core::timing::scroll_trace() {
            eprintln!(
                "diffz-scroll wheel t={} phase={:?} delta={:?}",
                diffz_core::timing::trace_us(),
                event.touch_phase,
                event.delta
            );
        }
        let beside_form = self.scroll_beside_form(window);
        if self.panel != Panel::None && !beside_form {
            return;
        }
        // The source and rich views coast on their own, so that a coast stops at a file edge.
        claim(cx);
        let font = self
            .displayed_viewport()
            .map_or(14., |v| v.borrow().font_size);
        let (x, y, precise) = match event.delta {
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y), true),
            ScrollDelta::Lines(p) => (p.x * font * 1.4, p.y * font * 1.4, false),
        };
        // A glide is still the mouse wheel, however small its steps.
        let precise = precise && !smooth::synthetic(cx);
        let now = cx.background_executor().now();
        let now_ms = self.gesture.now_ms(now);
        // libinput reports a zero delta when the finger leaves the pad, and the compositor
        // forwards it just before `axis_stop`; GPUI drops the stop but passes the zero.
        let lifted = matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled)
            || (precise && x == 0. && y == 0.);
        if lifted {
            self.finger_lifted(window, cx);
            return;
        }
        // A new gesture: the platform says so, or the previous one ended a while ago. The
        // gap matters on macOS too, where the system's own momentum events follow `Ended`.
        let fresh = event.touch_phase == TouchPhase::Started
            || (!self.gesture.active
                && self
                    .gesture
                    .last_wheel
                    .is_none_or(|last| now.duration_since(last) > FRESH_GAP));
        self.gesture.last_wheel = Some(now);
        self.gesture.active = true;
        if precise && self.allow_inertia(window, cx) {
            self.gesture.kinetic.finger(now_ms, -y);
        } else {
            self.gesture.kinetic.cancel();
        }
        self.show_scrollbars(cx);
        // The lift may never be reported (X11, other compositors); a silence decides it.
        self.gesture.lift_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(LIFT_GAP_MS as u64))
                .await;
            let _ = this.update_in(cx, |this, window, cx| this.finger_lifted(window, cx));
        }));

        let mut turn = None;
        // A file turn would move focus out of the form and change its source.
        if beside_form {
            self.gesture.reset_boundary();
        } else if y.abs() > x.abs() && y.abs() > 0.1 {
            let edge = match &target {
                ScrollTarget::Source => self
                    .displayed_viewport()
                    .map_or(0, |v| v.borrow().boundary(-y)),
                ScrollTarget::Rich(list) => {
                    let (start, end) = rich_edges(list);
                    Workbench::edge_of(-y, start, end)
                }
            };
            turn = self.gesture.boundary.update(edge, -y, fresh);
            if edge != 0 {
                self.reader_status(edge_status(edge, self.gesture.boundary.progress()).into());
            }
        }
        match target {
            ScrollTarget::Source => {
                if turn.is_none()
                    && let Some(v) = self.displayed_viewport()
                {
                    v.borrow_mut().scroll(-x, -y);
                }
            }
            // The list scrolled itself before this bubble-phase listener ran.
            ScrollTarget::Rich(_) => {}
        }
        if let Some(direction) = turn {
            self.gesture.kinetic.cancel();
            self.turn_file(direction, window, cx);
        }
        cx.stop_propagation();
        cx.notify();
    }
    /// The gesture ended: start coasting when the release was fast, drop any pull in
    /// progress, and persist the position.
    fn finger_lifted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gesture.lift_task = None;
        if !self.gesture.active {
            return;
        }
        self.gesture.active = false;
        self.gesture.boundary.release();
        let now_ms = self.gesture.now_ms(cx.background_executor().now());
        if self.allow_inertia(window, cx) && self.gesture.kinetic.lift(now_ms) {
            if diffz_core::timing::scroll_trace() {
                eprintln!("diffz-scroll coast t={}", diffz_core::timing::trace_us());
            }
            self.start_coast(window, cx);
        } else {
            self.gesture.kinetic.cancel();
            self.scroll_settled(cx);
        }
        cx.notify();
    }
    /// Advance the coast once per frame until it stops or meets an edge.
    fn start_coast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gesture.coast_ticking {
            return;
        }
        self.gesture.coast_ticking = true;
        cx.on_next_frame(window, |this, window, cx| this.coast_tick(window, cx));
    }
    fn coast_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.allow_inertia(window, cx) {
            self.stop_inertia(cx);
        }
        if !self.gesture.kinetic.coasting() {
            self.gesture.coast_ticking = false;
            return;
        }
        let now_ms = self.gesture.now_ms(cx.background_executor().now());
        if let Some(step) = self.gesture.kinetic.tick(now_ms)
            && step != 0.
            && !self.apply_coast_step(step)
        {
            // The coast met an edge: stop there and let the next gesture pull.
            self.gesture.kinetic.cancel();
            self.gesture.boundary.arm(if step > 0. { 1 } else { -1 });
        }
        if self.gesture.kinetic.coasting() {
            cx.on_next_frame(window, |this, window, cx| this.coast_tick(window, cx));
        } else {
            self.gesture.coast_ticking = false;
            self.scroll_settled(cx);
        }
        cx.notify();
    }
    /// Scroll the showing view by `step` (positive is down); false when it sits at the
    /// edge the step moves towards.
    fn apply_coast_step(&mut self, step: f32) -> bool {
        if self.rich_active() {
            let Some(list) = self.rich_cache.as_ref().map(|c| c.list.clone()) else {
                return false;
            };
            let (start, end) = rich_edges(&list);
            if Workbench::edge_of(step, start, end) != 0 {
                return false;
            }
            list.scroll_by(px(step));
            true
        } else {
            let Some(v) = self.displayed_viewport() else {
                return false;
            };
            let mut v = v.borrow_mut();
            if v.boundary(step) != 0 {
                return false;
            }
            v.scroll(0., step);
            true
        }
    }
    /// Scrolling has come to rest: save the view and hide the scrollbars after a moment.
    fn scroll_settled(&mut self, cx: &mut Context<Self>) {
        self.schedule_view_save(cx);
        self.scrollbar_hide_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(700))
                    .await;
                let done = this
                    .update(cx, |this, cx| {
                        if this.scrollbar_drag || this.horizontal_drag || this.gesture.active {
                            return false;
                        }
                        if let Some(v) = this.displayed_viewport() {
                            v.borrow_mut().scrollbars_visible = false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        }));
    }
    fn show_scrollbars(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = self.displayed_viewport() {
            let mut v = v.borrow_mut();
            if !v.scrollbars_visible {
                v.scrollbars_visible = true;
                cx.notify();
            }
        }
        // The hide timer restarts once the gesture (or its coast) settles.
        self.scrollbar_hide_task = None;
    }
    /// Stop any coast and forget the gesture, e.g. when the file changes under it.
    pub(crate) fn cancel_scroll_gesture(&mut self) {
        self.gesture.cancel();
    }
}

/// Whether the rich list sits at its first item's top, and at its last item's bottom.
pub(crate) fn rich_edges(list: &ListState) -> (bool, bool) {
    let top = list.logical_scroll_top();
    let at_start = top.item_ix == 0 && top.offset_in_item <= px(0.5);
    let count = list.item_count();
    let viewport = list.viewport_bounds();
    let at_end = count == 0
        || list
            .bounds_for_item(count - 1)
            .is_some_and(|b| b.bottom() <= viewport.bottom() + px(0.5));
    (at_start, at_end)
}

/// Status line while a gesture sits at a file edge.
fn edge_status(edge: i8, progress: f32) -> &'static str {
    match (edge > 0, progress > 0.) {
        (true, false) => "End of file · scroll again to pull the next file in",
        (true, true) => "Keep pulling for the next file",
        (false, false) => "Start of file · scroll again to pull the previous file in",
        (false, true) => "Keep pulling for the previous file",
    }
}
