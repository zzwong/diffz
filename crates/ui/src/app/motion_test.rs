use super::rich_ownership_test::{opened, rooted_workbench};
use super::{Panel, Workbench};
use crate::{commands::Command, design::motion};
use diffz_core::domain::Motion;
use gpui_kit::{TestAppContext, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn mouse_appearance_returns_keys_to_the_diff_tree_or_home(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    let button = cx.update(|w, c| {
        view.update(c, |a, c| {
            a.install(opened("lib.rs", "fn example() {}"), vec![], c);
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        w.find("themes").bounds().center()
    });
    cx.simulate_click(button, Default::default());
    let natural = cx.update(|w, c| {
        w.render_frame(c);
        assert!(view.read(c).panel_focus.is_focused(w));
        w.click(("appearance-section", 1usize), c);
        w.render_frame(c);
        w.find(("appearance", Workbench::MOTION_START + 1))
            .bounds()
            .center()
    });
    cx.simulate_click(natural, Default::default());
    cx.simulate_keystrokes("s");
    cx.update(|_, c| {
        assert_eq!(view.read(c).settings.motion, Motion::Natural);
        assert_eq!(view.read(c).panel, Panel::Scope);
    });
    cx.simulate_keystrokes("escape");
    for home in [false, true] {
        let (opener, button) = cx.update(|w, c| {
            view.update(c, |a, c| {
                if home {
                    a.command(Command::Home, w, c);
                } else {
                    a.browser.focus.focus(w, c);
                }
            });
            w.render_frame(c);
            (w.focused(c).unwrap(), w.find("themes").bounds().center())
        });
        cx.simulate_click(button, Default::default());
        cx.update(|_, c| assert_eq!(view.read(c).panel, Panel::Themes));
        cx.simulate_keystrokes("escape");
        cx.update(|w, _| assert!(opener.is_focused(w)));
    }
}

#[gpui_kit::test]
fn motion_rows_explain_the_saved_pace_and_live_system_override(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(780.), px(520.)));
    let row = |i: usize| ("appearance", Workbench::MOTION_START + i);
    cx.update(|w, c| {
        view.update(c, |a, c| a.command(Command::Themes, w, c));
        w.render_frame(c);
        w.press("up", c);
        w.press("up", c);
        for (i, hint) in ["120 ms", "180 ms", "coasting"].into_iter().enumerate() {
            let choice = w.find(row(i));
            assert!(choice.description().is_some_and(|text| text.contains(hint)));
            assert_eq!(
                choice.bounds().size.height,
                w.find(("appearance", 0usize)).bounds().size.height
            );
        }
    });
    for reduced in [false, true, false] {
        cx.update(|_, c| c.set_reduce_motion(reduced));
        cx.update(|w, c| {
            w.render_frame(c);
            assert_eq!(w.find(row(0)).label(), Some("Snappy, in use"));
            assert_eq!(w.find(row(1)).selected(), Some(true));
            let cursor = w.find(row(1)).bounds();
            assert_eq!(
                cursor.intersect(&view.read(c).appearance_scroll.bounds()),
                cursor
            );
        });
        assert_eq!(cx.debug_bounds("motion-override").is_some(), reduced);
    }
    cx.update(|w, c| {
        w.press("down", c);
        w.press("enter", c);
        assert!(c.reduce_motion());
        view.update(c, |a, c| a.command(Command::Themes, w, c));
        w.render_frame(c);
        assert_eq!(w.find(row(2)).label(), Some("Off, in use"));
    });
    assert!(cx.debug_bounds("motion-override").is_none());
}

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
    let scroll = |cx: &mut VisualTestContext, deltas: &[f32]| {
        for &dy in deltas {
            cx.executor().advance_clock(Duration::from_millis(8));
            cx.simulate_event(ScrollEvent {
                position: point(px(600.), px(300.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            });
        }
    };
    let swipe = |cx: &mut VisualTestContext| scroll(cx, &[-10., -10., -10., 0.]);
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

    let advance = |cx: &mut VisualTestContext, ms| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.run_until_parked();
        position(cx)
    };
    cx.deactivate_window();
    cx.update(|w, c| {
        assert!(!w.is_window_active() && w.is_visible());
        assert_eq!(motion::effective(w, c), Motion::Off);
    });
    swipe(cx);
    let release = position(cx);
    let moving = advance(cx, 20);
    assert_ne!(moving, release);
    cx.update(|w, _| w.activate_window());
    let active = advance(cx, 20);
    assert_ne!(active, moving);
    cx.deactivate_window();
    let inactive = advance(cx, 20);
    assert_ne!(inactive, active);
    cx.simulate_visibility_change(gpui_kit::WindowVisibility::Hidden);
    cx.simulate_visibility_change(gpui_kit::WindowVisibility::Visible);
    assert_eq!(advance(cx, 20), inactive);

    // With no explicit lift, only the last sample's silence timer may release.
    scroll(cx, &[-10., -10., -10.]);
    let held = position(cx);
    assert_eq!(advance(cx, 35), held);
    advance(cx, 5);
    assert_ne!(advance(cx, 20), held);
    scroll(cx, &[-10., -10., -10.]);
    let interrupted = position(cx);
    cx.update(|w, c| {
        c.set_reduce_motion(true);
        w.render_frame(c);
        c.set_reduce_motion(false);
    });
    advance(cx, 40);
    assert_eq!(advance(cx, 20), interrupted);
}
