use super::{
    Workbench,
    rich_ownership_test::{opened, rooted_workbench},
};
use crate::{commands::Command, design::motion};
use diffz_core::domain::Motion;
#[cfg(not(target_os = "macos"))]
use gpui_kit::MouseButton;
use gpui_kit::{
    Entity, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px, size,
    test::TestWindowExt,
};
use std::time::Duration;

/// A small window with the Appearance list, which is longer than its dialog, open.
fn appearance(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(780.), px(520.)));
    cx.update(|w, c| {
        w.activate_window();
        view.update(c, |a, c| a.command(Command::Themes, w, c));
        w.render_frame(c);
        w.press("home", c);
    });
    frame(cx, 8);
    (view, cx)
}

fn frame(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
    cx.update(|w, c| {
        w.simulate_next_frame(c);
        w.render_frame(c);
    });
}

fn offset(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> f32 {
    cx.update(|_, c| f32::from(view.read(c).appearance_scroll.offset().y))
}

fn send(view: &Entity<Workbench>, cx: &mut VisualTestContext, delta: ScrollDelta) {
    let position = cx.update(|_, c| view.read(c).appearance_scroll.bounds().center());
    cx.simulate_event(ScrollEvent {
        position,
        delta,
        ..Default::default()
    });
}

fn notch(view: &Entity<Workbench>, cx: &mut VisualTestContext) {
    send(view, cx, ScrollDelta::Lines(point(0., -3.)));
}

#[cfg(not(target_os = "macos"))]
fn swipe(view: &Entity<Workbench>, cx: &mut VisualTestContext) {
    for dy in [-8., -8., -8., -8., 0.] {
        cx.executor().advance_clock(Duration::from_millis(8));
        send(view, cx, ScrollDelta::Pixels(point(px(0.), px(dy))));
    }
}

#[gpui_kit::test]
fn a_wheel_notch_glides_a_list_and_motion_off_jumps(cx: &mut TestAppContext) {
    let (view, cx) = appearance(cx);
    let start = offset(&view, cx);
    notch(&view, cx);
    assert_eq!(offset(&view, cx), start);
    let mut last = start;
    for _ in 0..4 {
        frame(cx, 8);
        let now = offset(&view, cx);
        assert!(now < last && now > start - 60.);
        last = now;
    }
    for _ in 0..50 {
        frame(cx, 8);
    }
    let rest = offset(&view, cx);
    assert!((rest - start + 60.).abs() < 0.1, "{start} to {rest}");
    cx.update(|_, c| motion::choose(Motion::Off, c));
    notch(&view, cx);
    assert!((offset(&view, cx) - rest + 60.).abs() < 0.1);
}

#[cfg(not(target_os = "macos"))]
#[gpui_kit::test]
fn a_swipe_coasts_a_list_until_a_press_or_key(cx: &mut TestAppContext) {
    let (view, cx) = appearance(cx);
    for key in [false, true] {
        let start = offset(&view, cx);
        swipe(&view, cx);
        let released = offset(&view, cx);
        assert!((released - start + 32.).abs() < 0.1);
        frame(cx, 16);
        let coasting = offset(&view, cx);
        assert!(coasting < released);
        if key {
            cx.simulate_keystrokes("x");
        } else {
            let position = cx.update(|_, c| view.read(c).appearance_scroll.bounds().center());
            cx.simulate_mouse_down(position, MouseButton::Middle, Default::default());
        }
        let caught = offset(&view, cx);
        frame(cx, 16);
        assert_eq!(offset(&view, cx), caught);
    }
}

/// The reader stops its own coast at a file edge, so the window must not add a second.
#[gpui_kit::test]
fn the_reader_glides_on_the_wheel_and_coasts_once(cx: &mut TestAppContext) {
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
    frame(cx, 8);
    let top = |cx: &mut VisualTestContext| {
        cx.update(|_, c| {
            let v = view.read(c).viewport.as_ref().unwrap().borrow();
            // The long line, which never leaves the window.
            -v.last.as_ref().unwrap().rows.last().unwrap().y
        })
    };
    let send = |cx: &mut VisualTestContext, delta| {
        cx.simulate_event(ScrollEvent {
            position: point(px(600.), px(300.)),
            delta,
            ..Default::default()
        })
    };
    let start = top(cx);
    send(cx, ScrollDelta::Lines(point(0., -3.)));
    frame(cx, 8);
    let early = top(cx) - start;
    assert!(early > 0. && early < 30., "{early}");
    for _ in 0..50 {
        frame(cx, 8);
    }
    assert!((top(cx) - start - 60.).abs() < 1.);
    #[cfg(not(target_os = "macos"))]
    {
        for dy in [-8., -8., -8., -8., 0.] {
            cx.executor().advance_clock(Duration::from_millis(8));
            send(cx, ScrollDelta::Pixels(point(px(0.), px(dy))));
        }
        cx.update(|_, c| {
            let a = view.read(c);
            assert!(a.gesture.coasting());
            assert!(!a.smooth_scroll.coasting());
        });
    }
}
