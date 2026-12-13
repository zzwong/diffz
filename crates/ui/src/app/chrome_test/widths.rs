use super::*;
use gpui_kit::{Entity, MouseButton, VisualTestContext, Window, point};

#[gpui_kit::test]
fn missed_divider_release_keeps_the_last_preview(cx: &mut TestAppContext) {
    let at = |x| point(px(x), px(300.));
    for occluded in [false, true] {
        for left in [true, false] {
            let (view, v) = rooted_workbench(cx);
            v.simulate_resize(size(px(1360.), px(900.)));
            v.update(|w, c| {
                view.update(c, selected_review);
                w.render_frame(c);
            });
            let (start, last, expected) = if left {
                (282., 350., (350., 400.))
            } else {
                (960., 1040., (282., 320.))
            };
            v.simulate_mouse_down(at(start), MouseButton::Left, Default::default());
            v.simulate_mouse_move(at(last), MouseButton::Left, Default::default());
            let widths = |a: &Workbench| (a.files_width, a.overview_width);
            v.update(|w, c| {
                w.render_frame(c);
                assert_eq!(widths(view.read(c)), expected);
                if occluded {
                    view.update(c, |a, c| a.command(Command::Palette, w, c));
                    w.render_frame(c);
                }
            });
            let release = at(if occluded { 680. } else { 1400. });
            v.simulate_mouse_up(release, MouseButton::Left, Default::default());
            v.update(|w, c| {
                assert_eq!(view.read(c).resizing_panel.as_ref().unwrap().last_x, last);
                if occluded {
                    w.press("escape", c);
                }
            });
            v.simulate_mouse_move(at(12.), None, Default::default());
            v.update(|w, c| {
                w.render_frame(c);
                let a = view.read(c);
                assert!(a.files_visible && a.resizing_panel.is_none());
                assert_eq!(widths(a), expected, "left={left}, occluded={occluded}");
            });
        }
    }
}

fn panels_with_files(
    cx: &mut TestAppContext,
    width: f32,
    files: f32,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (view, v) = rooted_workbench(cx);
    v.simulate_resize(size(px(width), px(900.)));
    v.update(|w, c| {
        view.update(c, |a, c| {
            selected_review(a, c);
            a.preferred_widths.files = files;
        });
        w.render_frame(c);
    });
    (view, v)
}

fn miss_release(
    cx: &mut TestAppContext,
    files: f32,
    start: f32,
    last: f32,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (view, v) = panels_with_files(cx, 1360., files);
    let at = |x| point(px(x), px(300.));
    v.simulate_mouse_down(at(start), MouseButton::Left, Default::default());
    v.simulate_mouse_move(at(last), MouseButton::Left, Default::default());
    v.simulate_mouse_up(at(1400.), MouseButton::Left, Default::default());
    v.update(|w, c| {
        w.render_frame(c);
        assert_eq!(view.read(c).resizing_panel.as_ref().unwrap().last_x, last);
    });
    (view, v)
}

fn floating_files(a: &Workbench, w: &mut Window, width: f32, overview: f32) -> f32 {
    let limit = width * 0.45;
    if a.rich_active() {
        return limit;
    }
    let lane = a
        .viewport
        .as_ref()
        .unwrap()
        .borrow()
        .minimum_lane_width(true, w);
    limit.min(width - overview - lane)
}

#[gpui_kit::test]
fn missed_files_release_uses_the_last_drag_sample_not_reentry(cx: &mut TestAppContext) {
    // Grab two pixels past the divider: x = 152 means a raw width of 150.
    for (last, velocity, reentry, collapse) in [
        (152., -900., 670., true),
        (24., 0., 670., true),
        (25., 0., 12., false),
        (153., -900., 12., false),
    ] {
        let (view, v) = miss_release(cx, 282., 284., last);
        v.update(|_, c| {
            view.update(c, |a, _| {
                let state = a.resizing_panel.as_mut().unwrap();
                assert_eq!(state.preview_width, 180.);
                state.velocity_x = velocity;
                state.last_sample -= std::time::Duration::from_secs(1);
            });
        });
        v.simulate_mouse_move(point(px(reentry), px(300.)), None, Default::default());
        v.update(|w, c| {
            w.render_frame(c);
            let a = view.read(c);
            assert!(a.resizing_panel.is_none());
            assert_eq!(!a.files_visible, collapse, "last x: {last}");
            if collapse {
                assert!(a.diff_focus.is_focused(w) && !a.files_peek.shown());
                assert_eq!(a.preferred_widths.files, 282.);
            } else {
                assert!(a.files_resize_focus.is_focused(w));
                assert_eq!((a.files_width, a.preferred_widths.files), (180., 180.));
            }
        });
    }
}

#[gpui_kit::test]
fn missed_release_keeps_the_fitted_preview_across_resize(cx: &mut TestAppContext) {
    for (files, start, last, preview, temporary, fitted) in [
        (405., 960., 970., (405., 390.), 1100., (405., 363.)),
        (500., 500., 540., (540., 400.), 900., (405., 400.)),
        // Widening must not turn a drag past the limit into a larger preview.
        (282., 282., 710., (612., 400.), 1600., (612., 400.)),
    ] {
        let (view, v) = miss_release(cx, files, start, last);
        let widths = |a: &Workbench| (a.files_width, a.overview_width);
        let fitted = v.update(|w, c| {
            let a = view.read(c);
            assert_eq!(widths(a), preview);
            if temporary == 900. {
                (floating_files(a, w, temporary, fitted.1), fitted.1)
            } else {
                fitted
            }
        });
        v.simulate_resize(size(px(temporary), px(620.)));
        v.update(|w, c| {
            w.render_frame(c);
            assert_eq!(widths(view.read(c)), fitted);
        });
        v.simulate_mouse_move(point(px(430.), px(450.)), None, Default::default());
        v.update(|w, c| {
            w.render_frame(c);
            let a = view.read(c);
            assert!(a.resizing_panel.is_none());
            assert_eq!(widths(a), fitted);
            let saved = a.preferred_widths;
            assert_eq!((saved.files, saved.overview), preview);
        });
        v.simulate_resize(size(px(1360.), px(900.)));
        v.update(|w, c| {
            w.render_frame(c);
            assert_eq!(widths(view.read(c)), preview);
        });
    }
}

#[gpui_kit::test]
fn arrow_after_missed_release_steps_from_the_preview_without_rollback(cx: &mut TestAppContext) {
    for (start, last, key, first, second) in [
        (282., 360., "right", (376., 400.), (392., 400.)),
        (960., 1040., "left", (282., 336.), (282., 352.)),
        // An ineffective step must still finish the drag and keep its fitted width.
        (282., 710., "right", (612., 400.), (612., 400.)),
        (960., 650., "left", (282., 612.), (282., 612.)),
    ] {
        let (view, v) = miss_release(cx, 282., start, last);
        let check = |w: &Window, a: &Workbench, expected| {
            let focus = if key == "right" {
                &a.files_resize_focus
            } else {
                &a.overview_resize_focus
            };
            assert!(focus.is_focused(w));
            assert_eq!((a.files_width, a.overview_width), expected);
            let saved = a.preferred_widths;
            assert_eq!((saved.files, saved.overview), expected);
            assert!(a.resizing_panel.is_none());
        };
        v.update(|w, c| {
            w.press(key, c);
            check(w, view.read(c), first);
        });
        v.simulate_mouse_move(point(px(430.), px(450.)), None, Default::default());
        v.update(|w, c| {
            w.render_frame(c);
            check(w, view.read(c), first);
            w.press(key, c);
            check(w, view.read(c), second);
        });
    }
}

#[gpui_kit::test]
fn clamped_divider_arrows_keep_both_preferences(cx: &mut TestAppContext) {
    clamped_arrows(cx, true);
    clamped_arrows(cx, false);
}

fn clamped_arrows(cx: &mut TestAppContext, rich: bool) {
    let (view, v) = rooted_workbench(cx);
    let at = |x| point(px(x), px(300.));
    v.simulate_resize(size(px(1600.), px(900.)));
    let narrow = v.update(|w, c| {
        view.update(c, if rich { rich_review } else { selected_review });
        w.render_frame(c);
        w.drag(at(282.), at(600.), c);
        w.drag(at(1200.), at(1100.), c);
        floating_files(view.read(c), w, 800., 360.)
    });
    for (width, files, overview) in [
        (800., narrow, 360.),
        (1600., 600., 500.),
        (1100., 488., 280.),
        (1600., 600., 500.),
    ] {
        v.simulate_resize(size(px(width), px(620.)));
        v.update(|w, c| {
            w.render_frame(c);
            let a = view.read(c);
            assert_eq!((a.files_width, a.overview_width), (files, overview));
            if width == 1600. {
                return;
            }
            for (x, key, focus) in [
                (files, "right", a.files_resize_focus.clone()),
                (width - overview, "left", a.overview_resize_focus.clone()),
            ] {
                w.drag(at(x), at(x), c);
                assert!(focus.is_focused(w));
                w.press(key, c);
                let a = view.read(c);
                assert_eq!((a.files_width, a.overview_width), (files, overview));
            }
        });
    }
}

#[gpui_kit::test]
fn arrows_at_fractional_limits_keep_the_preferred_widths(cx: &mut TestAppContext) {
    fractional_limit(cx, Some("right"), false);
    fractional_limit(cx, Some("left"), false);
}

#[gpui_kit::test]
fn drags_at_fractional_limits_keep_the_preferred_widths(cx: &mut TestAppContext) {
    fractional_limit(cx, None, false);
}

#[gpui_kit::test]
fn missed_releases_at_fractional_limits_keep_the_preferred_widths(cx: &mut TestAppContext) {
    fractional_limit(cx, None, true);
}

fn fractional_limit(cx: &mut TestAppContext, arrow: Option<&str>, missed: bool) {
    let at = |x| point(px(x), px(310.));
    for width in [1115., 1116.] {
        for left in [false, true] {
            let (view, v) = panels_with_files(cx, 1360., 282.);
            v.update(|w, c| w.drag(at(282.), at(600.), c));
            v.simulate_resize(size(px(width), px(900.)));
            let (files, overview) = v.update(|w, c| {
                w.render_frame(c);
                let a = view.read(c);
                assert_eq!(a.files_width, width * 0.45);
                (a.files_width, a.overview_width)
            });
            let (start, end) = if left {
                (502., 550.)
            } else {
                (width - overview, 800.)
            };
            if let Some(key) = arrow {
                v.update(|w, c| {
                    if !left {
                        w.drag(at(start), at(start), c);
                    }
                    w.press(key, c);
                });
            } else {
                v.simulate_mouse_down(at(start), MouseButton::Left, Default::default());
                v.simulate_mouse_move(at(end), MouseButton::Left, Default::default());
                v.simulate_mouse_up(
                    at(if missed { 1400. } else { end }),
                    MouseButton::Left,
                    Default::default(),
                );
                if missed {
                    v.simulate_mouse_move(at(430.), None, Default::default());
                }
            }
            let expected = match (left, arrow) {
                (true, Some("left")) => (files - 16., 400.),
                (false, Some("right")) => (600., 280.),
                _ => (600., 400.),
            };
            v.update(|w, c| {
                w.render_frame(c);
                let a = view.read(c);
                assert!(a.resizing_panel.is_none());
                let saved = a.preferred_widths;
                assert_eq!(
                    (saved.files, saved.overview),
                    expected,
                    "{width}, left={left}"
                );
                if expected == (600., 400.) {
                    assert_eq!((a.files_width, a.overview_width), (files, overview));
                }
            });
            v.simulate_resize(size(px(1360.), px(900.)));
            v.update(|w, c| {
                w.render_frame(c);
                let a = view.read(c);
                assert_eq!((a.files_width, a.overview_width), expected);
            });
        }
    }
}

#[gpui_kit::test]
fn resizing_while_held_previews_the_same_layout_as_release(cx: &mut TestAppContext) {
    let at = |x| point(px(x), px(310.));
    for (window, files, start, end, resized, saved) in [
        // Narrowing the window can constrain both docked panels at once.
        (1360., 282., 282., 540., 1100., 540.),
        // A clamped drag that never moved the divider still has a wider preference.
        (1115., 600., 502., 550., 1360., 600.),
        // A real change can be smaller than one painted pixel.
        (1116., 600., 502., 501.875, 1360., 1116. * 0.45 - 0.125),
    ] {
        let (view, v) = panels_with_files(cx, window, files);
        v.simulate_mouse_down(at(start), MouseButton::Left, Default::default());
        v.simulate_mouse_move(at(end), MouseButton::Left, Default::default());
        v.simulate_resize(size(px(resized), px(900.)));
        let widths = |a: &Workbench| (a.files_width, a.overview_width);
        let preview = v.update(|w, c| {
            w.render_frame(c);
            widths(view.read(c))
        });
        v.simulate_mouse_up(at(end), MouseButton::Left, Default::default());
        v.update(|w, c| {
            w.render_frame(c);
            let a = view.read(c);
            assert_eq!(widths(a), preview);
            assert_eq!(a.preferred_widths.files, saved);
        });
    }
}

#[gpui_kit::test]
fn files_release_after_resize_matches_the_last_move(cx: &mut TestAppContext) {
    release_after_resize(cx, 282., 550., 560.);
}

#[gpui_kit::test]
fn context_release_after_resize_matches_the_last_move(cx: &mut TestAppContext) {
    release_after_resize(cx, 500., 350., 340.);
}

fn release_after_resize(cx: &mut TestAppContext, start: f32, last: f32, next: f32) {
    let at = |x| point(px(x), px(310.));
    for (motion, release, expected) in [
        (Some(next), next, 560.),
        (None, next, 560.),
        (None, last, 405.),
        (Some(last), last, 405.),
    ] {
        let (view, v) = rooted_workbench(cx);
        v.simulate_resize(size(px(900.), px(620.)));
        v.update(|w, c| {
            // The Files drag needs room for a 405 px preview beside a 400 px inspector.
            let files = start < last;
            view.update(c, if files { rich_review } else { selected_review });
            w.render_frame(c);
        });
        v.simulate_mouse_down(at(start), MouseButton::Left, Default::default());
        v.simulate_mouse_move(at(last), MouseButton::Left, Default::default());
        let check = |a: &Workbench, width| {
            let actual = if start < last {
                a.files_width
            } else {
                a.overview_width
            };
            assert_eq!(actual, width, "motion={motion:?}, release={release}");
        };
        v.update(|w, c| {
            w.render_frame(c);
            check(view.read(c), 405.);
        });
        v.simulate_resize(size(px(1360.), px(900.)));
        v.update(|w, c| {
            w.render_frame(c);
            check(view.read(c), 405.);
        });
        if let Some(x) = motion {
            v.simulate_mouse_move(at(x), MouseButton::Left, Default::default());
            v.update(|w, c| {
                w.render_frame(c);
                check(view.read(c), expected);
            });
        }
        v.simulate_mouse_up(at(release), MouseButton::Left, Default::default());
        v.update(|w, c| {
            w.render_frame(c);
            let a = view.read(c);
            check(a, expected);
            assert!(a.resizing_panel.is_none());
            assert_eq!(
                (a.files_width, a.overview_width),
                (a.preferred_widths.files, a.preferred_widths.overview)
            );
        });
    }
}

#[gpui_kit::test]
fn a_missed_click_and_a_deliberate_collapse_keep_the_files_preference(cx: &mut TestAppContext) {
    let (view, v) = rooted_workbench(cx);
    let at = |x| point(px(x), px(300.));
    v.simulate_resize(size(px(800.), px(620.)));
    v.update(|w, c| {
        view.update(c, |a, c| {
            rich_review(a, c);
            a.preferred_widths.files = 600.;
        });
        w.render_frame(c);
    });
    v.simulate_mouse_down(at(360.), MouseButton::Left, Default::default());
    v.simulate_mouse_move(at(12.), None, Default::default());
    v.update(|w, c| {
        w.render_frame(c);
        let a = view.read(c);
        assert!(a.files_visible && a.resizing_panel.is_none());
        assert_eq!(a.preferred_widths.files, 600.);
        w.drag(at(360.), at(12.), c);
        let a = view.read(c);
        assert!(!a.files_visible && a.diff_focus.is_focused(w));
        assert_eq!(a.preferred_widths.files, 600.);
    });
}

#[gpui_kit::test]
fn panel_widths_return_after_resize_and_only_a_deliberate_adjustment_replaces_them(
    cx: &mut TestAppContext,
) {
    restored_widths(cx, true);
    restored_widths(cx, false);
}

fn restored_widths(cx: &mut TestAppContext, rich: bool) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1600.), px(900.)));
    let at = |x| point(px(x), px(300.));
    let narrow = cx.update(|w, c| {
        view.update(c, if rich { rich_review } else { selected_review });
        w.render_frame(c);
        w.drag(at(282.), at(600.), c);
        assert!(view.read(c).files_resize_focus.is_focused(w));
        floating_files(view.read(c), w, 800., 360.)
    });
    for (width, expected) in [
        (1600., (600., 400.)),
        (800., (narrow, 360.)),
        (1600., (600., 400.)),
        (800., (narrow, 360.)),
    ] {
        cx.simulate_resize(size(px(width), px(620.)));
        cx.update(|w, c| {
            w.render_frame(c);
            let app = view.read(c);
            assert_eq!(
                (app.files_width, app.overview_width),
                expected,
                "window {width}"
            );
            assert!(app.files_resize_focus.is_focused(w));
        });
    }
    cx.update(|w, c| {
        w.press("left", c);
        w.drag(at(440.), at(480.), c);
        let app = view.read(c);
        assert!(app.overview_resize_focus.is_focused(w));
        assert!(
            app.resizing_panel.is_none(),
            "last x: {:?}",
            app.resizing_panel.as_ref().map(|s| s.last_x)
        );
        assert_eq!(app.overview_width, 320.);
    });
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.update(|w, c| {
        w.render_frame(c);
        let app = view.read(c);
        assert_eq!((app.files_width, app.overview_width), (narrow - 16., 320.));
        assert!(app.overview_resize_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn panel_widths_recompute_both_sides_when_docking_hiding_and_peeking(cx: &mut TestAppContext) {
    recompute_widths(cx, true);
    recompute_widths(cx, false);
}

fn recompute_widths(cx: &mut TestAppContext, rich: bool) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1600.), px(900.)));
    let floating = cx.update(|w, c| {
        view.update(c, if rich { rich_review } else { selected_review });
        w.render_frame(c);
        w.drag(point(px(282.), px(300.)), point(px(600.), px(300.)), c);
        floating_files(view.read(c), w, 1099., 400.)
    });
    for (width, files, inspector, expected) in [
        (1100., true, true, (488., 280.)),
        (1100., false, true, (368., 400.)),
        (1100., true, false, (495., 400.)),
        (1099., true, true, (floating, 400.)),
        (1100., true, true, (488., 280.)),
        (1600., true, true, (600., 400.)),
    ] {
        cx.simulate_resize(size(px(width), px(620.)));
        cx.update(|w, c| {
            view.update(c, |a, c| {
                a.files_visible = files;
                a.inspector_visible = inspector;
                a.files_peek.hover_button(!files, files);
                c.notify();
            });
            w.render_frame(c);
            let a = view.read(c);
            assert!(
                (a.files_width - expected.0).abs() < 0.01 && a.overview_width == expected.1,
                "{width}: {}, {}",
                a.files_width,
                a.overview_width
            );
        });
    }
}
