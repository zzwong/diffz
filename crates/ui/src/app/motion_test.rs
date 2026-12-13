use super::rich_ownership_test::{opened, rooted_workbench};
use super::{Panel, Workbench};
use crate::{commands::Command, design::motion};
use diffz_core::domain::Motion;
use gpui_kit::{TestAppContext, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn motion_choices_keep_the_original_opener_across_replaced_dialogs(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        w.activate_window();
        view.update(c, |a, c| {
            a.install(opened("lib.rs", "fn example() {}"), vec![], c);
            a.browser.focus.focus(w, c);
            a.command(Command::Open, w, c);
        });
        w.render_frame(c);
    });
    for (keys, expected) in [
        ("space", Motion::Natural),
        ("down enter", Motion::Off),
        ("up enter", Motion::Snappy),
    ] {
        cx.update(|w, c| {
            view.update(c, |a, c| a.command(Command::Themes, w, c));
            w.render_frame(c);
            w.simulate_next_frame(c);
        });
        cx.simulate_keystrokes("home down down down down");
        cx.update(|w, c| {
            w.simulate_next_frame(c);
            assert_eq!(view.read(c).appearance_index, Workbench::MOTION_START + 1);
        });
        cx.simulate_keystrokes(keys);
        cx.update(|w, c| {
            let a = view.read(c);
            assert_eq!(a.panel, Panel::None);
            assert_eq!(a.settings.motion, expected);
            assert_eq!(motion::effective(w, c), expected);
            assert!(a.browser.focus.is_focused(w));
        });
    }
    cx.update(|w, c| {
        view.update(c, |a, c| {
            a.command(Command::Themes, w, c);
            a.command(Command::Palette, w, c);
        });
        w.render_frame(c);
    });
    cx.simulate_keystrokes("escape");
    cx.update(|w, c| assert!(view.read(c).browser.focus.is_focused(w)));
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn motion_off_and_system_reduction_stop_a_coast_but_not_the_finger(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, VisualTestContext, point};
    use std::time::Duration;
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        w.activate_window();
        view.update(c, |a, c| {
            a.settings.wrap = Some(true);
            a.install(opened("long.txt", &"example ".repeat(2500)), vec![], c);
        });
        w.render_frame(c);
    });
    cx.run_until_parked();
    let position = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            w.simulate_next_frame(c);
            w.render_frame(c);
            let v = view.read(c).viewport.as_ref().unwrap().borrow();
            let frame = v.last.as_ref().unwrap();
            (frame.rows[0].index, frame.rows[0].y)
        })
    };
    let swipe = |cx: &mut VisualTestContext| {
        for dy in [-10., -10., -10., 0.] {
            cx.executor().advance_clock(Duration::from_millis(8));
            cx.simulate_event(ScrollEvent {
                position: point(px(600.), px(300.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            });
        }
    };
    for system in [true, false] {
        let start = position(cx);
        swipe(cx);
        let release = position(cx);
        assert_ne!(start, release);
        cx.executor().advance_clock(Duration::from_millis(20));
        let moving = position(cx);
        assert_ne!(moving, release);
        cx.update(|_, c| {
            if system {
                c.set_reduce_motion(true);
            } else {
                motion::choose(Motion::Off, c);
            }
        });
        cx.executor().advance_clock(Duration::from_millis(20));
        assert_eq!(position(cx), moving);
        swipe(cx);
        let direct = position(cx);
        assert_ne!(moving, direct);
        cx.executor().advance_clock(Duration::from_millis(20));
        assert_eq!(position(cx), direct);
        cx.update(|_, c| {
            if system {
                c.set_reduce_motion(false);
            } else {
                motion::choose(Motion::Snappy, c);
            }
        });
    }
}
