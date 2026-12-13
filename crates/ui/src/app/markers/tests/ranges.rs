use super::interaction::{press, release, saved};
use super::*;
use Side::{Left, Right};
use gpui_kit::{KeyDownEvent, Keystroke};

fn long_review(thread: bool) -> Opened {
    let mut opened = review();
    let patch = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1,100 @@\n first\n{}",
        "+value\n".repeat(99)
    );
    let mut snapshot = Snapshot::new(
        "Long review".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    );
    if thread {
        let mut root = opened.snapshot.comments.remove(0);
        root.start_line = Some(20);
        root.start_side = Some(Right);
        root.line = Some(30);
        snapshot.comments.push(root);
    }
    opened.snapshot = snapshot;
    opened
}

fn install(
    app: &Entity<Workbench>,
    cx: &mut VisualTestContext,
    opened: Opened,
    reports: Vec<Annotation>,
) {
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened, vec![], c);
            a.annotate_cancel.cancel();
            a.annotator_results = reports;
            a.merge_annotations();
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
    });
}

#[gpui_kit::test]
fn marker_range_stops_once_in_each_direction_and_joins_other_endpoints(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let report = finding(Right, 10, 80, Severity::Info);
    install(&app, cx, long_review(false), vec![report.clone()]);
    cx.update(|w, c| {
        for key in ["m", "m", "shift-m", "shift-m"] {
            w.press(key, c);
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            assert_eq!(v.selection.as_ref().unwrap().end.line, 80);
            assert_eq!(v.marker_targets(), [Target::Report(0)]);
            assert_eq!(v.last.as_ref().unwrap().markers.len(), 1);
        }
    });
    install(
        &app,
        cx,
        long_review(true),
        vec![report, finding(Right, 15, 30, Severity::Warning)],
    );
    cx.update(|w, c| {
        for (key, line) in [("m", 30), ("m", 80), ("shift-m", 30), ("shift-m", 80)] {
            w.press(key, c);
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            assert_eq!(v.selection.as_ref().unwrap().end.line, line);
            if line == 30 {
                assert_eq!(
                    v.marker_targets(),
                    [Target::Thread(1), Target::Report(0), Target::Report(1)]
                );
                assert!(
                    v.marker_label()
                        .unwrap()
                        .contains("3 items · 1 conversation, 2 findings, Warning")
                );
            } else {
                assert_eq!(v.marker_targets(), [Target::Report(0)]);
            }
        }
    });
}

#[gpui_kit::test]
fn marker_information_names_the_report_and_the_stop(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let report = finding(Right, 10, 80, Severity::Info);
    install(&app, cx, long_review(false), vec![report.clone()]);
    cx.update(|w, c| {
        w.press("m", c);
        assert!(app.read(c).status.contains("1 finding, Information."));
        assert!(report_detail(&report).contains(" · Information · "));
    });
}

#[gpui_kit::test]
fn marker_range_plus_opens_a_draft_even_inside_a_conversation(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for thread in [false, true] {
        install(
            &app,
            cx,
            long_review(thread),
            vec![finding(Right, 10, 80, Severity::Info)],
        );

        let plus = cx.update(|w, c| {
            let view = app.read(c).viewport.as_ref().unwrap().clone();
            view.borrow_mut().scroll(0., 390.);
            w.render_frame(c);
            let v = view.borrow();
            let f = v.last.as_ref().unwrap();
            let row = f
                .rows
                .iter()
                .find(|r| r.row.cells.iter().any(|cell| cell.cell.number == 25))
                .unwrap();
            let cell = &row.row.cells[0];
            f.bounds.origin + point(px(cell.x + cell.gutter - 14.), px(row.y + 10.))
        });
        cx.simulate_click(plus, Default::default());
        cx.update(|w, c| {
            let a = app.read(c);
            assert_eq!(a.panel, Panel::Line);
            assert!(a.composer.reading_threads.is_empty());
            assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
            let s = a.line_context.as_ref().unwrap();
            assert_eq!((s.start.side, s.start.line, s.end.line), (Right, 25, 25));
            w.press("escape", c);
        });
    }
}

#[gpui_kit::test]
fn marker_range_plus_follows_the_split_lane_and_wrapped_fragment(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let mut opened = review();
    opened.snapshot.comments.clear();
    install(
        &app,
        cx,
        opened,
        vec![
            finding(Left, 11, 12, Severity::Note),
            finding(Right, 21, 23, Severity::Info),
        ],
    );
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.command(Command::Split, w, c);
            a.command(Command::Wrap, w, c);
        });
        w.render_frame(c);
    });
    for (side, line, offset) in [(Left, 11, 10.), (Right, 21, 32.)] {
        let plus = cx.update(|_, c| {
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            assert!(v.split && v.wrap);
            let f = v.last.as_ref().unwrap();
            let (row, cell) = f
                .rows
                .iter()
                .find_map(|row| {
                    let cell = row
                        .row
                        .cells
                        .iter()
                        .find(|cell| cell.side == side && cell.cell.number == line)?;
                    Some((row, cell))
                })
                .unwrap();
            f.bounds.origin + point(px(cell.x + cell.gutter - 14.), px(row.y + offset))
        });
        cx.simulate_click(plus, Default::default());
        cx.update(|w, c| {
            let a = app.read(c);
            let end = &a.line_context.as_ref().unwrap().end;
            assert_eq!((end.side, end.line), (side, line));
            assert_eq!(end.byte_column > 0, side == Right);
            assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
            w.press("escape", c);
        });
    }
}

#[gpui_kit::test]
fn marker_range_escape_preserves_visible_scroll_and_reveals_a_hidden_opener(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx);
    install(&app, cx, long_review(true), vec![]);
    cx.update(|w, c| {
        let view = app.read(c).viewport.as_ref().unwrap().clone();
        w.press("m", c);
        view.borrow_mut().scroll(0., -183.);
        w.render_frame(c);
        for _ in 0..5 {
            w.press("shift-up", c);
        }
        let position = || {
            let v = view.borrow();
            let f = v.last.as_ref().unwrap();
            let first = &f.rows[0];
            let s = v.selection.as_ref().unwrap();
            assert_eq!((s.start.line, s.end.line), (30, 25));
            let visible = v
                .source_row_bounds(f, &s.end)
                .is_some_and(|row| row.intersect(&f.bounds) == row);
            ((first.index, first.y), visible)
        };
        let before = position();
        let ((first_row, _), visible) = before;
        assert!(visible && first_row > 0);
        w.press("enter", c);
        assert_eq!(app.read(c).composer.reading_threads, [1]);
        assert_eq!(position(), before);
        w.press("escape", c);
        assert_eq!(position(), before);
        assert!(app.read(c).diff_focus.is_focused(w));
        w.press("enter", c);
        view.borrow_mut().scroll(0., 800.);
        w.render_frame(c);
        let hidden = position();
        assert!(!hidden.1);
        w.press("escape", c);
        let after = position();
        assert!(after.1);
        assert_ne!(hidden.0, after.0);
        assert!(app.read(c).diff_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn marker_range_single_report_offers_a_comment_on_each_joined_side(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for (index, side, line) in [(1usize, Left, 12), (2, Right, 23)] {
        let mut opened = review();
        opened.snapshot.comments.clear();
        install(
            &app,
            cx,
            opened,
            vec![finding(Left, 11, 12, Severity::Info)],
        );
        let hit = cx.update(|w, c| {
            w.press("m", c);
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            let hit = v
                .last
                .as_ref()
                .unwrap()
                .markers
                .iter()
                .find(|h| h.selected)
                .unwrap();
            assert_eq!(hit.marker.count, 1);
            hit.bounds.center()
        });
        cx.simulate_click(hit, Default::default());
        let target = cx.update(|w, c| {
            let a = app.read(c);
            let menu = a.marker_panel.as_ref().unwrap();
            assert_eq!(menu.report, None);
            assert_eq!(
                a.marker_name(&menu.choices[index]),
                Some(("New Comment…".into(), side.span(line, line)))
            );
            w.find(("marker-choice", index)).bounds().center()
        });
        cx.simulate_click(target, Default::default());
        cx.update(|w, c| {
            let a = app.read(c);
            assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
            let s = a.line_context.as_ref().unwrap();
            assert_eq!((s.start.side, s.start.line, s.end.line), (side, line, line));
            w.press("escape", c);
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            let p = &v.selection.as_ref().unwrap().end;
            assert_eq!((p.side, p.line), (side, line));
        });
    }
}

#[gpui_kit::test]
fn marker_new_comment_keys_do_not_resume_or_edit_an_existing_draft(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for key in ["space", "enter"] {
        let mut opened = review();
        saved(&mut opened, 21);
        opened.drafts[0].start_line = 21;
        cx.update(|w, c| {
            app.update(c, |a, c| {
                a.install(opened, vec![], c);
                a.diff_focus.focus(w, c);
            });
            w.press("m", c);
            app.update(c, |a, c| {
                assert!(a.open_marker(w, c));
                for button in ["end", key] {
                    a.handle_keys(
                        &KeyDownEvent {
                            keystroke: Keystroke::parse(button).unwrap(),
                            is_held: false,
                            prefer_character_input: false,
                        },
                        w,
                        c,
                    );
                }
            });
            w.render_frame(c);
            assert!(press(w, c, key, true));
            let a = app.read(c);
            assert_eq!(a.panel, Panel::Line);
            assert!(a.selected_draft.is_none() && a.composer.reading_threads.is_empty());
            assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
            assert!(a.composer.draft_input.read(c).value().is_empty());
            assert_eq!(a.active.as_ref().unwrap().drafts.len(), 1);
            // The same physical press can outlive the editor and its list.
            w.press("escape", c);
            app.update(c, |a, c| assert!(a.open_marker(w, c)));
            w.render_frame(c);
            assert!(press(w, c, key, true));
            assert_eq!(app.read(c).panel, Panel::Markers);
            release(w, c, key);
            w.press("end", c);
            w.press(key, c);
        });
        cx.simulate_keystrokes("x escape");
        cx.update(|w, c| {
            let a = app.read(c);
            let drafts = &a.active.as_ref().unwrap().drafts;
            assert_eq!(drafts.len(), 2);
            assert_eq!(drafts[0].version, 11);
            assert_eq!(drafts[0].body, "saved draft");
            assert_eq!(drafts[1].body, "x");
            assert_ne!(drafts[1].id, drafts[0].id);
            assert!(a.diff_focus.is_focused(w));
        });
    }
}
