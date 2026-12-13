use super::*;
use gpui_kit::point;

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
