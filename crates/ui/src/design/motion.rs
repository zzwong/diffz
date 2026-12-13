//! Decorative motion never owns layout, input, or the lifetime of a surface.
use diffz_core::domain::Motion;
use gpui_kit::{App, BoxShadow, ElementId, Global, Task, Window};
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

pub(crate) const CHOICES: [(Motion, &str); 3] = [
    (Motion::Snappy, "Snappy"),
    (Motion::Natural, "Natural"),
    (Motion::Off, "Off"),
];

#[derive(Default)]
struct Policy {
    choice: Motion,
    before_off: bool,
    covered: bool,
}
impl Global for Policy {}

pub(crate) fn choose(choice: Motion, cx: &mut App) {
    use gpui_kit::base::{ReduceMotionPreference, set_reduce_motion_preference};
    let old = cx.default_global::<Policy>();
    let previous = std::mem::replace(&mut old.choice, choice);
    if previous == choice {
        return;
    }
    if choice == Motion::Off {
        // Include Kit's own scroll effects. Base continues to cache system changes.
        cx.global_mut::<Policy>().before_off = cx.reduce_motion();
        set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
    } else if previous == Motion::Off {
        // System keeps the current flag on desktops without a reading. Restore
        // the fallback first; any cached desktop request takes precedence.
        cx.set_reduce_motion(cx.global::<Policy>().before_off);
        set_reduce_motion_preference(ReduceMotionPreference::System, cx);
    }
}

pub(crate) fn activated(window: &Window, cx: &mut App) {
    // Linux already has a live portal subscription. AppKit exposes a local
    // preference that Base reads on demand, not a subscription.
    if cfg!(target_os = "macos") && window.is_window_active() {
        gpui_kit::base::apply_system_reduce_motion(cx);
    }
}

pub(crate) fn covered(covered: bool, cx: &mut App) {
    if cx
        .try_global::<Policy>()
        .is_none_or(|p| p.covered != covered)
    {
        cx.default_global::<Policy>().covered = covered;
    }
}

fn choice(cx: &App) -> Motion {
    cx.try_global::<Policy>()
        .map_or_else(Motion::default, |p| p.choice)
}

/// Off owns Kit's flag, so it cannot tell us what the desktop requested.
pub(crate) fn system_override(cx: &App) -> bool {
    choice(cx) != Motion::Off && cx.reduce_motion()
}

/// A finger gesture belongs to the visible window under the pointer, even
/// when another window has keyboard focus.
pub(crate) fn for_input(window: &Window, cx: &App) -> Motion {
    if cx.reduce_motion() || !window.is_visible() {
        Motion::Off
    } else {
        choice(cx)
    }
}

pub(crate) fn effective(window: &Window, cx: &App) -> Motion {
    if window.is_window_active() {
        for_input(window, cx)
    } else {
        Motion::Off
    }
}

pub(crate) fn detail(mode: Motion) -> gpui_kit::SharedString {
    match mode {
        Motion::Off => "Stops interface animations and scroll coasting.".into(),
        Motion::Snappy | Motion::Natural => format!(
            "Shadows and backdrops deepen over {} ms.",
            span(mode).as_millis()
        )
        .into(),
    }
}

fn span(mode: Motion) -> Duration {
    Duration::from_millis(match mode {
        Motion::Snappy => 120,
        Motion::Natural => 180,
        Motion::Off => 0,
    })
}

struct Entry(Option<Instant>);

impl Entry {
    fn sample(&mut self, now: Instant, mode: Motion) -> f32 {
        let Some(start) = self.0 else { return 1. };
        let elapsed = now.saturating_duration_since(start);
        let duration = span(mode);
        if elapsed >= duration {
            self.0 = None;
            return 1.;
        }
        let t = elapsed.as_secs_f32() / duration.as_secs_f32();
        1. - (1. - t).powi(3)
    }
}

/// GPUI forgets element state when a surface leaves the tree. A settled entry
/// stays settled through typing, resize, focus changes and preference changes.
pub(crate) fn entry(id: ElementId, visible: bool, window: &mut Window, cx: &App) -> f32 {
    window.with_global_id(id, |id, window| {
        window.with_element_state(id, |state: Option<Entry>, window| {
            let now = cx.background_executor().now();
            let mut state = state.unwrap_or(Entry(Some(now)));
            let mode = if visible {
                effective(window, cx)
            } else {
                Motion::Off
            };
            let progress = state.sample(now, mode);
            if progress < 1. {
                window.request_animation_frame();
            }
            (progress, state)
        })
    })
}

pub(crate) fn shadows(mut layers: Vec<BoxShadow>, progress: f32) -> Vec<BoxShadow> {
    for layer in &mut layers {
        layer.color.a *= 0.4 + 0.6 * progress;
    }
    layers
}

/// One pass over the three dots, not a refresh loop for the duration of a read.
/// Keep the wait in element state so unmounting cancels it.
struct Pass {
    start: Instant,
    step: usize,
    wait: Option<Task<()>>,
}

pub(super) fn active_dot(visible: bool, window: &mut Window, cx: &App) -> Option<usize> {
    window.with_global_id("working-dots".into(), |id, window| {
        window.with_element_state(id, |state: Option<Pass>, window| {
            let now = cx.background_executor().now();
            let mut pass = state.unwrap_or(Pass {
                start: now,
                step: 0,
                wait: None,
            });
            let interval = span(effective(window, cx));
            let elapsed = now.saturating_duration_since(pass.start);
            if !visible
                || cx.try_global::<Policy>().is_some_and(|p| p.covered)
                || elapsed >= interval * 3
                || pass.step == 3
            {
                pass.step = 3;
                pass.wait = None;
                return (None, pass);
            }
            let step = (elapsed.as_millis() / interval.as_millis()) as usize;
            if pass.wait.is_none() || pass.step != step {
                let view = window.current_view();
                let deadline = interval * (step as u32 + 1);
                let wait = cx.background_executor().timer(deadline - elapsed);
                pass.wait = Some(cx.spawn(async move |cx| {
                    wait.await;
                    cx.update(|cx| cx.notify(view));
                }));
                pass.step = step;
            }
            (Some(step), pass)
        })
    })
}
