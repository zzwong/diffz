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
fn marker_conversation_uses_visible_prose_and_editor_scrolls_past_the_whole_reply(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx);
    let mut review = review();
    review.snapshot.comments[0].body = "<!-- metadata -->\n\nCheck **this** line.".into();
    review.snapshot.comments[1].body = "Long reply. ".repeat(100);
    cx.simulate_resize(size(px(640.), px(560.)));
    install(
        &app,
        cx,
        review,
        vec![finding(Right, 21, 21, Severity::Info)],
    );
    cx.simulate_keystrokes("m enter");
    cx.update(|w, _| {
        assert_eq!(
            w.find(("marker-choice", 0usize)).label(),
            Some("Conversation · Demo · Check this line.")
        );
    });
    cx.simulate_keystrokes("escape c");
    let reply = cx.update(|w, c| {
        w.render_frame(c);
        w.find(("line-thread-comment", 2usize)).bounds()
    });
    let toolbar = cx.debug_bounds("comment-toolbar").unwrap();
    assert!(reply.bottom() <= toolbar.top());
    assert!(cx.debug_bounds("comment-draft").unwrap().bottom() <= px(560.));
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
fn marker_range_tracks_the_last_projected_line_as_context_loads(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let mut opened = review();
    opened.snapshot.comments.clear();
    let mut report = finding(Right, 22, 30, Severity::Warning);
    report.source = "check".into();
    install(&app, cx, opened, vec![report]);
    cx.update(|w, c| {
        let view = app.read(c).viewport.as_ref().unwrap().clone();
        for (start, count, stop) in [(25, 0, 24), (25, 3, 27), (28, 5, 30)] {
            if count > 0 {
                view.borrow_mut().insert_context(
                    0,
                    false,
                    start - 11,
                    start,
                    vec!["more".into(); count],
                );
            }
            for key in ["m", "m", "shift-m"] {
                w.press(key, c);
                let v = view.borrow();
                assert_eq!(v.selection.as_ref().unwrap().end.line, stop);
                assert_eq!(v.last.as_ref().unwrap().markers.len(), 1);
                assert!(v.marker_label().unwrap().contains("1 annotation, Warning"));
            }
            w.press("enter", c);
            let a = app.read(c);
            let panel = a.marker_panel.as_ref().unwrap();
            assert_eq!(panel.report, (stop > 24).then_some(0));
            assert!(
                a.marker_name(&panel.choices[0])
                    .unwrap()
                    .1
                    .ends_with(&Right.span(22, 30))
            );
            w.press("escape", c);
            assert!(app.read(c).diff_focus.is_focused(w));
        }
    });
}

#[gpui_kit::test]
fn marker_enter_reads_an_unmarked_line_with_or_without_the_report_end(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for end in [24, 30] {
        install(
            &app,
            cx,
            review(),
            vec![finding(Right, 22, end, Severity::Info)],
        );
        cx.update(|w, c| {
            let view = app.read(c).viewport.as_ref().unwrap().clone();
            w.press("m", c);
            w.press("shift-down", c);
            assert!(!view.borrow().selected_marker());
            w.press("enter", c);
            let a = app.read(c);
            assert_eq!(
                a.marker_panel.as_ref().unwrap().choices,
                [Target::Report(0), Target::NewComment(Right, 22)]
            );
            w.press("enter", c);
            assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, Some(0));
            w.press("escape", c);
            assert!(app.read(c).diff_focus.is_focused(w));
            w.press("c", c);
            let s = app.read(c).line_context.as_ref().unwrap();
            assert_eq!((s.start.line, s.end.line), (21, 22));
            w.press("escape", c);
        });
    }
}

#[gpui_kit::test]
fn marker_range_spans_gaps_without_borrowing_an_adjacent_line_or_lane(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let mut opened = review();
    let patch = concat!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n",
        "@@ -11,2 +22,2 @@\n-old\n+new\n first\n",
        "@@ -19,2 +30,2 @@\n-last\n+next\n end\n",
    );
    opened.snapshot = Snapshot::new(
        "Two hunks".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    );
    install(
        &app,
        cx,
        opened,
        vec![
            finding(Right, 24, 29, Severity::Error),
            finding(Right, 32, u32::MAX, Severity::Error),
            finding(Left, 13, 18, Severity::Error),
        ],
    );
    cx.update(|_, c| {
        app.update(c, |a, _| {
            assert!(!a.viewport.as_ref().unwrap().borrow().has_markers());
            a.annotator_results = vec![
                finding(Left, 11, u32::MAX, Severity::Warning),
                finding(Right, 22, 29, Severity::Info),
            ];
            a.merge_annotations();
        });
    });
    cx.update(|_, c| {
        let mut v = app.read(c).viewport.as_ref().unwrap().borrow_mut();
        for split in [false, true] {
            v.configure(split, true, 14.);
            v.selection = None;
            for (side, line) in [(Right, 23), (Left, 20), (Right, 23)] {
                v.step_marker(true).unwrap();
                let end = &v.selection.as_ref().unwrap().end;
                assert_eq!((end.side, end.line), (side, line));
                let expected = match (side, split) {
                    (Left, _) => vec![Target::Report(0)],
                    (Right, true) => vec![Target::Report(1)],
                    (Right, false) => vec![Target::Report(0), Target::Report(1)],
                };
                assert_eq!(v.marker_targets(), expected);
                let count = if expected.len() == 2 {
                    "2 items"
                } else {
                    "1 item"
                };
                assert!(v.marker_label().unwrap().contains(count));
            }
        }
    });
}

#[gpui_kit::test]
fn marker_discard_repaints_the_revealed_opener_without_opening_a_panel(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let mut opened = long_review(false);
    saved(&mut opened, 25);
    let draft = &opened.drafts[0];
    let pending = (draft.snapshot.clone(), draft.id.clone());
    install(&app, cx, opened, vec![]);
    let notified = std::rc::Rc::new(std::cell::Cell::new(false));
    let _observer = cx.update(|w, c| {
        w.press("m", c);
        app.update(c, |a, _| {
            a.pending_discard = Some(pending);
            a.viewport.as_ref().unwrap().borrow_mut().scroll(0., 900.);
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
        let observed = notified.clone();
        w.observe(&app, c, move |_, _, _| observed.set(true))
    });
    cx.update(|w, c| app.update(c, |a, c| assert!(a.open_marker(w, c))));
    assert!(notified.get());
    cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        assert_eq!(a.panel, Panel::None);
        assert!(a.diff_focus.is_focused(w));
        assert!(a.viewport.as_ref().unwrap().borrow().marker_visible());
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

fn click_plus_on_line_25(app: &Entity<Workbench>, cx: &mut VisualTestContext) {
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

        click_plus_on_line_25(&app, cx);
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

fn opener_position(v: &Viewport, start: u32) -> ((usize, f32), bool) {
    let f = v.last.as_ref().unwrap();
    let s = v.selection.as_ref().unwrap();
    assert_eq!((s.start.side, s.start.line), (Right, start));
    assert_eq!((s.end.side, s.end.line), (Right, 25));
    let visible = v
        .source_row_bounds(f, &s.end)
        .is_some_and(|row| row.intersect(&f.bounds) == row);
    ((f.rows[0].index, f.rows[0].y), visible)
}

#[gpui_kit::test]
fn marker_range_plus_escape_reveals_only_a_hidden_opener(cx: &mut TestAppContext) {
    for typed in [false, true] {
        for away in [false, true] {
            let (app, cx) = setup(cx);
            install(
                &app,
                cx,
                long_review(false),
                vec![finding(Right, 10, 80, Severity::Info)],
            );
            click_plus_on_line_25(&app, cx);
            if typed {
                cx.simulate_keystrokes("x");
            }
            cx.update(|w, c| {
                let a = app.read(c);
                assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
                let view = a.viewport.as_ref().unwrap().clone();
                let position = || opener_position(&view.borrow(), 25);
                view.borrow_mut().scroll(0., if away { 800. } else { -45. });
                w.render_frame(c);
                let before = position();
                assert_eq!(before.1, !away);
                w.press("escape", c);
                let after = position();
                assert!(after.1, "opener hidden after Esc (typed: {typed})");
                assert_eq!(before.0 != after.0, away);
                let a = app.read(c);
                assert!(a.diff_focus.is_focused(w));
                let drafts = &a.active.as_ref().unwrap().drafts;
                assert_eq!(drafts.len(), usize::from(typed));
                if typed {
                    let d = &drafts[0];
                    assert_eq!((d.side, d.start_line, d.line), (Right, 25, 25));
                    assert_eq!(d.body, "x");
                }
            });
        }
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
        let position = || opener_position(&view.borrow(), 30);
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
