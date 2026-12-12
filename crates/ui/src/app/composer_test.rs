mod handoff;
mod pickers;
mod targets;

use super::{
    Panel, Workbench,
    rich_ownership_test::{opened, rooted_workbench},
};
use crate::{commands, comment_editor::SlashMenu};
use diffz_core::domain::{Draft, Side, SourcePoint, ThreadComment};
use gpui_kit::{
    Bounds, Entity, Focusable, Pixels, TestAppContext, VisualTestContext, point, px, size,
    test::TestWindowExt,
};

fn compose(cx: &mut TestAppContext, inspector: f32) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        let review = opened("src/review.rs", "new");
        let target = SourcePoint {
            snapshot: review.snapshot.id.clone(),
            file: review.snapshot.patch.files[0].id.clone(),
            side: Side::Right,
            line: 1,
            byte_column: 0,
        };
        app.update(cx, |a, cx| {
            a.install(review, vec![], cx);
            a.showing_home = false;
            a.files_visible = true;
            a.inspector_visible = true;
            a.preferred_widths.overview = inspector;
            a.viewport
                .as_ref()
                .unwrap()
                .borrow_mut()
                .select_source_line(target);
            a.diff_focus.focus(window, cx);
        });
        window.render_frame(cx);
    });
    cx.simulate_keystrokes("c");
    cx.update(|w, c| w.render_frame(c));
    (app, cx)
}

fn inside(cx: &mut VisualTestContext, outer: Bounds<Pixels>, names: &[&'static str]) {
    for &name in names {
        let b = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert!(
            b.size.width > px(0.)
                && b.size.height > px(0.)
                && b.left() >= outer.left()
                && b.right() <= outer.right()
                && b.top() >= outer.top()
                && b.bottom() <= outer.bottom(),
            "{name}: {b:?} outside {outer:?}"
        );
    }
}

// GPUI activates a focused button on release, not on key down.
fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse(key).unwrap(),
    });
}

fn draft(a: &Workbench) -> &Draft {
    &a.active.as_ref().unwrap().drafts[0]
}

#[gpui_kit::test]
fn composer_table_tab_and_space_cannot_discard_the_saved_draft(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("k e e p space t h i s space /");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let d = draft(a).clone();
            assert_eq!(d.body, "keep this /");
            let generation = a.draft_saves[&d.id].generation;
            a.finish_draft_save(&d.snapshot, &d.id, d.version, generation, Ok(d.version));
            c.notify();
        });
        w.render_frame(c);
    });
    cx.simulate_keystrokes("enter");
    cx.update(|w, c| w.render_frame(c));
    for width in [400., 280.] {
        cx.update(|w, c| {
            app.update(c, |a, c| {
                a.preferred_widths.overview = width;
                c.notify();
            });
            w.render_frame(c);
        });
        let form = cx.debug_bounds("line-comment").unwrap();
        assert!(form.right() <= cx.debug_bounds("inspector-overlay").unwrap().left());
        if width == 400. {
            let bottom = cx.update(|_, c| {
                let a = app.read(c);
                let v = a.viewport.as_ref().unwrap().borrow();
                v.source_row_bounds(
                    v.last.as_ref().unwrap(),
                    &a.line_context.as_ref().unwrap().end,
                )
                .unwrap()
                .bottom()
            });
            assert_eq!(form.top(), bottom + crate::design::ANCHORED_GAP);
            assert!(form.bottom() <= px(576.));
        }
        inside(cx, form, &["comment-slash-menu"]);
        let menu = cx.debug_bounds("comment-slash-menu").unwrap();
        inside(cx, menu, &["comment-menu-rows"]);
        let rows = cx.debug_bounds("comment-menu-rows").unwrap();
        inside(
            cx,
            rows,
            &[
                "comment-menu-back",
                "comment-table-grid",
                "columns",
                "rows",
                "table-more-0",
                "table-more-1",
                "insert-table",
            ],
        );
        assert!(cx.debug_bounds("discard-line").is_none());
        assert!(cx.debug_bounds("done-line").is_none());
        assert!(
            cx.debug_bounds("insert-table").unwrap().top()
                > cx.debug_bounds("comment-table-grid").unwrap().bottom()
        );
    }
    for key in [
        "tab",
        "space",
        "space",
        "shift-tab",
        "shift-tab",
        "shift-tab",
        "tab",
        "tab",
        "tab",
    ] {
        press(cx, key);
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            assert!(a.composer.menu_focus.contains_focused(w, c), "{key}");
            assert_eq!(a.composer.comment_slash, Some(SlashMenu::Table));
            assert!(a.discard_candidate.is_none());
            assert_eq!(draft(a).body, "keep this /");
            assert!(draft(a).is_saved());
        });
    }
    cx.simulate_resize(size(px(780.), px(520.)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.preferred_widths.overview = 520.;
            c.notify();
        });
        w.render_frame(c);
    });
    let overlay = cx.debug_bounds("inspector-overlay").unwrap();
    assert_eq!(overlay.size.width, px(351.));
    let form = cx.debug_bounds("line-comment").unwrap();
    assert!(form.right() <= overlay.left());
    inside(cx, form, &["comment-slash-menu"]);
    let rows = cx.debug_bounds("comment-menu-rows").unwrap();
    inside(cx, rows, &["columns", "rows", "insert-table"]);
    cx.simulate_keystrokes("escape");
    cx.update(|w, c| {
        w.render_frame(c);
        assert!(
            app.read(c)
                .composer
                .draft_input
                .read(c)
                .focus_handle(c)
                .is_focused(w)
        );
    });
}

#[gpui_kit::test]
fn composer_table_fits_across_the_inspector_breakpoint_after_panel_clamping(
    cx: &mut TestAppContext,
) {
    let (app, cx) = compose(cx, 800.);
    cx.simulate_resize(size(px(1810.), px(950.)));
    cx.simulate_keystrokes("/ enter shift-tab");
    cx.update(|w, c| w.render_frame(c));
    let path_width = cx.debug_bounds("heading-path").unwrap().size.width;
    // Each case starts with the same wide inspector. Its docked limit also
    // reserves space for the file panel, unlike its floating limit.
    for (width, files, inspector, panel_width, card_width) in [
        (1136., 282., true, 511.2, 326.8),
        (1101., 282., true, 487., 598.),
        (1100., 282., true, 486., 598.),
        (1099., 282., true, 494.55, 588.45),
        (900., 282., true, 405., 479.),
        (900., 282., false, 800., 602.),
        (900., 0., false, 800., 680.),
        (780., 810., true, 351., 413.),
        (1360., 282., true, 612., 450.),
    ] {
        cx.simulate_resize(size(px(width), px(620.)));
        cx.update(|w, c| {
            app.update(c, |a, c| {
                a.files_visible = files > 0.;
                a.preferred_widths.files = files;
                a.preferred_widths.overview = 800.;
                a.inspector_visible = inspector;
                c.notify();
            });
            w.render_frame(c);
            let a = app.read(c);
            assert!(
                (a.overview_width - panel_width).abs() < 0.01,
                "window {width}"
            );
            assert!(
                a.composer
                    .table_rows_input
                    .read(c)
                    .focus_handle(c)
                    .is_focused(w)
            );
        });
        let form = cx.debug_bounds("line-comment").unwrap();
        let snapped = cx.update(|w, _| w.pixel_snap(px(card_width)));
        assert_eq!(form.size.width, snapped, "window {width}");
        if inspector {
            assert!(form.right() <= px(width - panel_width));
        }
        assert!(form.left() >= px(8.) && form.right() <= px(width - 8.));
        assert_eq!(
            cx.debug_bounds("heading-path").unwrap().size.width,
            path_width
        );
        inside(cx, form, &["comment-slash-menu"]);
        let rows = cx.debug_bounds("comment-menu-rows").unwrap();
        inside(
            cx,
            rows,
            &[
                "comment-menu-back",
                "comment-table-grid",
                "columns",
                "rows",
                "insert-table",
            ],
        );
        assert!(cx.debug_bounds("discard-line").is_none());
    }
}

#[gpui_kit::test]
fn composer_table_cycles_enabled_controls_and_activates_the_focused_one(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("/ enter");
    let stops = cx.update(|w, c| {
        w.render_frame(c);
        let editor = &app.read(c).composer;
        let buttons = &editor.table_buttons;
        [
            editor.menu_back.clone(),
            buttons.fewer[0].clone(),
            editor.table_columns_input.read(c).focus_handle(c),
            buttons.more[0].clone(),
            buttons.fewer[1].clone(),
            editor.table_rows_input.read(c).focus_handle(c),
            buttons.more[1].clone(),
            buttons.insert.clone(),
        ]
    });
    let step = |cx: &mut VisualTestContext, key, index: usize| {
        press(cx, key);
        cx.update(|w, c| {
            w.render_frame(c);
            assert!(
                stops[index].is_focused(w),
                "{key} should reach stop {index}"
            );
            assert!(app.read(c).discard_candidate.is_none());
        });
        assert!(cx.debug_bounds("discard-line").is_none());
    };
    for index in [2, 3, 4, 5, 6, 7, 0, 1, 2] {
        step(cx, "tab", index);
    }
    for index in [1, 0, 7, 6, 5, 4, 3, 2] {
        step(cx, "shift-tab", index);
    }
    cx.simulate_keystrokes("end backspace");
    for index in [3, 4, 5, 6, 0] {
        step(cx, "tab", index);
    }
    step(cx, "shift-tab", 6);
    step(cx, "tab", 0);
    press(cx, "enter");
    cx.update(|w, c| {
        w.render_frame(c);
        assert_eq!(
            app.read(c).composer.comment_slash,
            Some(SlashMenu::Commands)
        );
    });
    cx.simulate_keystrokes("enter");
    step(cx, "shift-tab", 5);
    step(cx, "tab", 6);
    step(cx, "space", 6);
    cx.update(|_, c| assert_eq!(app.read(c).composer.table_rows, 3));
    step(cx, "tab", 7);
    press(cx, "enter");
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.composer.comment_slash.is_none());
        assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
        assert!(draft(a).body.contains("Column 3"));
        assert_eq!(draft(a).body.lines().count(), 5);
    });
}

#[gpui_kit::test]
fn composer_format_from_preview_keeps_workbench_shortcuts_and_escape_in_the_form(
    cx: &mut TestAppContext,
) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("h i");
    for (name, preview) in [("comment-mode-1", true), ("comment-format-1", false)] {
        let at = cx.debug_bounds(name).unwrap().center();
        cx.simulate_click(at, Default::default());
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            assert_eq!(a.composer.comment_preview, preview);
            assert!(a.panel_focus.contains_focused(w, c));
        });
    }
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-i cmd-b tab"
    } else {
        "ctrl-i ctrl-b tab"
    });
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.files_visible && a.inspector_visible);
        assert!(a.panel_focus.contains_focused(w, c));
        assert!(draft(a).body.contains("****"));
    });
    cx.simulate_keystrokes("escape");
    cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
}

#[gpui_kit::test]
fn composer_failed_save_blocks_discard_through_dismissal_and_stale_completions(
    cx: &mut TestAppContext,
) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("h i");
    let (d, generation) = cx.update(|w, c| {
        let result = app.update(c, |a, c| {
            let d = draft(a).clone();
            let generation = a.draft_saves[&d.id].generation;
            assert!(a.draft_pending(&d));
            a.discard_selected(c);
            assert!(a.discard_candidate.is_none());
            a.finish_draft_save(
                &d.snapshot,
                &d.id,
                d.version,
                generation,
                Err("Disk full".into()),
            );
            a.status = "Another message.".into();
            assert!(a.footer_status().contains("Disk full"));
            assert!(!a.draft_pending(&d));
            let mut other = d.clone();
            other.id.0.push_str("-other");
            a.active.as_mut().unwrap().drafts.push(other.clone());
            a.save_draft(other.clone(), c);
            assert!(a.draft_error(&other).is_none());
            a.finish_draft_save(
                &other.snapshot,
                &other.id,
                other.version,
                a.draft_saves[&other.id].generation,
                Ok(other.version),
            );
            assert!(a.footer_status().contains("Disk full"));
            c.notify();
            (d, generation)
        });
        w.render_frame(c);
        result
    });
    for width in [280., 400.] {
        cx.update(|w, c| {
            app.update(c, |a, c| {
                a.preferred_widths.overview = width;
                c.notify();
            });
            w.render_frame(c);
        });
        let discard = cx.debug_bounds("discard-line").unwrap();
        cx.simulate_click(discard.center(), Default::default());
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            assert!(a.discard_candidate.is_none());
            assert!(!a.busy && !draft(a).is_saved());
            assert!(a.draft_error(draft(a)).unwrap().contains("Disk full"));
        });
        let form = cx.debug_bounds("line-comment").unwrap();
        assert!(form.right() <= cx.debug_bounds("inspector-overlay").unwrap().left());
        inside(
            cx,
            form,
            &[
                "discard-line",
                "retry-line-save",
                "done-line",
                "draft-status",
            ],
        );
        let status = cx.debug_bounds("draft-status").unwrap();
        assert!(status.size.height <= px(16.));
        assert!(status.bottom() < cx.debug_bounds("discard-line").unwrap().top());
        cx.simulate_keystrokes("escape");
        cx.update(|w, c| {
            w.render_frame(c);
            assert!(app.read(c).discard_candidate.is_none());
        });
        cx.simulate_keystrokes("c");
        cx.update(|w, c| {
            w.render_frame(c);
            assert!(app.read(c).footer_status().contains("Disk full"));
        });
    }
    let retry = cx.debug_bounds("retry-line-save").unwrap().center();
    cx.simulate_click(retry, Default::default());
    cx.update(|_, c| {
        app.update(c, |a, c| {
            assert!(a.draft_pending(&d));
            let next = a.draft_saves[&d.id].generation;
            assert!(next > generation);
            a.finish_draft_save(&d.snapshot, &d.id, d.version, generation, Ok(d.version));
            assert!(a.footer_status().contains("Disk full"));
            a.edit_draft("later".into(), c);
            a.finish_draft_save(&d.snapshot, &d.id, d.version, next, Err("stale".into()));
            assert!(a.footer_status().contains("Disk full"));
            let latest = draft(a).version;
            let current = a.draft_saves[&d.id].generation;
            a.finish_draft_save(&d.snapshot, &d.id, latest, current, Ok(latest));
            assert!(draft(a).is_saved());
            assert!(a.draft_error(draft(a)).is_none());
            assert!(!a.footer_status().contains("Disk full"));
            a.discard_selected(c);
            assert_eq!(a.discard_candidate.as_ref(), Some(&d.id));
            a.edit_draft("one more edit".into(), c);
            assert!(a.discard_candidate.is_none());
        })
    });
}

#[gpui_kit::test]
fn composer_tab_reaches_remove_and_keeps_the_next_reply_in_view(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    cx.update(|_, c| {
        app.update(c, |a, _| {
            a.settings.saved_replies = (1..=30)
                .map(|i| diffz_core::domain::SavedReply {
                    title: format!("Stop {i}"),
                    body: format!("Check stop {i}."),
                })
                .collect();
        })
    });
    cx.simulate_keystrokes("h i space / down down enter up tab");
    cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        assert_eq!(a.composer.comment_slash, Some(SlashMenu::Replies));
        assert!(a.composer.menu_focus.contains_focused(w, c));
    });
    let menu = cx.debug_bounds("comment-menu-rows").unwrap();
    inside(cx, menu, &["remove-reply-29"]);
    assert!(cx.debug_bounds("discard-line").is_none());
    for (key, name) in [
        ("tab", "comment-menu-back"),
        ("shift-tab", "remove-reply-29"),
    ] {
        press(cx, key);
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            let index = if key == "tab" { 0 } else { 30 };
            assert!(a.composer.reply_controls[index].is_focused(w));
            assert_eq!(a.composer.comment_slash_index, index);
            assert_eq!(
                a.composer.reply_cursor(w, true),
                (index != 0).then_some(index)
            );
        });
        let rows = cx.debug_bounds("comment-menu-rows").unwrap();
        inside(cx, rows, &[name]);
    }
    for (key, count, name) in [
        ("space", 29, "remove-reply-28"),
        ("enter", 28, "remove-reply-27"),
    ] {
        if key == "enter" {
            cx.simulate_keystrokes("shift-tab");
            cx.update(|w, c| w.render_frame(c));
        }
        press(cx, key);
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            assert_eq!(a.settings.saved_replies.len(), count);
            assert_eq!(a.composer.comment_slash_index, count);
            assert_eq!(a.composer.comment_slash, Some(SlashMenu::Replies));
            assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
            assert_eq!(draft(a).body, "hi /");
        });
        let rows = cx.debug_bounds("comment-menu-rows").unwrap();
        inside(cx, rows, &[name]);
    }
    cx.simulate_keystrokes("enter");
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(a.composer.comment_slash.is_none());
        assert_eq!(a.settings.saved_replies.len(), 28);
        assert!(draft(a).body.ends_with("Check stop 28."));
    });
    cx.simulate_keystrokes("space / down down enter enter");
    cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        assert_eq!(a.composer.comment_slash, Some(SlashMenu::Replies));
        assert_eq!(a.settings.saved_replies.len(), 29);
        assert_eq!(a.composer.comment_slash_index, 29);
    });
    let rows = cx.debug_bounds("comment-menu-rows").unwrap();
    inside(cx, rows, &["remove-reply-28"]);
}

#[gpui_kit::test]
fn composer_marker_focus_and_both_escape_actions(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    let marker = cx.update(|window, cx| {
        let mut review = opened("a.rs", "new");
        review.snapshot.comments.push(ThreadComment {
            id: 1,
            root_id: 1,
            path: "a.rs".into(),
            side: Some(Side::Right),
            line: Some(1),
            start_line: None,
            start_side: None,
            gitlab_refs: None,
            file_level: None,
            body: "Is this intended?".into(),
            author: "Demo".into(),
            commit_id: String::new(),
            created_at: None,
        });
        app.update(cx, |a, cx| {
            a.install(review, vec![], cx);
            a.showing_home = false;
            a.inspector_visible = true;
            a.preferred_widths.overview = 280.;
            a.diff_focus.focus(window, cx);
        });
        window.render_frame(cx);
        let view = app.read(cx).viewport.as_ref().unwrap().borrow();
        let frame = view.last.as_ref().unwrap();
        let row = frame
            .rows
            .iter()
            .find(|r| r.row.cells.iter().any(|cell| cell.side == Side::Right))
            .unwrap();
        frame.bounds.origin + point(px(row.row.cells[0].gutter - 40.), px(row.y + 5.))
    });
    cx.simulate_click(marker, Default::default());
    cx.update(|window, cx| {
        window.render_frame(cx);
        let a = app.read(cx);
        assert_eq!(a.composer.reading_threads, [1]);
        assert!(a.panel_focus.is_focused(window));
    });
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        assert!(app.read(cx).panel == Panel::None);
        assert!(app.read(cx).diff_focus.is_focused(window));
        window.render_frame(cx);
    });
    cx.simulate_keystrokes("c");
    cx.update(|window, cx| {
        window.render_frame(cx);
        let a = app.read(cx);
        assert!(a.composer.reading_threads.is_empty());
        assert!(
            a.composer
                .draft_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    cx.simulate_keystrokes("tab");
    cx.update(|window, cx| {
        let a = app.read(cx);
        assert!(a.panel_focus.contains_focused(window, cx));
        assert!(
            !a.composer
                .draft_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        assert!(a.composer.draft_input.read(cx).value().is_empty());
    });
    for in_input in [false, true] {
        cx.update(|window, cx| {
            app.update(cx, |a, cx| {
                a.composer.comment_slash = Some(SlashMenu::Table);
                if in_input {
                    a.composer
                        .table_rows_input
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                } else {
                    a.panel_focus.focus(window, cx);
                }
                cx.notify();
            });
            window.render_frame(cx);
        });
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            assert!(a.panel == Panel::Line);
            assert!(a.composer.comment_slash.is_none());
            assert!(
                a.composer
                    .draft_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
    }
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        assert!(app.read(cx).panel == Panel::None);
        assert!(app.read(cx).diff_focus.is_focused(window));
    });
}
