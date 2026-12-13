use super::*;
use gpui_kit::{Context, IntoElement, Render, TestAppContext, div, test::TestWindowExt};

#[test]
fn entries_are_monotone_and_end_on_time() {
    let start = Instant::now();
    for (mode, ms) in [(Motion::Snappy, 120), (Motion::Natural, 180)] {
        let mut entry = Entry(Some(start));
        let mut last = 0.;
        for elapsed in 0..ms {
            let value = entry.sample(start + Duration::from_millis(elapsed), mode);
            assert!((last..=1.).contains(&value));
            last = value;
        }
        assert_eq!(entry.sample(start + Duration::from_millis(ms), mode), 1.);
        assert!(entry.0.is_none());
    }
}

#[derive(Default)]
struct Sample {
    mounted: bool,
    progress: f32,
    dot: Option<usize>,
}

impl Render for Sample {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.mounted {
            self.progress = entry("sample".into(), true, window, cx);
            self.dot = active_dot(true, window, cx);
        }
        div()
    }
}

#[gpui_kit::test]
fn reduction_settles_live_work_and_reenabling_does_not_replay_it(cx: &mut TestAppContext) {
    let (sample, cx) = cx.add_window_view(|_, _| Sample::default());
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    for reduce in [true, false] {
        cx.update(|w, c| {
            choose(Motion::Natural, c);
            sample.update(c, |s, cx| {
                s.mounted = true;
                cx.notify();
            });
            w.render_frame(c);
            assert_eq!(sample.read(c).progress, 0.);
            assert_eq!(sample.read(c).dot, Some(0));
        });
        cx.executor().advance_clock(Duration::from_millis(60));
        cx.update(|w, c| {
            w.simulate_next_frame(c);
            w.render_frame(c);
            assert!((0.6..0.8).contains(&sample.read(c).progress));
            if reduce {
                c.set_reduce_motion(true);
            } else {
                choose(Motion::Off, c);
            }
            w.render_frame(c);
            assert_eq!(sample.read(c).progress, 1.);
            assert_eq!(sample.read(c).dot, None);
            w.simulate_next_frame(c);
            if reduce {
                c.set_reduce_motion(false);
            } else {
                choose(Motion::Natural, c);
            }
            w.render_frame(c);
            assert_eq!(sample.read(c).progress, 1.);
            assert_eq!(sample.read(c).dot, None);
            assert_eq!(w.simulate_next_frame(c), 0);
            sample.update(c, |s, cx| {
                s.mounted = false;
                cx.notify();
            });
            w.render_frame(c);
        });
    }
}

#[gpui_kit::test]
fn a_covered_wait_stops_without_replaying_when_revealed(cx: &mut TestAppContext) {
    let (sample, cx) = cx.add_window_view(|_, _| Sample::default());
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    cx.update(|w, c| {
        sample.update(c, |s, _| s.mounted = true);
        w.render_frame(c);
        assert_eq!(sample.read(c).dot, Some(0));
        covered(true, c);
        w.render_frame(c);
        assert_eq!(sample.read(c).dot, None);
        covered(false, c);
        w.render_frame(c);
        assert_eq!(sample.read(c).dot, None);
    });
    cx.run_until_parked();
    let _watch = cx.update(|_, c| c.observe(&sample, |_, _| panic!("covered wait woke the view")));
    cx.executor().advance_clock(Duration::from_millis(120));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_pass_is_finite_and_the_system_wins_over_every_choice(cx: &mut TestAppContext) {
    let (sample, cx) = cx.add_window_view(|_, _| Sample::default());
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    cx.update(|w, c| {
        c.set_reduce_motion(true);
        for mode in [Motion::Natural, Motion::Off, Motion::Snappy] {
            choose(mode, c);
            assert_eq!(effective(w, c), Motion::Off);
        }
        c.set_reduce_motion(false);
        assert_eq!(effective(w, c), Motion::Snappy);
        sample.update(c, |s, c| {
            s.mounted = true;
            c.notify();
        });
        w.render_frame(c);
    });
    for expected in [Some(1), Some(2), None, None] {
        cx.executor().advance_clock(Duration::from_millis(120));
        cx.run_until_parked();
        cx.update(|w, c| {
            w.render_frame(c);
            assert_eq!(sample.read(c).dot, expected);
        });
    }
    cx.deactivate_window();
    cx.update(|w, c| assert_eq!(effective(w, c), Motion::Off));
}
