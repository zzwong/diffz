use super::rich_ownership_test::{opened, rooted_workbench};
use gpui_kit::{TestAppContext, px, size, test::TestWindowExt};
use std::time::Duration;

#[gpui_kit::test]
fn a_status_floats_over_the_diff_without_moving_it(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.install(opened("a.rs", "new"), vec![], cx);
            a.showing_home = false;
            a.status.clear();
        });
        w.render_frame(cx);
        w.render_frame(cx);
    });
    let progress = cx.debug_bounds("review-progress").unwrap();
    assert!(cx.debug_bounds("reader-status").is_none());

    let show = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|w, cx| {
            app.update(cx, |a, cx| {
                a.reader_status("Keep pulling for the next file".into());
                cx.notify();
            });
            w.render_frame(cx);
        });
    };
    show(cx);
    assert!(cx.debug_bounds("reader-status").is_some());
    assert_eq!(cx.debug_bounds("review-progress").unwrap(), progress);

    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert!(app.read_with(cx, |a, _| a.status_message().is_none()));

    // Pulling again shows the same words again.
    show(cx);
    assert!(app.read_with(cx, |a, _| a.status_message().is_some()));

    // A message that is not about navigation stays longer.
    cx.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.status = "Could not reach the host.".into();
            cx.notify();
        });
        w.render_frame(cx);
    });
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert!(app.read_with(cx, |a, _| a.status_message().is_some()));
}
