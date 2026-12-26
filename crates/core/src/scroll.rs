//! Touchpad scrolling state machines shared by the source and rich views: inertia after
//! the finger lifts, and the deliberate pull that turns to the next file at an edge.
//! Both are pure; the UI feeds them event times and pixel deltas and applies the results.
use std::collections::VecDeque;

/// Silence after the last finger event that means the finger lifted or stopped. Touchpads
/// report every 7–12 ms while a finger moves, so this is several report intervals.
pub const LIFT_GAP_MS: f64 = 40.;
/// How far back release velocity is estimated from, in milliseconds: a few reports, so a
/// finger that slows to a rest before lifting reads as stopped.
const VELOCITY_WINDOW_MS: f64 = 40.;
/// Slowest release, in logical pixels per millisecond, that still coasts.
pub const MIN_FLING_SPEED: f32 = 0.25;
/// Speed under which coasting stops.
const STOP_SPEED: f32 = 0.02;
/// Velocity retained after each millisecond of coasting; 0.997 gives a time constant of
/// about 330 ms, so a release at 1.5 px/ms travels roughly 500 px.
const DECAY_PER_MS: f32 = 0.997;
/// Fastest coast, in logical pixels per millisecond. It limits a wild release to about
/// 4000 px, and the coast still slows down smoothly to get there.
const MAX_FLING_SPEED: f32 = 12.;
/// A swipe this soon after the finger caught a coast adds to the speed it caught.
const CARRY_MS: f64 = 300.;

/// Inertia after a finger scroll ends. Wayland and X11 deliver raw touchpad deltas and
/// nothing after the finger lifts (GPUI also drops `axis_stop`), so the view decides that
/// the gesture ended once [`LIFT_GAP_MS`] pass without input and coasts from the release
/// velocity. macOS produces its own momentum events, so this is not used there.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Kinetic {
    samples: VecDeque<(f64, f32)>,
    fling: Option<Fling>,
    /// Signed speed of the coast the finger caught, and when.
    carry: Option<(f64, f32)>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fling {
    /// Release speed in logical pixels per millisecond, signed.
    v0: f32,
    started_ms: f64,
    emitted: f32,
}
impl Fling {
    fn tau() -> f32 {
        -1. / DECAY_PER_MS.ln()
    }
    fn distance(&self, now_ms: f64) -> f32 {
        let t = (now_ms - self.started_ms).max(0.) as f32;
        self.v0 * Self::tau() * (1. - (-t / Self::tau()).exp())
    }
    fn velocity(&self, now_ms: f64) -> f32 {
        let t = (now_ms - self.started_ms).max(0.) as f32;
        self.v0 * (-t / Self::tau()).exp()
    }
}
impl Kinetic {
    /// Record one finger delta (logical pixels, positive scrolls down). Any coast in
    /// progress stops: the finger is back on the pad.
    pub fn finger(&mut self, now_ms: f64, dy: f32) {
        if let Some(fling) = self.fling.take() {
            self.carry = Some((now_ms, fling.velocity(now_ms)));
        }
        self.samples.push_back((now_ms, dy));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| now_ms - *t > VELOCITY_WINDOW_MS)
        {
            self.samples.pop_front();
        }
    }
    /// Stop coasting and forget the gesture; wheel clicks, keyboard scrolling and file
    /// changes call this.
    pub fn cancel(&mut self) {
        *self = Self::default();
    }
    /// Release speed in pixels per millisecond estimated from the recent samples, or
    /// `None` when the finger had stopped before lifting.
    pub fn release_velocity(&self, now_ms: f64) -> Option<f32> {
        let (first, last) = (self.samples.front()?, self.samples.back()?);
        if self.samples.len() < 3 || now_ms - last.0 > LIFT_GAP_MS * 2. {
            return None;
        }
        let span = last.0 - first.0;
        if span < 8. {
            return None;
        }
        // The first sample's delta covers movement before the window opened.
        let distance: f32 = self.samples.iter().skip(1).map(|(_, dy)| *dy).sum();
        let v = distance / span as f32;
        (v.abs() >= MIN_FLING_SPEED).then_some(v)
    }
    /// The gesture ended at `now_ms`; start coasting when the release was fast enough.
    /// A quick swipe on top of a coast in the same direction keeps the coast's speed.
    /// Returns whether a coast began.
    pub fn lift(&mut self, now_ms: f64) -> bool {
        let v0 = self.release_velocity(now_ms);
        self.samples.clear();
        let carry = self
            .carry
            .take()
            .filter(|(caught, _)| now_ms - caught <= CARRY_MS)
            .map_or(0., |(_, v)| v);
        self.fling = v0.map(|v0| Fling {
            v0: if carry * v0 > 0. { v0 + carry } else { v0 }
                .clamp(-MAX_FLING_SPEED, MAX_FLING_SPEED),
            started_ms: now_ms,
            emitted: 0.,
        });
        self.fling.is_some()
    }
    pub fn coasting(&self) -> bool {
        self.fling.is_some()
    }
    /// Distance to scroll for the frame at `now_ms`, or `None` once coasting has stopped.
    /// Distance is a function of elapsed time, so a dropped frame resumes on the same curve.
    pub fn tick(&mut self, now_ms: f64) -> Option<f32> {
        let fling = self.fling.as_mut()?;
        let step = fling.distance(now_ms) - fling.emitted;
        fling.emitted += step;
        if fling.velocity(now_ms).abs() < STOP_SPEED {
            self.fling = None;
        }
        Some(step)
    }
}

/// Time constant of a wheel glide in milliseconds: 95% of a notch is done in 165 ms.
const GLIDE_TAU_MS: f32 = 55.;
/// Notches closer together than this are one spin of the wheel.
const SPIN_GAP_MS: f64 = 90.;
/// One notch in logical pixels, for counting how long a spin has lasted.
const NOTCH: f32 = 60.;
/// How much each notch of a spin adds to the distance of the next, and the most it can.
const SPIN_GAIN: f32 = 0.08;
const MAX_SPIN_GAIN: f32 = 3.;

/// Mouse wheel notches turned into continuous movement. Each notch adds to the distance
/// left, which shrinks exponentially, so the view reacts on the next frame and settles
/// softly. A single notch travels exactly its own distance; a long fast spin speeds up.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Glide {
    left: f32,
    ticked_ms: f64,
    notched_ms: Option<f64>,
    spin: f32,
}
impl Glide {
    /// Add `distance` logical pixels (positive scrolls down). `accelerate` lets a spin
    /// speed up, for platforms that do not already do so.
    pub fn notch(&mut self, now_ms: f64, distance: f32, accelerate: bool) {
        if distance == 0. {
            return;
        }
        // Turning back answers at once instead of finishing the old direction first.
        if self.left * distance < 0. {
            self.left = 0.;
            self.spin = 0.;
        }
        if self.notched_ms.is_none_or(|t| now_ms - t > SPIN_GAP_MS) {
            self.spin = 0.;
        }
        if self.left == 0. {
            self.ticked_ms = now_ms;
        }
        let gain = if accelerate {
            (1. + self.spin * SPIN_GAIN).min(MAX_SPIN_GAIN)
        } else {
            1.
        };
        self.left += distance * gain;
        self.spin += (distance / NOTCH).abs();
        self.notched_ms = Some(now_ms);
    }
    pub fn cancel(&mut self) {
        *self = Self::default();
    }
    pub fn gliding(&self) -> bool {
        self.left != 0.
    }
    /// Distance to scroll for the frame at `now_ms`, or `None` at rest.
    pub fn tick(&mut self, now_ms: f64) -> Option<f32> {
        if self.left == 0. {
            return None;
        }
        let dt = (now_ms - self.ticked_ms).max(0.) as f32;
        self.ticked_ms = now_ms;
        let mut step = self.left * (1. - (-dt / GLIDE_TAU_MS).exp());
        if (self.left - step).abs() < 0.5 {
            step = self.left;
        }
        self.left -= step;
        Some(step)
    }
}

/// Logical pixels a fresh gesture must pull past a file edge before the view turns to
/// the neighbouring file.
pub const PULL_THRESHOLD: f32 = 120.;

/// Turning to the previous or next file at a content edge. Reaching the edge arms the
/// gate; a later, separate gesture in the same direction then pulls against it, and the
/// turn happens once the pull reaches [`PULL_THRESHOLD`]. Coasting never pulls: the UI
/// feeds only finger and wheel events here and calls [`BoundaryScroll::arm`] when a
/// coast stops at an edge.
#[derive(Default, Debug)]
pub struct BoundaryScroll {
    armed: i8,
    pulling: bool,
    progress: f32,
}
impl BoundaryScroll {
    /// `edge` is the boundary the view sits at in the direction of `delta` (`0` when
    /// scrolling is still possible), `delta` the wheel movement (positive is down), and
    /// `fresh` whether this event starts a new gesture. Returns the direction to turn.
    pub fn update(&mut self, edge: i8, delta: f32, fresh: bool) -> Option<i8> {
        let direction = if delta > 0. {
            1
        } else if delta < 0. {
            -1
        } else {
            0
        };
        if edge == 0 {
            self.armed = direction;
            self.stop_pull();
            return None;
        }
        if edge != direction {
            self.armed = 0;
            self.stop_pull();
            return None;
        }
        if fresh {
            self.pulling = self.armed == edge;
            self.progress = 0.;
        }
        if !self.pulling {
            self.armed = edge;
            return None;
        }
        self.progress += delta.abs();
        if self.progress >= PULL_THRESHOLD {
            *self = Self::default();
            Some(edge)
        } else {
            None
        }
    }
    /// A coast (or keyboard jump) stopped at `edge`, so the next gesture may pull.
    pub fn arm(&mut self, edge: i8) {
        self.armed = edge;
        self.stop_pull();
    }
    /// The finger lifted: a pull in progress is abandoned, the arming stays.
    pub fn release(&mut self) {
        self.stop_pull();
    }
    /// How far the current pull has come, from 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.pulling {
            (self.progress / PULL_THRESHOLD).clamp(0., 1.)
        } else {
            0.
        }
    }
    /// The edge being pulled against, or 0.
    pub fn pulling(&self) -> i8 {
        if self.pulling { self.armed } else { 0 }
    }
    fn stop_pull(&mut self) {
        self.pulling = false;
        self.progress = 0.;
    }
}
