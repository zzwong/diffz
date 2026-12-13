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

fn miss_release(
    cx: &mut TestAppContext,
    files: f32,
    start: f32,
    last: f32,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (view, v) = rooted_workbench(cx);
    let at = |x| point(px(x), px(300.));
    v.simulate_resize(size(px(1360.), px(900.)));
    v.update(|w, c| {
        view.update(c, |a, c| {
            selected_review(a, c);
            a.preferred_widths.files = files;
        });
        w.render_frame(c);
    });
    v.simulate_mouse_down(at(start), MouseButton::Left, Default::default());
    v.simulate_mouse_move(at(last), MouseButton::Left, Default::default());
    v.simulate_mouse_up(at(1400.), MouseButton::Left, Default::default());
    v.update(|w, c| {
        w.render_frame(c);
        assert_eq!(view.read(c).resizing_panel.as_ref().unwrap().last_x, last);
    });
    (view, v)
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
        v.update(|_, c| assert_eq!(widths(view.read(c)), preview));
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
    let (view, v) = rooted_workbench(cx);
    let at = |x| point(px(x), px(300.));
    v.simulate_resize(size(px(1600.), px(900.)));
    v.update(|w, c| {
        view.update(c, selected_review);
        w.render_frame(c);
        w.drag(at(282.), at(600.), c);
        w.drag(at(1200.), at(1100.), c);
    });
    for (width, files, overview) in [
        (800., 360., 360.),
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
fn a_missed_click_and_a_deliberate_collapse_keep_the_files_preference(cx: &mut TestAppContext) {
    let (view, v) = rooted_workbench(cx);
    let at = |x| point(px(x), px(300.));
    v.simulate_resize(size(px(800.), px(620.)));
    v.update(|w, c| {
        view.update(c, |a, c| {
            selected_review(a, c);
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
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1600.), px(900.)));
    let at = |x| point(px(x), px(300.));
    cx.update(|w, c| {
        view.update(c, selected_review);
        w.render_frame(c);
        w.drag(at(282.), at(600.), c);
        assert!(view.read(c).files_resize_focus.is_focused(w));
    });
    for (width, expected) in [
        (1600., (600., 400.)),
        (800., (360., 360.)),
        (1600., (600., 400.)),
        (800., (360., 360.)),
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
        assert_eq!((app.files_width, app.overview_width), (344., 320.));
        assert!(app.overview_resize_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn panel_widths_recompute_both_sides_when_docking_hiding_and_peeking(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.update(|w, c| {
        view.update(c, selected_review);
        w.render_frame(c);
        w.drag(point(px(282.), px(300.)), point(px(600.), px(300.)), c);
    });
    for (width, files, inspector, expected) in [
        (1100., true, true, (488., 280.)),
        (1100., false, true, (368., 400.)),
        (1100., true, false, (495., 400.)),
        (1099., true, true, (494.55, 400.)),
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
