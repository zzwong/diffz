use super::*;
use crate::app::context_panel_test::refresh;

fn wrapped(thread: bool) -> Opened {
    let mut opened = review();
    let patch = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,40 +1,40 @@\n {}\n{}-old\n+new\n{}",
        "long line ".repeat(30),
        " short\n".repeat(8),
        " tail\n".repeat(30)
    );
    let mut snapshot = Snapshot::new(
        "Wrapped".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    );
    if thread {
        let mut root = opened.snapshot.comments.remove(0);
        root.line = Some(10);
        snapshot.comments.push(root);
    }
    opened.snapshot = snapshot;
    opened
}

fn select_ten(cx: &mut TestAppContext, wide: bool) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    let (width, height) = if wide { (1360., 900.) } else { (900., 620.) };
    cx.simulate_resize(size(px(width), px(height)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.files_visible = true;
            a.preferred_widths.files = 282.;
            a.inspector_visible = true;
            a.preferred_widths.overview = 400.;
            a.settings.wrap = Some(true);
            a.install(wrapped(false), vec![], c);
            a.annotate_cancel.cancel();
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        w.press("ctrl-home", c);
        for _ in 0..9 {
            w.press("down", c);
        }
        assert!(
            !app.read(c)
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .has_markers()
        );
    });
    (app, cx)
}

#[derive(Debug, PartialEq)]
struct Geometry {
    pane: Bounds<Pixels>,
    opener: Bounds<Pixels>,
    rows: Vec<(usize, f32, f32)>,
}

fn geometry(app: &Entity<Workbench>, cx: &mut VisualTestContext) -> Geometry {
    cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        let v = a.viewport.as_ref().unwrap().borrow();
        let p = &v.selection.as_ref().unwrap().end;
        assert_eq!((p.side, p.line), (Side::Right, 10));
        let frame = v.last.as_ref().unwrap();
        let row = v
            .source_row_bounds(frame, p)
            .expect("the opening line is still on screen");
        assert_eq!(row.intersect(&frame.bounds), row);
        Geometry {
            pane: frame.bounds,
            opener: row,
            rows: frame
                .rows
                .iter()
                .map(|r| (r.index, r.y, r.row.height))
                .collect(),
        }
    })
}

#[gpui_kit::test]
fn marker_first_draft_and_last_discard_keep_the_editor_and_wraps_in_place(cx: &mut TestAppContext) {
    let (app, cx) = select_ten(cx, false);
    cx.simulate_keystrokes("c");
    let before = geometry(&app, cx);
    let form = cx.debug_bounds("line-comment").unwrap();
    cx.simulate_keystrokes("x");
    assert_eq!(geometry(&app, cx), before);
    assert_eq!(cx.debug_bounds("line-comment").unwrap(), form);
    cx.simulate_keystrokes("escape");
    assert_eq!(geometry(&app, cx), before);
    cx.simulate_keystrokes("enter");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            assert_eq!(a.panel, Panel::Line);
            let draft = a.active.as_ref().unwrap().drafts[0].clone();
            assert_eq!(a.selected_draft.as_ref(), Some(&draft.id));
            assert_eq!(draft.body, "x");
            a.command(Command::Cancel, w, c);
            a.finish_discard(&draft, Ok(()));
            assert!(!a.viewport.as_ref().unwrap().borrow().has_markers());
        });
    });
    assert_eq!(geometry(&app, cx), before);
}

#[gpui_kit::test]
fn marker_first_thread_on_unchanged_refresh_opens_on_first_enter(cx: &mut TestAppContext) {
    let (app, cx) = select_ten(cx, false);
    let before = geometry(&app, cx);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    cx.run_until_parked();
    refresh(&app, wrapped(true), cx);
    assert_eq!(geometry(&app, cx), before);
    cx.simulate_keystrokes("enter");
    cx.update(|_, c| assert_eq!(app.read(c).composer.reading_threads, [1]));
    cx.simulate_keystrokes("escape");
    refresh(&app, wrapped(false), cx);
    assert_eq!(geometry(&app, cx), before);
}

#[gpui_kit::test]
fn marker_delayed_reports_do_not_rewrap_or_reverse_scrolling(cx: &mut TestAppContext) {
    let (app, cx) = select_ten(cx, false);
    let before = geometry(&app, cx);
    for show in [true, false] {
        cx.update(|_, c| {
            app.update(c, |a, c| {
                a.annotator_results = if show {
                    vec![finding(Side::Right, 10, 10, Severity::Note)]
                } else {
                    vec![]
                };
                a.merge_annotations();
                c.notify();
            })
        });
        assert_eq!(geometry(&app, cx), before);
    }
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.viewport.as_ref().unwrap().borrow_mut().scroll(0., 650.);
            c.notify();
        });
        w.render_frame(c);
        app.update(c, |a, c| {
            a.annotator_results = vec![finding(Side::Right, 10, 10, Severity::Note)];
            a.merge_annotations();
            c.notify();
        });
        w.render_frame(c);
        assert!(
            !app.read(c)
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .marker_visible()
        );
        w.press("enter", c);
        assert_eq!(
            app.read(c).marker_panel.as_ref().unwrap().choices[0],
            Target::Report(0)
        );
        assert!(
            app.read(c)
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .marker_visible()
        );
        w.press("enter", c);
        assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, Some(0));
        w.press("escape", c);
        assert!(app.read(c).diff_focus.is_focused(w));
        assert!(
            app.read(c)
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .marker_visible()
        );
    });
}

#[gpui_kit::test]
fn marker_resize_keeps_a_visible_opener_before_the_first_character(cx: &mut TestAppContext) {
    let (app, cx) = select_ten(cx, true);
    geometry(&app, cx);
    cx.simulate_keystrokes("c");
    cx.simulate_resize(size(px(900.), px(620.)));
    geometry(&app, cx);
    cx.simulate_keystrokes("x");
    for (width, height) in [(1360., 900.), (780., 520.)] {
        cx.simulate_resize(size(px(width), px(height)));
        geometry(&app, cx);
    }
    cx.simulate_keystrokes("escape");
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.diff_focus.is_focused(w));
        let v = a.viewport.as_ref().unwrap().borrow();
        assert!(v.marker_visible());
        assert!(v.last.as_ref().unwrap().bounds.size.width <= a.diff_pane_width(w));
    });
}

#[gpui_kit::test]
fn inline_focus_returns_to_the_reader_after_scrolling(cx: &mut TestAppContext) {
    let (app, cx) = select_ten(cx, true);
    cx.simulate_resize(size(px(1360.), px(500.)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(wrapped(true), vec![], c);
            a.annotate_cancel.cancel();
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        w.press("tab", c);
        w.render_frame(c);
        let a = app.read(c);
        assert!(!a.diff_focus.is_focused(w));
        assert!(a.diff_focus.contains_focused(w, c));
        a.viewport.as_ref().unwrap().borrow_mut().scroll(0., 1000.);
        w.render_frame(c);
        assert!(app.read(c).diff_focus.is_focused(w));
        w.press("m", c);
        w.render_frame(c);
        assert!(
            app.read(c)
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .marker_visible()
        );
    });
}

#[gpui_kit::test]
fn inline_cards_leave_the_horizontal_scrollbar_clickable(cx: &mut TestAppContext) {
    let (app, cx) = select_ten(cx, true);
    let mut review = wrapped(true);
    review.snapshot.comments[0].line = Some(37);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.settings.wrap = Some(false);
            a.install(review, vec![], c);
            a.annotate_cancel.cancel();
            let mut v = a.viewport.as_ref().unwrap().borrow_mut();
            v.scrollbars_visible = true;
            v.jump_edge(false);
        });
        w.render_frame(c);
    });
    let track = cx.update(|w, c| {
        let view = app.read(c).viewport.as_ref().unwrap().clone();
        view.borrow_mut().jump_edge(true);
        w.render_frame(c);
        let mut v = view.borrow_mut();
        let frame = v.last.clone().unwrap();
        let track = frame.horizontal_track.center();
        let card = v
            .inline_reviews(&frame, &[])
            .pop()
            .expect("card near bottom");
        v.scroll(0., f32::from(card.bounds.center().y - track.y));
        drop(v);
        w.render_frame(c);
        let mut v = view.borrow_mut();
        let frame = v.last.clone().unwrap();
        let card = v.inline_reviews(&frame, &[]).pop().unwrap();
        assert!(card.bounds.contains(&track));
        assert!(!v.review_clip(&frame).contains(&track));
        assert!(v.hit_horizontal_scrollbar(track).is_some());
        track
    });
    cx.simulate_click(track, Default::default());
    cx.update(|_, c| assert!(app.read(c).viewport.as_ref().unwrap().borrow().horizontal > 0.));
}

#[gpui_kit::test]
fn inline_findings_count_towards_the_first_jump_to_the_end(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let mut review = review();
    let patch = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,200 +1,200 @@\n-old\n+new\n{}",
        " short\n".repeat(199)
    );
    review.snapshot = Snapshot::new(
        "Long review".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    );
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(review, vec![], c);
            a.annotate_cancel.cancel();
            a.annotator_results = (5..200)
                .step_by(5)
                .map(|line| finding(Side::Right, line, line, Severity::Note))
                .collect();
            a.merge_annotations();
        });
        w.render_frame(c);
        let a = app.read(c);
        let mut v = a.viewport.as_ref().unwrap().borrow_mut();
        let mut bounds = v.last.as_ref().unwrap().bounds;
        bounds.size.width = px(500.);
        v.frame(bounds, w);
        v.jump_fraction(1.);
        let frame = v.frame(bounds, w);
        assert_eq!(frame.rows.last().unwrap().index + 1, v.rows.len());
        let cards = v.inline_reviews(&frame, &a.annotations);
        assert!(cards.iter().any(|card| card.title.contains("Check 195")));
    });
}
