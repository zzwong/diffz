use super::*;
use diffz_core::{
    annotation::{Anchor, Annotation, Severity},
    domain::{DraftId, SavedReply, Snapshot, SourceSelection},
};

#[gpui_kit::test]
fn composer_palette_returns_from_home_for_both_comment_commands(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    let palette = if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    };
    for (query, line) in [("comment on file", 0), ("draft comment on source", 1)] {
        cx.simulate_keystrokes("escape");
        cx.dispatch_action(commands::Home);
        cx.update(|w, c| {
            w.render_frame(c);
            assert!(app.read(c).showing_home);
        });
        cx.simulate_keystrokes(palette);
        cx.simulate_input(query);
        cx.simulate_keystrokes("enter");
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            assert!(a.panel == Panel::Line && !a.showing_home);
            assert_eq!(a.line_context.as_ref().unwrap().end.line, line);
            assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
        });
        let form = cx.debug_bounds("line-comment").unwrap();
        inside(cx, form, &["comment-draft", "done-line"]);
        cx.simulate_keystrokes("escape");
        cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
        cx.simulate_keystrokes(palette);
        cx.update(|_, c| assert!(app.read(c).panel == Panel::Palette));
    }
}

fn context_lines(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        let mut review = opened("a.rs", "new");
        let patch = format!(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,20 +1,21 @@\n+new\n{}",
            " context\n".repeat(20)
        );
        review.snapshot = Snapshot::new(
            "a.rs".into(),
            diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap(),
            None,
            vec![],
        );
        app.update(c, |a, c| {
            a.install(review, vec![], c);
            a.files_visible = true;
            a.inspector_visible = true;
            a.preferred_widths.overview = 280.;
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
    });
    (app, cx)
}

fn source(a: &Workbench, side: Side, line: u32) -> SourcePoint {
    let v = a.viewport.as_ref().unwrap().borrow();
    SourcePoint {
        snapshot: v.snapshot.id.clone(),
        file: v.file.clone(),
        side,
        line,
        byte_column: 0,
    }
}

fn marker_at(a: &Workbench, line: u32) -> gpui_kit::Point<Pixels> {
    let v = a.viewport.as_ref().unwrap().borrow();
    let frame = v.last.as_ref().unwrap();
    let target = frame
        .rows
        .iter()
        .find(|r| {
            r.row
                .cells
                .iter()
                .any(|cell| cell.side == Side::Right && cell.cell.number == line)
        })
        .unwrap();
    frame.bounds.origin + point(px(target.row.cells[0].gutter - 40.), px(target.y + 5.))
}

fn row(a: &Workbench, line: u32) -> Bounds<Pixels> {
    let v = a.viewport.as_ref().unwrap().borrow();
    v.source_row_bounds(v.last.as_ref().unwrap(), &source(a, Side::Right, line))
        .unwrap()
}

#[gpui_kit::test]
fn composer_widening_over_files_keeps_the_bottom_row_visible(cx: &mut TestAppContext) {
    let (app, cx) = context_lines(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.preferred_widths.overview = 400.;
            let p = source(a, Side::Right, 19);
            a.viewport
                .as_ref()
                .unwrap()
                .borrow_mut()
                .select_source_line(p);
            c.notify();
        });
        w.render_frame(c);
    });
    cx.simulate_keystrokes("c");
    let target = cx.update(|w, c| {
        w.render_frame(c);
        row(app.read(c), 19)
    });
    let form = cx.debug_bounds("line-comment").unwrap();
    assert!(form.left() < target.left());
    assert!(form.right() < cx.debug_bounds("inspector-overlay").unwrap().left());
    assert_eq!(form.bottom() + crate::design::ANCHORED_GAP, target.top());
}

#[gpui_kit::test]
fn composer_marker_resumes_the_stored_side_and_range_without_a_second_draft(
    cx: &mut TestAppContext,
) {
    let (app, cx) = context_lines(cx);
    for (side, start, end, visible) in [(Side::Left, 2, 2, 3), (Side::Right, 6, 9, 9)] {
        let id = DraftId(format!("draft-{end}"));
        let marker = cx.update(|w, c| {
            app.update(c, |a, c| {
                let p = source(a, side, end);
                a.active.as_mut().unwrap().drafts.push(Draft {
                    id: id.clone(),
                    snapshot: p.snapshot,
                    file: p.file,
                    side,
                    start_line: start,
                    line: end,
                    file_level: false,
                    body: "saved".into(),
                    version: 5,
                    saved_version: 5,
                    published: false,
                });
                a.refresh_markers();
                c.notify();
            });
            w.render_frame(c);
            marker_at(app.read(c), visible)
        });
        cx.simulate_click(marker, Default::default());
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            assert_eq!(a.selected_draft.as_ref(), Some(&id));
            let s = a.line_context.as_ref().unwrap();
            assert_eq!(
                (s.start.side, s.start.line, s.end.side, s.end.line),
                (side, start, side, end)
            );
            assert_eq!(a.composer.draft_input.read(c).value().as_ref(), "saved");
        });
        cx.simulate_keystrokes("x escape");
        cx.update(|_, c| {
            let drafts = &app.read(c).active.as_ref().unwrap().drafts;
            assert_eq!(drafts.len(), if visible == 3 { 1 } else { 2 });
            assert_eq!(drafts.last().unwrap().version, 6);
            let view = app.read(c).viewport.as_ref().unwrap().borrow();
            let range = view.selection.as_ref().unwrap();
            assert_eq!(
                (range.start.side, range.start.line, range.end.line),
                (side, start, end)
            );
        });
    }
}

#[gpui_kit::test]
fn composer_pending_discard_blocks_marker_list_thread_and_keyboard_until_completion(
    cx: &mut TestAppContext,
) {
    let (app, cx) = context_lines(cx);
    let marker = cx.update(|w, c| {
        app.update(c, |a, c| {
            let p = source(a, Side::Right, 5);
            let active = a.active.as_mut().unwrap();
            std::sync::Arc::make_mut(&mut active.snapshot)
                .comments
                .push(ThreadComment {
                    id: 1,
                    root_id: 1,
                    path: "a.rs".into(),
                    side: Some(p.side),
                    line: Some(p.line),
                    start_line: None,
                    start_side: None,
                    gitlab_refs: None,
                    file_level: None,
                    body: "Check this.".into(),
                    author: "Demo".into(),
                    commit_id: String::new(),
                    created_at: None,
                });
            active.threads = diffz_core::review_details::ThreadIndex::new(&active.snapshot);
            active.drafts.push(Draft {
                id: DraftId("discard".into()),
                snapshot: p.snapshot,
                file: p.file,
                side: p.side,
                start_line: 5,
                line: 5,
                file_level: false,
                body: "Discard me.".into(),
                version: 11,
                saved_version: 11,
                published: false,
            });
            a.refresh_markers();
            c.notify();
        });
        w.render_frame(c);
        marker_at(app.read(c), 5)
    });
    cx.simulate_click(marker, Default::default());
    cx.update(|w, c| {
        w.render_frame(c);
        assert!(app.read(c).panel == Panel::Markers);
        assert!(app.read(c).panel_focus.is_focused(w));
        assert!(w.find(("marker-choice", 0usize)).visible());
    });
    cx.simulate_keystrokes("enter");
    for success in [false, true] {
        let target = cx.update(|w, c| {
            app.update(c, |a, c| {
                assert_eq!(
                    a.selected_draft.as_ref(),
                    Some(&draft(a).id),
                    "pass {success}, panel {:?}",
                    a.panel
                );
                assert_eq!(
                    a.composer.draft_input.read(c).value().as_ref(),
                    "Discard me."
                );
                assert!(a.begin_discard(c).is_none());
                let target = a.begin_discard(c).unwrap();
                a.command(commands::Command::Cancel, w, c);
                assert!(a.discard_candidate.is_none());
                target
            })
        });
        cx.update(|w, c| w.render_frame(c));
        cx.simulate_click(marker, Default::default());
        cx.update(|_, c| assert!(app.read(c).panel == Panel::None));
        cx.simulate_keystrokes("enter");
        cx.update(|_, c| assert!(app.read(c).panel == Panel::None));
        cx.simulate_keystrokes("down shift-up");
        cx.update(|_, c| {
            let view = app.read(c).viewport.as_ref().unwrap().borrow();
            let selection = view.selection.as_ref().unwrap();
            assert_eq!((selection.start.line, selection.end.line), (6, 5));
        });
        cx.simulate_keystrokes("enter");
        cx.update(|_, c| assert!(app.read(c).panel == Panel::None));
        cx.simulate_click(marker, Default::default());
        cx.simulate_keystrokes("c");
        cx.update(|w, c| {
            app.update(c, |a, c| {
                assert!(a.panel == Panel::None);
                a.select_draft(target.id.clone(), w, c);
                assert!(a.panel == Panel::None);
                a.show_thread(1, w, c);
                assert!(a.panel == Panel::None && a.line_context.is_none());
                assert!(a.selected_draft.is_none() && a.busy);
                a.finish_discard(
                    &target,
                    if success {
                        Ok(())
                    } else {
                        Err("Delete failed.".into())
                    },
                );
                assert!(!a.busy && !a.discarding(&target));
                if !success {
                    assert_eq!(a.status, "Delete failed.");
                    assert_eq!(draft(a).version, 11);
                }
                c.notify();
            })
        });
        cx.simulate_keystrokes("c");
    }
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(a.panel == Panel::Line && a.selected_draft.is_none());
        assert!(a.composer.draft_input.read(c).value().is_empty());
        assert!(a.active.as_ref().unwrap().drafts.is_empty());
    });
    cx.simulate_keystrokes("h i");
    cx.update(|_, c| assert_eq!(draft(app.read(c)).body, "hi"));
}

#[gpui_kit::test]
fn composer_delayed_discard_only_changes_its_own_review_and_draft(cx: &mut TestAppContext) {
    let (app, cx) = context_lines(cx);
    let keep = DraftId("keep".into());
    let discarded = cx.update(|w, c| {
        app.update(c, |a, c| {
            let p = source(a, Side::Right, 3);
            let first = Draft {
                id: keep.clone(),
                snapshot: p.snapshot,
                file: p.file,
                side: Side::Right,
                start_line: 3,
                line: 3,
                file_level: false,
                body: "hello /".into(),
                version: 7,
                saved_version: 7,
                published: false,
            };
            let second = Draft {
                id: DraftId("discard".into()),
                start_line: 5,
                line: 5,
                body: "Discard me.".into(),
                ..first.clone()
            };
            a.active.as_mut().unwrap().drafts = vec![first, second.clone()];
            a.select_draft(second.id.clone(), w, c);
            a.discard_selected(c);
            assert_eq!(a.discard_candidate.as_ref(), Some(&second.id));
            assert_eq!(a.begin_discard(c).unwrap().id, second.id);
            a.command(crate::commands::Command::Cancel, w, c);
            a.select_draft(keep.clone(), w, c);
            second
        })
    });
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let mut stale = discarded.clone();
            stale.snapshot.0.push_str("-other");
            a.finish_discard(&stale, Ok(()));
            assert_eq!(a.active.as_ref().unwrap().drafts.len(), 2);
            a.discard_selected(c);
            a.finish_discard(&discarded, Ok(()));
            assert_eq!(a.discard_candidate.as_ref(), Some(&keep));
            assert_eq!(a.selected_draft.as_ref(), Some(&keep));
            c.notify();
        });
        w.render_frame(c);
    });
    cx.simulate_keystrokes("end space e d i t .");
    cx.update(|_, c| {
        let a = app.read(c);
        assert_eq!(a.active.as_ref().unwrap().drafts.len(), 1);
        assert_eq!(draft(a).id, keep);
        assert_eq!(draft(a).body, "hello / edit.");
        assert!(a.discard_candidate.is_none());
    });
}

fn annotated_range(
    cx: &mut TestAppContext,
    find: bool,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (app, cx) = context_lines(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.annotate_cancel.cancel();
            a.find_visible = find;
            a.annotator_results = (6..=9)
                .map(|line| Annotation {
                    anchor: Anchor::Lines {
                        path: "a.rs".into(),
                        side: Side::Right,
                        start: line,
                        end: line,
                    },
                    severity: Severity::Warning,
                    title: "Trailing whitespace".into(),
                    body: None,
                    source: "diff check".into(),
                })
                .collect();
            a.merge_annotations();
            a.viewport.as_ref().unwrap().borrow_mut().selection = Some(SourceSelection {
                start: source(a, Side::Right, 9),
                end: source(a, Side::Right, 6),
            });
            c.notify();
        });
        w.render_frame(c);
    });
    (app, cx)
}

fn open_seventh_reply(app: &Entity<Workbench>, cx: &mut VisualTestContext) {
    cx.update(|_, c| {
        app.update(c, |a, _| {
            a.settings.saved_replies = (1..=30)
                .map(|i| SavedReply {
                    title: format!("Stop {i:02}"),
                    body: format!("Stop {i:02}\nCheck the platform."),
                })
                .collect();
        })
    });
    cx.simulate_keystrokes("down down enter");
    for _ in 0..7 {
        cx.simulate_keystrokes("down");
    }
}

#[gpui_kit::test]
fn composer_resize_keeps_the_arrow_selected_reply_visible(cx: &mut TestAppContext) {
    let (app, cx) = annotated_range(cx, true);
    cx.simulate_keystrokes("c n o t e space /");
    open_seventh_reply(&app, cx);
    for height in [620., 520.] {
        cx.simulate_resize(size(px(900.), px(height)));
        cx.update(|w, c| {
            w.render_frame(c);
            let editor = &app.read(c).composer;
            assert!(editor.draft_input.read(c).focus_handle(c).is_focused(w));
            assert_eq!(editor.reply_cursor(w, true), Some(7));
            let scroll = &editor.menu_scroll;
            // Back and Save precede the replies. Child bounds exclude the scroll offset.
            let mut row = scroll.bounds_for_item(8).unwrap();
            row.origin += scroll.offset();
            assert_eq!(scroll.bounds().intersect(&row), row, "height {height}");
        });
    }
    cx.simulate_keystrokes("enter");
    cx.update(|_, c| {
        assert_eq!(
            draft(app.read(c)).body,
            "note \n\nStop 07\nCheck the platform."
        );
    });
}

#[gpui_kit::test]
fn composer_table_reveals_the_inserted_caret(cx: &mut TestAppContext) {
    inserted_caret(cx, SlashMenu::Table, 4, "| x  |   |   |");
}

#[gpui_kit::test]
fn composer_language_reveals_the_inserted_caret(cx: &mut TestAppContext) {
    inserted_caret(cx, SlashMenu::Language, 3, "x");
}

#[gpui_kit::test]
fn composer_reply_reveals_the_inserted_caret(cx: &mut TestAppContext) {
    inserted_caret(cx, SlashMenu::Replies, 3, "Check the platform.x");
}

fn inserted_caret(cx: &mut TestAppContext, menu: SlashMenu, line: usize, typed: &str) {
    let (app, cx) = annotated_range(cx, false);
    cx.simulate_resize(size(px(900.), px(560.)));
    cx.simulate_keystrokes("c n o t e space /");
    match menu {
        SlashMenu::Table => cx.simulate_keystrokes("enter tab"),
        SlashMenu::Language => cx.simulate_keystrokes("down enter"),
        SlashMenu::Replies => open_seventh_reply(&app, cx),
        SlashMenu::Commands => unreachable!(),
    }
    let before = cx.update(|w, c| {
        let editor = &app.read(c).composer;
        assert_eq!(editor.comment_slash, Some(menu));
        if menu == SlashMenu::Table {
            let columns = editor.table_columns_input.read(c);
            assert!(columns.focus_handle(c).is_focused(w));
        }
        draft(app.read(c)).clone()
    });
    cx.simulate_keystrokes("enter");
    cx.update(|w, c| w.render_frame(c));
    let field = cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        let input = a.composer.draft_input.read(c);
        assert_eq!(a.composer.comment_slash, None);
        assert!(input.focus_handle(c).is_focused(w));
        assert_eq!(input.cursor_position().line as usize, line);
        assert_eq!(draft(a).id, before.id);
        assert_eq!(draft(a).version, before.version + 1);
        assert_eq!(input.value().as_ref(), draft(a).body);
        let geometry = input.prepaint_caret_geometry().expect("inserted caret");
        let caret = geometry.cursor_bounds();
        let field = geometry.input_bounds();
        assert_eq!(field.intersect(&caret), caret, "caret outside {field:?}");
        assert_eq!(a.composer.body_scroll.bounds().intersect(&field), field);
        assert!(input.scroll_offset().y < px(0.));
        field
    });
    if menu == SlashMenu::Table {
        // A later redraw must not pull the reader back to the inserted cell.
        cx.simulate_event(gpui_kit::ScrollEvent {
            position: field.center(),
            delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(360.))),
            ..Default::default()
        });
        cx.update(|w, c| w.render_frame(c));
        cx.update(|w, c| {
            w.render_frame(c);
            let input = app.read(c).composer.draft_input.read(c);
            assert_eq!(input.scroll_offset().y, px(0.));
            assert_eq!(draft(app.read(c)).version, before.version + 1);
        });
    }
    cx.simulate_keystrokes("x");
    cx.update(|_, c| {
        let edited = draft(app.read(c));
        assert_eq!(edited.id, before.id);
        assert_eq!(edited.version, before.version + 2);
        assert_eq!(edited.body.lines().nth(line), Some(typed));
    });
}

#[gpui_kit::test]
fn composer_reveals_the_focused_field_with_find_after_resize_and_picker_return(
    cx: &mut TestAppContext,
) {
    let (app, cx) = annotated_range(cx, true);
    let visible = |cx: &mut VisualTestContext| {
        let body = cx.update(|w, c| {
            w.render_frame(c);
            let editor = &app.read(c).composer;
            let input = editor.draft_input.read(c);
            assert!(input.focus_handle(c).is_focused(w));
            let caret = input.prepaint_caret_geometry().unwrap().cursor_bounds();
            let body = editor.body_scroll.bounds();
            assert!(
                caret.top() >= body.top() && caret.bottom() <= body.bottom(),
                "caret {caret:?} outside body {body:?}"
            );
            body
        });
        assert!(body.bottom() <= cx.debug_bounds("draft-status").unwrap().top());
        inside(cx, body, &["comment-draft"]);
    };
    cx.simulate_keystrokes("c");
    visible(cx);
    cx.simulate_keystrokes("a enter b enter c");
    visible(cx);
    cx.update(|_, c| assert_eq!(draft(app.read(c)).body, "a\nb\nc"));
    cx.simulate_resize(size(px(780.), px(520.)));
    visible(cx);
    cx.simulate_keystrokes("tab shift-tab");
    visible(cx);
    cx.simulate_keystrokes("space / enter tab");
    cx.update(|w, c| {
        assert!(
            app.read(c)
                .composer
                .table_columns_input
                .read(c)
                .focus_handle(c)
                .is_focused(w)
        )
    });
    cx.simulate_keystrokes("escape");
    visible(cx);
    cx.simulate_keystrokes("d");
    cx.update(|_, c| {
        assert_eq!(
            app.read(c).composer.comment_slash,
            Some(SlashMenu::Commands)
        )
    });
    cx.simulate_keystrokes("escape space d");
    visible(cx);
    cx.simulate_keystrokes("shift-tab");
    let body = cx.update(|w, c| {
        w.render_frame(c);
        let editor = &app.read(c).composer;
        assert!(editor.toolbar_focus.contains_focused(w, c));
        editor.body_scroll.bounds()
    });
    inside(cx, body, &["comment-toolbar"]);
}

#[gpui_kit::test]
fn composer_reveals_each_toolbar_stop_after_scrolling_to_notes(cx: &mut TestAppContext) {
    let (app, cx) = annotated_range(cx, true);
    cx.simulate_keystrokes("c");
    cx.simulate_resize(size(px(900.), px(460.)));
    cx.simulate_keystrokes("t e s t shift-tab");
    let focused = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            w.render_frame(c);
            assert!(app.read(c).composer.toolbar_focus.contains_focused(w, c));
            w.focused(c).unwrap()
        })
    };
    let body = cx.update(|_, c| app.read(c).composer.body_scroll.bounds());
    let write = focused(cx);
    inside(cx, body, &["comment-mode-0"]);
    let mut wheel_then_tab = |previous, key, name| {
        cx.simulate_event(gpui_kit::ScrollEvent {
            position: body.center(),
            delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(360.))),
            ..Default::default()
        });
        assert_eq!(focused(cx), previous);
        assert!(cx.debug_bounds(name).unwrap().bottom() > body.bottom());
        press(cx, key);
        let current = focused(cx);
        assert_ne!(current, previous);
        // The focus ring extends three pixels past the control.
        inside(cx, body.inset(px(3.)), &[name]);
        current
    };
    let slash = wheel_then_tab(write, "shift-tab", "comment-slash");
    let checklist = wheel_then_tab(slash.clone(), "shift-tab", "comment-format-9");
    assert_eq!(wheel_then_tab(checklist, "tab", "comment-slash"), slash);
    press(cx, "enter");
    cx.update(|_, c| {
        let a = app.read(c);
        assert_eq!(a.composer.comment_slash, Some(SlashMenu::Commands));
        assert_eq!(draft(a).body, "test");
    });
}

#[gpui_kit::test]
fn composer_upward_selection_includes_all_notes_and_keeps_the_field_above_the_warning(
    cx: &mut TestAppContext,
) {
    let (app, cx) = annotated_range(cx, false);
    cx.simulate_keystrokes("c h i");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let d = draft(a).clone();
            assert_eq!((d.start_line, d.line), (6, 9));
            assert_eq!(a.line_context.as_ref().unwrap().end.line, 6);
            a.finish_draft_save(
                &d.snapshot,
                &d.id,
                d.version,
                a.draft_saves[&d.id].generation,
                Err("Draft store operation failed: test write failure".into()),
            );
            c.notify();
        });
        w.render_frame(c);
    });
    let mut bottom = px(0.);
    for name in [
        "line-note-0",
        "line-note-1",
        "line-note-2",
        "line-note-3",
        "comment-toolbar",
        "comment-draft",
        "line-save-failed",
    ] {
        let bounds = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert!(
            bounds.top() >= bottom,
            "{name} at {bounds:?} overlaps previous bottom {bottom:?}"
        );
        assert!(bounds.size.height > px(0.));
        bottom = bounds.bottom();
    }
    let body = cx.update(|_, c| app.read(c).composer.body_scroll.bounds());
    inside(cx, body, &["comment-draft"]);
    let field = cx.debug_bounds("comment-draft").unwrap();
    assert!(
        field.size.height >= crate::design::TEXT_AREA_HEIGHT - crate::design::ROW_HEIGHT_TWO_LINE
    );
    assert!(
        cx.debug_bounds("comment-toolbar").unwrap().size.height
            >= crate::design::CONTROL_HEIGHT * 2.
    );
    assert!(
        bottom > cx.debug_bounds("draft-status").unwrap().top(),
        "the content needs scrolling"
    );
    let form = cx.debug_bounds("line-comment").unwrap();
    cx.simulate_event(gpui_kit::ScrollEvent {
        position: form.center(),
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-300.))),
        ..Default::default()
    });
    cx.update(|w, c| w.render_frame(c));
    inside(cx, form, &["comment-draft", "line-save-failed"]);
    let warning = cx.debug_bounds("line-save-failed").unwrap();
    assert!(cx.debug_bounds("comment-draft").unwrap().bottom() < warning.top());
    assert!(warning.bottom() < cx.debug_bounds("draft-status").unwrap().top());
    inside(cx, body, &["comment-draft", "line-save-failed"]);
    cx.simulate_resize(size(px(780.), px(520.)));
    cx.simulate_keystrokes("tab");
    let body = cx.update(|w, c| {
        w.render_frame(c);
        let editor = &app.read(c).composer;
        assert!(editor.retry_focus.is_focused(w));
        editor.body_scroll.bounds()
    });
    inside(cx, body, &["line-save-failed"]);
}
