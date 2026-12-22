use super::*;
use Side::{Left, Right};

// The same context line is old 12 and new 23, after an extra insertion.
fn context(sides: &[Side], draft: Option<Side>) -> Opened {
    let mut opened = review();
    let root = opened.snapshot.comments.remove(0);
    opened.snapshot.comments = sides
        .iter()
        .enumerate()
        .map(|(i, &side)| {
            let line = if side == Left { 12 } else { 23 };
            ThreadComment {
                id: i as u64 + 1,
                root_id: i as u64 + 1,
                side: Some(side),
                line: Some(line),
                start_side: Some(side),
                start_line: Some(line - 1),
                ..root.clone()
            }
        })
        .collect();
    if let Some(side) = draft {
        let line = if side == Left { 12 } else { 23 };
        opened.drafts.push(Draft {
            id: DraftId("saved".into()),
            snapshot: opened.snapshot.id.clone(),
            file: opened.snapshot.patch.files[0].id.clone(),
            side,
            start_line: line - 1,
            line,
            file_level: false,
            body: "saved".into(),
            version: 1,
            saved_version: 1,
            published: false,
        });
    }
    opened
}

fn install(app: &Entity<Workbench>, cx: &mut VisualTestContext, opened: Opened) {
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.settings.split = true;
            a.settings.wrap = Some(false);
            a.files_visible = true;
            a.preferred_widths.files = 282.;
            a.inspector_visible = true;
            a.preferred_widths.overview = 400.;
            a.install(opened, vec![], c);
            a.annotate_cancel.cancel();
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
    });
}

fn resize(cx: &mut VisualTestContext, wide: bool) {
    let (width, height) = if wide { (1360., 900.) } else { (900., 620.) };
    cx.simulate_resize(size(px(width), px(height)));
    cx.update(|w, c| w.render_frame(c));
}

fn selection(a: &Workbench) -> SourceSelection {
    a.viewport
        .as_ref()
        .unwrap()
        .borrow()
        .draft_selection()
        .unwrap()
}

fn assert_selection(a: &Workbench, original: &SourceSelection) {
    let current = selection(a);
    assert_eq!(current.start, original.start);
    assert_eq!(current.end, original.end);
}

#[gpui_kit::test]
fn marker_reflow_keeps_source_carets_and_extended_drafts_on_their_own_side(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx);
    for (side, line, opposite) in [(Left, 12, Right), (Right, 23, Left)] {
        resize(cx, true);
        install(&app, cx, context(&[opposite], Some(opposite)));
        let hit = cx.update(|_, c| {
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            assert!(v.split);
            let frame = v.last.as_ref().unwrap();
            let (row, cell) = frame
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
            frame.bounds.origin + point(px(cell.x + cell.gutter + 17.), px(row.y + 7.))
        });
        cx.simulate_click(hit, Default::default());
        let original = cx.update(|_, c| selection(app.read(c)));
        assert_eq!((original.end.side, original.end.line), (side, line));
        assert!(original.end.byte_column > 0);
        for wide in [false, true] {
            resize(cx, wide);
            cx.update(|w, c| {
                let a = app.read(c);
                assert_eq!(a.viewport.as_ref().unwrap().borrow().split, wide);
                assert_selection(a, &original);
                assert!(a.diff_focus.is_focused(w));
            });
            cx.simulate_keystrokes("c");
            cx.update(|w, c| {
                let a = app.read(c);
                assert!(a.selected_draft.is_none());
                assert_eq!(
                    a.panel,
                    Panel::Line,
                    "{side:?}, wide={wide}, focus={}, status={}",
                    a.diff_focus.is_focused(w),
                    a.status
                );
                assert_eq!(a.line_context.as_ref().unwrap().end, original.end);
                w.press("escape", c);
            });
        }
        cx.simulate_keystrokes("shift-up");
        let range = cx.update(|_, c| selection(app.read(c)));
        assert_eq!(range.start, original.end);
        assert_eq!((range.end.side, range.end.line), (side, line - 1));
        resize(cx, false);
        cx.simulate_keystrokes("c x");
        resize(cx, true);
        cx.update(|w, c| {
            let a = app.read(c);
            assert_selection(a, &range);
            let drafts = &a.active.as_ref().unwrap().drafts;
            assert_eq!(drafts.len(), 2);
            assert_eq!(drafts[0].body, "saved");
            let d = &drafts[1];
            assert_eq!(
                (&d.file, d.side, d.start_line, d.line),
                (&range.end.file, side, line - 1, line)
            );
            let id = d.id.clone();
            w.press("escape", c);
            w.press("c", c);
            assert_eq!(app.read(c).selected_draft, Some(id));
            w.press("escape", c);
        });
    }
}

#[gpui_kit::test]
fn marker_new_comment_uses_the_named_side_after_the_row_splits(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for (side, line, key) in [(Left, 12, "down"), (Right, 23, "end")] {
        resize(cx, false);
        install(&app, cx, context(&[], None));
        cx.update(|w, c| {
            app.update(c, |a, c| {
                a.annotator_results = vec![finding(Left, 11, 12, Severity::Info)];
                a.merge_annotations();
                a.command(Command::Wrap, w, c);
            });
            w.press("m", c);
            w.press("enter", c);
            w.press(key, c);
            let menu = app.read(c).marker_panel.as_ref().unwrap();
            assert_eq!(menu.choices[menu.cursor], Target::NewComment(side, line));
        });
        resize(cx, true);
        cx.simulate_keystrokes("space x");
        cx.update(|w, c| {
            let a = app.read(c);
            let selection = a.line_context.as_ref().unwrap();
            assert_eq!(
                (
                    selection.start.side,
                    selection.start.line,
                    selection.end.line
                ),
                (side, line, line)
            );
            let draft = &a.active.as_ref().unwrap().drafts[0];
            assert_eq!(
                (draft.side, draft.start_line, draft.line),
                (side, line, line)
            );
            assert_eq!(draft.body, "x");
            w.press("escape", c);
            let a = app.read(c);
            let v = a.viewport.as_ref().unwrap().borrow();
            assert!(v.split && v.wrap && v.marker_visible());
            assert!(a.diff_focus.is_focused(w));
            let end = &v.selection.as_ref().unwrap().end;
            assert_eq!((end.side, end.line), (side, line));
        });
    }
}

#[gpui_kit::test]
fn marker_reflow_resuming_the_selected_draft_keeps_both_byte_columns(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for side in [Left, Right] {
        resize(cx, true);
        install(&app, cx, context(&[Left, Right], Some(side)));
        cx.simulate_keystrokes(if side == Left { "m" } else { "shift-m" });
        cx.simulate_keystrokes("right up shift-down shift-right");
        let original = cx.update(|_, c| selection(app.read(c)));
        assert_eq!(
            (original.start.byte_column, original.end.byte_column),
            (1, 2)
        );
        resize(cx, false);
        cx.simulate_keystrokes("enter");
        resize(cx, true);
        cx.simulate_keystrokes("enter");
        resize(cx, false);
        cx.update(|w, c| {
            let a = app.read(c);
            assert_eq!(a.selected_draft, Some(DraftId("saved".into())));
            assert_eq!(a.composer.draft_input.read(c).value().as_ref(), "saved");
            w.press("escape", c);
            assert_selection(app.read(c), &original);
        });
    }
}

#[gpui_kit::test]
fn marker_reflow_choosing_the_other_draft_restores_its_stored_range(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for (opener, chosen, line) in [(Left, Right, 23), (Right, Left, 12)] {
        let mut opened = context(&[], Some(opener));
        let mut other = context(&[], Some(chosen)).drafts.remove(0);
        other.id = DraftId("other".into());
        other.body = "other draft".into();
        opened.drafts.push(other.clone());
        resize(cx, true);
        install(&app, cx, opened);
        cx.simulate_keystrokes(if opener == Left { "m" } else { "shift-m" });
        resize(cx, false);
        cx.simulate_keystrokes("enter down");
        resize(cx, true);
        cx.simulate_keystrokes("enter");
        cx.update(|w, c| {
            let a = app.read(c);
            assert_eq!(a.selected_draft.as_ref(), Some(&other.id));
            heading(w, &chosen.span(line - 1, line));
            let s = selection(a);
            assert_eq!(
                (&s.start.file, s.start.side, s.start.line),
                (&other.file, chosen, line - 1)
            );
            assert_eq!(
                (&s.end.file, s.end.side, s.end.line),
                (&other.file, chosen, line)
            );
        });
        cx.simulate_keystrokes("x escape");
        resize(cx, false);
        cx.simulate_keystrokes("c");
        cx.update(|w, c| {
            let a = app.read(c);
            assert_eq!(a.selected_draft.as_ref(), Some(&other.id));
            let drafts = &a.active.as_ref().unwrap().drafts;
            assert_eq!(drafts.len(), 2);
            assert_eq!(drafts[0].body, "saved");
            assert_eq!(drafts[1].body, "xother draft");
            assert_eq!(drafts[1].version, 2);
            w.press("escape", c);
        });
    }
}

fn heading(w: &Window, detail: &str) {
    let name = format!("a.rs · {detail}");
    let headings = w.find_all("panel-title");
    assert!(
        headings
            .iter()
            .any(|h| h.visible() && h.label() == Some(name.as_str())),
        "missing {name}: {:?}",
        headings.iter().map(|h| h.label()).collect::<Vec<_>>()
    );
}

#[gpui_kit::test]
fn marker_reflow_reader_names_each_choice_but_returns_to_the_original_range(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx);
    for (opener, choices) in [(Left, [Right, Left]), (Right, [Left, Right])] {
        resize(cx, true);
        install(&app, cx, context(&choices, None));
        cx.simulate_keystrokes(if opener == Left { "m" } else { "shift-m" });
        cx.simulate_keystrokes("right shift-right");
        let original = cx.update(|_, c| selection(app.read(c)));
        assert_eq!(original.end.side, opener);
        assert_ne!(original.start, original.end);
        for (index, key) in ["home", "down", "end"].into_iter().enumerate() {
            resize(cx, false);
            if index == 1 {
                let hit = cx.update(|_, c| {
                    let v = app.read(c).viewport.as_ref().unwrap().borrow();
                    v.last
                        .as_ref()
                        .unwrap()
                        .markers
                        .iter()
                        .find(|h| h.selected)
                        .unwrap()
                        .bounds
                        .center()
                });
                cx.simulate_click(hit, Default::default());
            } else {
                cx.simulate_keystrokes("enter");
            }
            cx.simulate_keystrokes(key);
            resize(cx, true);
            cx.simulate_keystrokes("enter");
            cx.update(|w, c| {
                let a = app.read(c);
                assert_eq!(a.line_context.as_ref().unwrap().end, original.end);
                if index == 2 {
                    assert_eq!(a.composer.reading_threads, [1, 2]);
                    heading(w, "Conversations");
                } else {
                    assert_eq!(a.composer.reading_threads, [index as u64 + 1]);
                    heading(
                        w,
                        if choices[index] == Left {
                            "Left · lines 11–12"
                        } else {
                            "Right · lines 22–23"
                        },
                    );
                }
                w.press("escape", c);
                assert_selection(app.read(c), &original);
                assert!(app.read(c).diff_focus.is_focused(w));
            });
        }
    }
}

#[gpui_kit::test]
fn marker_reflow_old_only_reader_and_range_interior_name_the_verified_span(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx);
    install(&app, cx, context(&[Left], None));
    cx.simulate_keystrokes("m enter");
    cx.update(|w, _| heading(w, "Left · lines 11–12"));
    resize(cx, true);
    cx.update(|w, c| {
        w.press("escape", c);
        let a = app.read(c);
        assert!(a.viewport.as_ref().unwrap().borrow().marker_visible());
        w.press("shift-up", c);
        w.press("enter", c);
        heading(w, "Left · lines 11–12");
        assert_eq!(app.read(c).line_context.as_ref().unwrap().end.line, 11);
        w.press("escape", c);
        let s = selection(app.read(c));
        assert_eq!((s.start.line, s.end.line), (12, 11));
    });
}

#[gpui_kit::test]
fn marker_reflow_minimum_window_keeps_seven_digit_targets_at_maximum_zoom(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let mut opened = review();
    let patch = b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1000001,3 +2000001,3 @@\n first\n-old\n+new text long enough to wrap\n last\n";
    opened.snapshot = Snapshot::new(
        "a.rs".into(),
        parse_patch(patch, Default::default()).unwrap(),
        None,
        vec![],
    );
    install(&app, cx, opened);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.annotator_results = vec![
                finding(Left, 1000001, 1000001, Severity::Note),
                finding(Right, 2000002, 2000002, Severity::Warning),
            ];
            a.merge_annotations();
            a.viewport
                .as_ref()
                .unwrap()
                .borrow_mut()
                .configure(false, false, 30.);
            c.notify();
        });
        w.render_frame(c);
        w.press("m", c);
    });
    for wrap in [false, true] {
        if wrap {
            cx.simulate_keystrokes("alt-z");
        }
        cx.simulate_resize(size(px(780.), px(520.)));
        for key in ["m", "shift-m"] {
            let hit = cx.update(|w, c| {
                w.render_frame(c);
                w.press(key, c);
                let a = app.read(c);
                let v = a.viewport.as_ref().unwrap().borrow();
                assert_eq!(v.font_size, 30.);
                assert_eq!(v.wrap, wrap);
                assert!(v.marker_visible());
                let frame = v.last.as_ref().unwrap();
                let hit = frame.markers.iter().find(|h| h.selected).unwrap();
                assert!(hit.bounds.right() < frame.bounds.left() + a.diff_pane_width(w));
                if key == "shift-m" {
                    let x = frame.bounds.left() + px(20.);
                    for (offset, side, number) in [(0., Left, 1000001), (1., Right, 2000001)] {
                        let y = hit.bounds.center().y + hit.bounds.size.height * offset;
                        let source = v.line_number_hit(point(x, y), w).unwrap();
                        assert_eq!((source.side, source.line), (side, number));
                    }
                }
                assert!(
                    frame
                        .rows
                        .iter()
                        .flat_map(|p| &p.row.cells)
                        .all(|cell| cell.width > cell.gutter + v.font_size)
                );
                hit.bounds.center()
            });
            cx.simulate_keystrokes("enter");
            cx.update(|w, c| {
                assert_eq!(app.read(c).panel, Panel::Markers);
                w.press("escape", c);
            });
            cx.simulate_click(hit, Default::default());
            cx.update(|w, c| {
                assert_eq!(app.read(c).panel, Panel::Markers);
                w.press("escape", c);
            });
        }
        // Both panels regain their preferred widths. At maximum zoom the
        // seven-digit gutters need a wider window to split again.
        resize(cx, true);
        cx.update(|w, c| {
            let a = app.read(c);
            assert_eq!((a.files_width, a.overview_width), (282., 400.));
            let v = a.viewport.as_ref().unwrap().borrow();
            let fits = f32::from(a.diff_pane_width(w)) >= 2. * v.minimum_lane_width(false, w) + 1.;
            assert_eq!(v.split, fits);
            assert!(v.marker_visible());
        });
        cx.simulate_resize(size(px(1600.), px(900.)));
        cx.update(|w, c| {
            w.render_frame(c);
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            assert!(v.split && v.marker_visible());
        });
    }
}

#[gpui_kit::test]
fn inline_thread_expands_below_code_and_opens_the_original_thread(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    resize(cx, true);
    let mut opened = context(&[Right], None);
    opened.snapshot.overview.description = Some("## Change\n\nKeep **source** coordinates.".into());
    install(&app, cx, opened);
    let bounds = cx.debug_bounds("inline-Right-23").unwrap();
    assert_eq!(bounds.size.height, crate::design::review_height(false));
    cx.update(|w, c| {
        let v = app.read(c).viewport.as_ref().unwrap().borrow();
        assert!(v.hit(bounds.center()).is_none());
        assert_eq!(
            w.find("review-focus").label(),
            Some("Open description · Keep source coordinates.")
        );
    });
    cx.simulate_click(bounds.center(), Default::default());
    cx.update(|w, c| w.render_frame(c));
    let expanded = cx.debug_bounds("inline-Right-23").unwrap();
    assert_eq!(
        expanded.size.height,
        bounds.size.height + crate::design::ROW_HEIGHT_TWO_LINE
    );
    cx.simulate_click(bounds.center(), Default::default());
    cx.update(|w, c| w.render_frame(c));
    assert_eq!(cx.debug_bounds("inline-Right-23").unwrap(), bounds);
    cx.simulate_click(bounds.center(), Default::default());
    cx.update(|w, c| {
        w.render_frame(c);
        w.click("inline-open-Right-23", c);
        w.render_frame(c);
        assert_eq!(app.read(c).composer.reading_threads, [1]);
    });
}

#[gpui_kit::test]
fn inline_thread_returns_to_the_diff_when_files_has_focus(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    resize(cx, true);
    install(&app, cx, context(&[Right], None));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.files_visible = false;
            a.inspector_visible = false;
            c.notify();
        });
        w.render_frame(c);
    });
    let header = cx.debug_bounds("inline-Right-23").unwrap();
    cx.simulate_click(header.center(), Default::default());
    let open = cx.update(|w, c| {
        w.render_frame(c);
        w.click("show-files", c);
        w.render_frame(c);
        assert!(app.read(c).browser.focus.is_focused(w));
        w.find("inline-open-Right-23").bounds().center()
    });
    cx.simulate_click(open, Default::default());
    cx.update(|w, c| {
        w.render_frame(c);
        assert_eq!(app.read(c).composer.reading_threads, [1]);
        assert!(!app.read(c).files_peek.shown());
        w.press("escape", c);
        assert!(app.read(c).diff_focus.is_focused(w));
        w.press("f1", c);
        assert_eq!(app.read(c).panel, Panel::Keys);
    });
}

#[gpui_kit::test]
fn inline_split_previews_expand_independently_and_fit_the_reader(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    resize(cx, true);
    install(&app, cx, context(&[Left, Right], None));
    let first = cx.debug_bounds("inline-Left-12").unwrap();
    cx.simulate_click(first.center(), Default::default());
    cx.update(|w, c| w.render_frame(c));
    let second = cx.debug_bounds("inline-Right-23").unwrap();
    assert_eq!(
        cx.debug_bounds("inline-Left-12").unwrap().bottom(),
        second.top()
    );
    cx.simulate_click(second.center(), Default::default());
    cx.update(|w, c| {
        w.render_frame(c);
        let mut v = app.read(c).viewport.as_ref().unwrap().borrow_mut();
        let frame = v.last.clone().unwrap();
        let cards = v.inline_reviews(&frame, &[]);
        assert!(v.split && cards.len() == 2 && cards.iter().all(|card| card.expanded));
        assert_eq!(cards[1].bounds.top(), second.top());
        assert!(cards[0].title.starts_with("Left · line 12"));
        assert!(cards[1].title.starts_with("Right · line 23"));
        for card in &cards {
            assert_eq!(card.author.as_deref(), Some("Demo"));
            assert!(card.reply_author.is_none());
            assert!(!card.title.contains("What changed?"));
            assert_eq!(card.detail.as_ref(), "What changed?");
        }
        for (width, count) in [(319., 0), (320., 2)] {
            let mut bounds = frame.bounds;
            bounds.size.width = px(width);
            let resized = v.frame(bounds, w);
            assert_eq!(v.inline_reviews(&resized, &[]).len(), count);
        }
    });
}

#[gpui_kit::test]
fn inline_reply_keeps_both_speakers_and_the_question_on_keyboard_expand(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    resize(cx, true);
    let mut opened = context(&[Right], None);
    opened.snapshot.comments[0].author = "Maya".into();
    opened.snapshot.comments.push(ThreadComment {
        id: 2,
        author: "Jules".into(),
        body: "Only **timeouts** retry.".into(),
        ..opened.snapshot.comments[0].clone()
    });
    install(&app, cx, opened);
    cx.update(|w, c| {
        w.press("tab", c);
        w.render_frame(c);
        for (key, expanded) in [("right", true), ("left", false)] {
            w.press(key, c);
            w.render_frame(c);
            let mut v = app.read(c).viewport.as_ref().unwrap().borrow_mut();
            let frame = v.last.clone().unwrap();
            let card = v.inline_reviews(&frame, &[]).pop().unwrap();
            assert_eq!(card.expanded, expanded);
            assert_eq!(card.author.as_deref(), Some("Maya"));
            assert!(card.title.ends_with("What changed?"));
            assert_eq!(card.reply_author.as_deref(), Some("Jules"));
            assert_eq!(card.detail.as_ref(), "Only timeouts retry.");
        }
    });
}
