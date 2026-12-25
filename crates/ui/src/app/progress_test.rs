use super::{
    Panel, Workbench,
    rich_ownership_test::{opened, rooted_workbench},
};
use crate::commands::{self, Command};
use diffz_core::review_details::{Release, ReleaseFile};
use gpui_kit::{Focusable, TestAppContext, test::TestWindowExt};

fn install(app: &mut Workbench, cx: &mut gpui_kit::Context<Workbench>) {
    let mut source = opened("a.rs", "a");
    for name in ["b.rs", "c.rs", "d.txt"] {
        source.snapshot.patch.files.extend(
            opened(name, "next\n@@ -30 +30 @@\n-before\n+after")
                .snapshot
                .patch
                .files,
        );
    }
    source.snapshot.overview.releases.push(Release {
        tag: Some("v1".into()),
        commit: "1".into(),
        date: None,
        commits: 1,
        files: vec![ReleaseFile {
            path: "c.rs".into(),
            additions: 1,
            deletions: 1,
            previous: None,
        }],
        notes: None,
        url: None,
        shas: vec![],
    });
    app.install(source, vec![], cx);
    app.files_visible = true;
}

fn selected(app: &Workbench) -> String {
    let v = app.viewport.as_ref().unwrap().borrow();
    v.snapshot.file(&v.file).unwrap().display_path()
}

// TestWindowExt::press draws a frame on both sides of each key.
pub(super) fn send_key(w: &mut gpui_kit::Window, cx: &mut gpui_kit::App, key: &str) {
    use gpui_kit::{InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};
    let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).unwrap();
    w.dispatch_event(
        KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        }
        .to_platform_input(),
        cx,
    );
    w.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
}

#[gpui_kit::test]
fn tree_cursor_does_not_need_a_paint_between_key_downs(cx: &mut TestAppContext) {
    use gpui_kit::{KeyDownEvent, Keystroke};
    let (view, cx) = rooted_workbench(cx);
    cx.update(|w, cx| {
        view.update(cx, |app, cx| {
            install(app, cx);
            app.browser.focus.focus(w, cx);
            app.browser.hide_reviewed = true;
        });
        w.render_frame(cx);
        // GPUI can draw a dirty window inside dispatch_event. Keep these
        // downs in one update to exercise the handler without that redraw.
        view.update(cx, |app, cx| {
            for key in ["down", "space", "enter"] {
                app.handle_keys(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    w,
                    cx,
                );
            }
            assert_eq!(app.active.as_ref().unwrap().progress, (1, 4));
            assert_eq!(selected(app), "c.rs");
            assert!(app.diff_focus.is_focused(w));
        });
    });
}

#[gpui_kit::test]
fn tree_down_and_activate_in_one_batch(cx: &mut TestAppContext) {
    batch(cx, "down", "enter");
    batch(cx, "down", "space");
}

#[gpui_kit::test]
fn tree_show_and_activate_in_one_batch(cx: &mut TestAppContext) {
    let show = if cfg!(target_os = "macos") {
        "cmd-b"
    } else {
        "ctrl-b"
    };
    batch(cx, show, "enter");
    batch(cx, show, "space");
}

#[gpui_kit::test]
fn tree_hide_reviewed_and_open_successor_in_one_batch(cx: &mut TestAppContext) {
    batch(cx, "space", "enter");
}

fn batch(cx: &mut TestAppContext, first: &str, second: &str) {
    cx.update(commands::bind);
    let (view, cx) = rooted_workbench(cx);
    cx.update(|w, cx| {
        view.update(cx, |app, cx| {
            install(app, cx);
            if first.ends_with("-b") {
                app.files_visible = false;
                app.browser.cursor = 1;
                app.diff_focus.focus(w, cx);
            } else {
                app.browser.hide_reviewed = first == "space";
                app.browser.focus.focus(w, cx);
            }
        });
        w.render_frame(cx);
        send_key(w, cx, first);
        send_key(w, cx, second);
        let app = view.read(cx);
        assert!(app.files_visible);
        let active = app.active.as_ref().unwrap();
        assert_eq!(
            active.progress,
            (usize::from([first, second].contains(&"space")), 4)
        );
        if second == "space" {
            assert!(
                active
                    .view
                    .preferences
                    .reviewed(&active.snapshot.patch.files[1].id)
            );
            assert!(app.browser.focus.is_focused(w));
            assert_eq!(selected(app), "c.rs");
        } else {
            assert_eq!(selected(app), "b.rs");
            assert!(app.diff_focus.is_focused(w));
        }
    });
}

#[gpui_kit::test]
fn tree_space_wraps_skips_marks_and_keeps_focus_when_the_last_row_disappears(
    cx: &mut TestAppContext,
) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            install(app, cx);
            app.filter_input
                .update(cx, |input, cx| input.set_value(".rs", window, cx));
            app.filter_files(cx);
            assert_eq!(app.browser.visible_files.len(), 3);
            app.browser.focus.focus(window, cx);
        });
        window.render_frame(cx);
    });
    for (keys, file, count, cursor) in [
        ("space", "b.rs", 1, 1),
        ("end space", "b.rs", 2, 1),
        ("home space", "a.rs", 1, 0),
    ] {
        cx.simulate_keystrokes(keys);
        cx.update(|window, cx| {
            let app = view.read(cx);
            assert!(app.browser.focus.is_focused(window));
            assert_eq!(selected(app), file);
            assert_eq!(app.active.as_ref().unwrap().progress, (count, 4));
            assert_eq!(app.browser.cursor, cursor);
        });
    }
    cx.update(|_, cx| view.update(cx, |app, cx| app.toggle_hide_reviewed(cx)));
    cx.simulate_keystrokes("space space space");
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            assert!(app.browser.focus.is_focused(window));
            assert_eq!(selected(app), "b.rs");
            assert!(app.browser.rows.is_empty());
            assert_eq!(app.active.as_ref().unwrap().progress, (3, 4));
            app.toggle_reviewed(cx);
            assert_eq!(selected(app), "b.rs");
            assert_eq!(app.browser.visible_files.len(), 1);
            app.toggle_hide_reviewed(cx);
            app.filter_release(Some(0), cx);
            assert_eq!(app.browser.visible_files.len(), 1);
            assert_eq!(app.active.as_ref().unwrap().progress, (2, 4));
        });
    });
}

fn grouped_tree(
    cx: &mut TestAppContext,
) -> (
    gpui_kit::Entity<Workbench>,
    &mut gpui_kit::VisualTestContext,
) {
    use diffz_core::file_tree::RowGroup;
    use gpui_kit::{px, size};

    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1360.), px(900.)));
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            install(app, cx);
            let files = &app.browser.visible_files;
            let groups = (0..9)
                .map(|i| RowGroup {
                    key: format!("\0{i}"),
                    label: format!("Edit {i}"),
                    commit: None,
                    files: vec![if i == 2 || i == 8 {
                        (files[1].clone(), "b.rs".into())
                    } else {
                        (files[0].clone(), "a.rs".into())
                    }],
                })
                .collect();
            app.browser
                .rebuild_grouped(groups, Default::default(), "", Default::default());
            app.browser.focus.focus(window, cx);
        });
        window.render_frame(cx);
        window.press("end", cx);
        window.render_frame(cx);
    });
    (view, cx)
}

fn last_visible(app: &Workbench) -> bool {
    let tree = &app.browser;
    assert_eq!(tree.cursor, 17);
    let viewport = tree.list.viewport_bounds();
    tree.list
        .bounds_for_item(tree.cursor)
        .is_some_and(|row| row.top() >= viewport.top() && row.bottom() <= viewport.bottom())
}

#[gpui_kit::test]
fn tree_resize_reveals_the_same_occurrence(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (view, cx) = grouped_tree(cx);
    cx.update(|_, cx| assert!(last_visible(view.read(cx))));
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        let app = view.read(cx);
        assert!(last_visible(app));
        assert_eq!(selected(app), "a.rs");
    });
}

#[gpui_kit::test]
fn tree_palette_resize_restores_the_same_occurrence(cx: &mut TestAppContext) {
    tree_dialog_return(cx, Command::Palette);
}

#[gpui_kit::test]
fn tree_shortcuts_resize_restores_the_same_occurrence(cx: &mut TestAppContext) {
    tree_dialog_return(cx, Command::Keys);
}

#[gpui_kit::test]
fn tree_open_source_resize_restores_the_same_occurrence(cx: &mut TestAppContext) {
    tree_dialog_return(cx, Command::Open);
}

fn tree_dialog_return(cx: &mut TestAppContext, command: Command) {
    use gpui_kit::{px, size};
    cx.update(commands::bind);
    let (view, cx) = grouped_tree(cx);
    cx.update(|window, cx| {
        assert!(last_visible(view.read(cx)));
        view.update(cx, |app, cx| app.command(command, window, cx));
        window.render_frame(cx);
        assert!(!view.read(cx).browser.focus.is_focused(window));
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        let app = view.read(cx);
        assert!(app.browser.focus.is_focused(window));
        assert!(last_visible(app));
        assert_eq!(selected(app), "a.rs");
        assert_eq!(app.active.as_ref().unwrap().progress, (0, 4));
        window.press("enter", cx);
        assert_eq!(selected(view.read(cx)), "b.rs");
    });
}

#[gpui_kit::test]
fn tree_dialog_return_leaves_a_manual_scroll_alone(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    cx.update(commands::bind);
    let (view, cx) = grouped_tree(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        view.read(cx).browser.list.scroll_to(Default::default());
        window.render_frame(cx);
        assert!(!last_visible(view.read(cx)));
    });
    cx.simulate_keystrokes("f1");
    cx.simulate_resize(size(px(900.), px(600.)));
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        let app = view.read(cx);
        assert!(app.browser.focus.is_focused(window));
        assert_eq!(app.browser.list.logical_scroll_top().item_ix, 0);
        window.press("enter", cx);
        window.render_frame(cx);
        assert!(last_visible(view.read(cx)));
        assert_eq!(selected(view.read(cx)), "b.rs");
        assert!(view.read(cx).diff_focus.is_focused(window));
    });
}

#[gpui_kit::test]
fn tree_resize_leaves_a_manual_scroll_alone(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (view, cx) = grouped_tree(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        view.read(cx).browser.list.scroll_to(Default::default());
        window.render_frame(cx);
        assert!(!last_visible(view.read(cx)));
    });
    cx.simulate_resize(size(px(900.), px(600.)));
    cx.update(|window, cx| {
        window.render_frame(cx);
        assert!(!last_visible(view.read(cx)));
        window.press("space", cx);
        window.render_frame(cx);
        let app = view.read(cx);
        assert_eq!(app.active.as_ref().unwrap().progress, (1, 4));
        assert!(app.browser.focus.is_focused(window));
        assert_eq!(selected(app), "a.rs");
    });
}

#[gpui_kit::test]
fn tree_pointer_entry_does_not_scroll_away_from_the_pressed_file(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (view, cx) = grouped_tree(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.simulate_keystrokes("tab");
    let point = cx.update(|window, cx| {
        let list = view.read(cx).browser.list.clone();
        list.scroll_to(Default::default());
        window.render_frame(cx);
        assert!(!last_visible(view.read(cx)));
        list.bounds_for_item(5).unwrap().center()
    });
    cx.simulate_click(point, Default::default());
    cx.update(|_, cx| assert_eq!(selected(view.read(cx)), "b.rs"));
}

#[gpui_kit::test]
fn tree_click_reveals_and_opens_a_clipped_row(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (view, cx) = grouped_tree(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    let point = cx.update(|window, cx| {
        window.render_frame(cx);
        let tree = &view.read(cx).browser;
        tree.list.scroll_by(px(-1.));
        window.render_frame(cx);
        let tree = &view.read(cx).browser;
        assert!(!last_visible(view.read(cx)));
        tree.list.bounds_for_item(tree.cursor).unwrap().center()
    });
    cx.simulate_click(point, Default::default());
    cx.update(|w, cx| {
        assert_eq!(selected(view.read(cx)), "b.rs");
        assert!(last_visible(view.read(cx)));
        assert!(view.read(cx).diff_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn tree_enter_reveals_and_opens_a_clipped_row(cx: &mut TestAppContext) {
    clipped_activation(cx, "enter");
}

#[gpui_kit::test]
fn tree_space_marks_a_clipped_row_and_advances(cx: &mut TestAppContext) {
    clipped_activation(cx, "space");
}

fn clipped_activation(cx: &mut TestAppContext, key: &'static str) {
    use gpui_kit::{InputEvent, KeyDownEvent, Keystroke, px, size};
    let (view, cx) = grouped_tree(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        window.press("end", cx);
        window.render_frame(cx);
        let tree = &view.read(cx).browser;
        assert!(last_visible(view.read(cx)));
        tree.list.scroll_by(px(-1.));
        window.render_frame(cx);
        assert!(!last_visible(view.read(cx)));
        window.press(key, cx);
        window.render_frame(cx);
        let repeat = || {
            KeyDownEvent {
                keystroke: Keystroke::parse(key).unwrap(),
                is_held: true,
                prefer_character_input: false,
            }
            .to_platform_input()
        };
        window.dispatch_event(repeat(), cx);
        window.render_frame(cx);
        let app = view.read(cx);
        if key == "enter" {
            assert!(app.diff_focus.is_focused(window));
            assert!(last_visible(app));
        } else {
            assert!(app.browser.focus.is_focused(window));
            assert_eq!(selected(app), "a.rs");
        }
        let active = app.active.as_ref().unwrap();
        if key == "space" {
            assert_eq!(active.progress, (1, 4));
            assert!(
                active
                    .view
                    .preferences
                    .reviewed(&app.browser.visible_files[1])
            );
        } else {
            assert_eq!(selected(app), "b.rs");
            assert_eq!(active.progress, (0, 4));
        }
    });
}

#[gpui_kit::test]
fn hiding_the_selected_file_keeps_navigation_and_filter_focus(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (view, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            install(app, cx);
            app.toggle_reviewed(cx);
            app.select_file(app.browser.visible_files[0].clone(), cx);
            app.browser.reviewed_filter_focus.focus(window, cx);
        });
        window.render_frame(cx);
    });
    for hidden in [true, false, true] {
        cx.update(|window, cx| {
            assert!(
                view.read(cx)
                    .browser
                    .reviewed_filter_focus
                    .is_focused(window)
            );
            window.press("enter", cx);
            window.render_frame(cx);
            let app = view.read(cx);
            assert_eq!(app.browser.hide_reviewed, hidden);
            assert!(app.browser.reviewed_filter_focus.is_focused(window));
            assert_eq!(selected(app), "b.rs");
            assert_eq!(app.browser.rows[app.browser.cursor].label, "b.rs");
        });
    }
    cx.update(|window, cx| view.update(cx, |app, cx| app.diff_focus.focus(window, cx)));
    for (key, path) in [
        ("shift-j", "c.rs"),
        ("[", "b.rs"),
        ("]", "c.rs"),
        ("shift-k", "b.rs"),
    ] {
        cx.simulate_keystrokes(key);
        cx.update(|_, cx| assert_eq!(selected(view.read(cx)), path));
    }
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.filter_input
                .update(cx, |input, cx| input.set_value(".rs", window, cx));
            app.filter_release(Some(0), cx);
            assert_eq!(app.browser.visible_files.len(), 1);
            app.filter_release(None, cx);
            assert_eq!(app.status, "Release filter cleared.");
            assert_eq!(app.browser.visible_files.len(), 2);
            assert_eq!(app.active.as_ref().unwrap().progress, (1, 4));
        })
    });
}

#[gpui_kit::test]
fn diff_keys_reenter_results_only_on_navigation_after_finishing_a_filter(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (view, cx) = rooted_workbench(cx);
    for (key, path) in [
        ("shift-j", "b.rs"),
        ("]", "b.rs"),
        ("shift-k", "d.txt"),
        ("[", "d.txt"),
    ] {
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                install(app, cx);
                app.toggle_hide_reviewed(cx);
                app.filter_input
                    .update(cx, |input, cx| input.set_value("a.rs", window, cx));
                app.filter_files(cx);
                app.toggle_reviewed(cx);
                assert!(app.browser.visible_files.is_empty());
                app.diff_focus.focus(window, cx);
            });
            window.render_frame(cx);
        });
        cx.simulate_keystrokes(key);
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                assert_eq!(selected(app), "a.rs");
                app.filter_input.read(cx).focus_handle(cx).focus(window, cx);
                app.filter_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                app.filter_files(cx);
            });
        });
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                assert_eq!(app.browser.visible_files.len(), 3);
                assert_eq!(selected(app), "a.rs");
                app.diff_focus.focus(window, cx);
            });
            window.render_frame(cx);
        });
        cx.simulate_keystrokes(key);
        cx.update(|_, cx| {
            let app = view.read(cx);
            assert_eq!(selected(app), path, "{key}");
            assert_eq!(app.browser.rows[app.browser.cursor].label, path);
            assert_eq!(app.active.as_ref().unwrap().progress, (1, 4));
        });
    }
}

#[gpui_kit::test]
fn the_last_mark_retires_the_hovered_action(cx: &mut TestAppContext) {
    use gpui_kit::{px, size, test::TestWindowExt};
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.install(opened("only.rs", "text"), vec![], cx);
            app.files_visible = true;
            app.toggle_hide_reviewed(cx);
            app.reviewed_focus.focus(window, cx);
        });
        window.render_frame(cx);
    });
    let pointer = cx.update(|w, _| w.find("mark-reviewed").bounds().center());
    let mark = "tooltip-Mark reviewed and go to the next unreviewed file";
    let undo = "tooltip-Mark this file unreviewed";
    for (current, stale, count) in [(mark, undo, 1), (undo, mark, 0)] {
        cx.simulate_mouse_move(pointer, None, Default::default());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        assert!(cx.debug_bounds(current).is_some(), "{current}");
        assert!(cx.debug_bounds(stale).is_none());
        cx.update(|window, cx| {
            window.press("enter", cx);
            window.render_frame(cx);
            let app = view.read(cx);
            assert!(app.reviewed_focus.is_focused(window));
            assert_eq!(app.active.as_ref().unwrap().progress, (count, 1));
        });
        assert!(cx.debug_bounds(current).is_none(), "{current}");
    }
}

#[gpui_kit::test]
fn a_pressed_control_keeps_its_tooltip_away_until_the_pointer_leaves(cx: &mut TestAppContext) {
    use gpui_kit::{point, px, size, test::TestWindowExt};
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.install(opened("only.rs", "text"), vec![], cx);
        });
        window.render_frame(cx);
    });
    let pointer = cx.update(|w, _| w.find("mark-reviewed").bounds().center());
    let shown = |cx: &mut gpui_kit::VisualTestContext, at| {
        cx.simulate_mouse_move(at, None, Default::default());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        [
            "tooltip-Mark reviewed and go to the next unreviewed file",
            "tooltip-Mark this file unreviewed",
        ]
        .into_iter()
        .any(|tip| cx.debug_bounds(tip).is_some())
    };
    let beside = pointer + point(px(1.), px(0.));
    assert!(shown(cx, pointer));
    cx.simulate_click(pointer, Default::default());
    assert!(!shown(cx, beside));
    assert!(!shown(cx, point(px(450.), px(500.))));
    assert!(shown(cx, pointer));
}

#[gpui_kit::test]
fn the_tree_follows_a_file_opened_from_elsewhere(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|_, cx| {
        view.update(cx, |app, cx| {
            let mut review = opened("a.rs", "a");
            review
                .snapshot
                .patch
                .files
                .extend(opened("b.rs", "b").snapshot.patch.files);
            let last = review.snapshot.patch.files[1].id.clone();
            app.install(review, vec![], cx);
            assert_eq!(app.browser.rows[app.browser.cursor].label, "a.rs");
            app.select_file(last, cx);
            assert_eq!(app.browser.rows[app.browser.cursor].label, "b.rs");
        })
    });
}

#[gpui_kit::test]
fn advancing_into_a_collapsed_folder_reveals_the_next_file(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|_, cx| {
        view.update(cx, |app, cx| {
            let mut review = opened("a.rs", "a");
            for path in ["src/b.rs", "src/c.rs"] {
                review
                    .snapshot
                    .patch
                    .files
                    .extend(opened(path, "new").snapshot.patch.files);
            }
            app.browser.collapsed.insert("src".into());
            app.install(review, vec![], cx);
            assert_eq!(app.browser.rows.len(), 2);
            assert_eq!(app.active.as_ref().unwrap().progress, (0, 3));
            app.toggle_reviewed(cx);
            assert_eq!(selected(app), "src/b.rs");
            assert_eq!(app.browser.rows[app.browser.cursor].label, "b.rs");
        })
    });
}

#[gpui_kit::test]
fn restoring_a_selection_and_resuming_from_home_do_not_queue_a_view_write(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|_, cx| {
        view.update(cx, |app, cx| {
            let mut saved = opened("a.rs", "a");
            saved
                .snapshot
                .patch
                .files
                .extend(opened("b.rs", "b").snapshot.patch.files);
            let id = saved.snapshot.id.clone();
            saved.view.revision = 6;
            saved.view.selected_file = Some(saved.snapshot.patch.files[1].id.clone());
            saved
                .view
                .preferences
                .toggle_reviewed(&saved.snapshot.patch.files[0].id);
            app.install(saved, vec![], cx);
            assert!(!app.unsaved());
            app.showing_home = true;
            let request = diffz_core::provider::OpenRequest::Fixture("demo".into());
            app.last_request = Some(request.clone());
            app.offered = Some(super::RevisionOffer {
                opened: opened("new.rs", "new"),
                reports: vec![],
                progress: None,
            });
            app.open(diffz_core::provider::OpenRequest::Resume(id), false, cx);
            assert!(!app.loading && !app.showing_home && app.offered.is_some());
            assert_eq!(app.last_request, Some(request));
            assert_eq!(selected(app), "b.rs");
            assert_eq!(app.browser.cursor, 1);
            let active = app.active.as_ref().unwrap();
            assert_eq!(active.view.revision, 6);
            assert_eq!(active.progress, (1, 2));
            assert!(app.view_task.is_none());
        })
    });
}

#[gpui_kit::test]
fn filtered_file_commands_do_not_move_the_reader_under_home(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            install(app, cx);
            app.filter_input
                .update(cx, |input, cx| input.set_value("b.rs", window, cx));
            app.filter_files(cx);
            assert_eq!(app.browser.visible_files.len(), 1);
            app.command(Command::Home, window, cx);
            app.command(Command::Palette, window, cx);
            for command in [Command::NextFile, Command::PreviousFile] {
                assert!(app.command_blocked(command).is_some());
                app.command(command, window, cx);
                assert_eq!(selected(app), "a.rs");
                assert!(app.view_task.is_none());
            }
            app.command(Command::Cancel, window, cx);
            app.command(Command::Cancel, window, cx);
            assert!(app.command_blocked(Command::NextFile).is_none());
            app.command(Command::NextFile, window, cx);
            assert_eq!(selected(app), "b.rs");
        });
    });
}

#[gpui_kit::test]
fn shift_file_keys_follow_brackets_only_in_the_diff(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (view, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            install(app, cx);
            app.diff_focus.focus(window, cx);
        });
        window.render_frame(cx);
    });
    for (keys, file) in [
        ("shift-j", "b.rs"),
        ("]", "c.rs"),
        ("shift-k", "b.rs"),
        ("[", "a.rs"),
        ("shift-j", "b.rs"),
        ("j", "b.rs"),
        ("k", "b.rs"),
    ] {
        cx.simulate_keystrokes(keys);
        cx.update(|_, cx| assert_eq!(selected(view.read(cx)), file, "{keys}"));
    }
    for (key, status) in [("n", "Hunk 2 of 2"), ("p", "Hunk 1 of 2")] {
        cx.simulate_keystrokes(key);
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).status, status);
            assert_eq!(selected(view.read(cx)), "b.rs");
        });
    }
    let before = cx.update(|_, cx| view.read(cx).viewport.as_ref().unwrap().borrow().wrap);
    cx.simulate_keystrokes("alt-z");
    cx.update(|_, cx| {
        assert_ne!(
            view.read(cx).viewport.as_ref().unwrap().borrow().wrap,
            before
        );
        assert_eq!(selected(view.read(cx)), "b.rs");
    });
    for target in [
        "tree", "overview", "find", "palette", "summary", "filter", "home",
    ] {
        cx.update(|window, cx| {
            view.update(cx, |app, cx| match target {
                "tree" => app.browser.focus.focus(window, cx),
                "filter" => app.filter_input.read(cx).focus_handle(cx).focus(window, cx),
                "overview" => app.command(Command::Inspector, window, cx),
                "find" => app.command(Command::Find, window, cx),
                "palette" => app.command(Command::Palette, window, cx),
                "summary" => app.command(Command::Preview, window, cx),
                _ => app.command(Command::Home, window, cx),
            });
            window.render_frame(cx);
        });
        for key in ["shift-j", "shift-k", "]", "["] {
            cx.simulate_keystrokes(key);
            cx.update(|_, cx| assert_eq!(selected(view.read(cx)), "b.rs", "{target}: {key}"));
        }
        if target == "home" {
            cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    app.home.nav = crate::home::state::HomeNav::Continue;
                    app.home.focus.focus(window, cx);
                    app.recent = ["a", "b"]
                        .map(|id| {
                            serde_json::from_value(serde_json::json!({"id": id,"title":id}))
                                .unwrap()
                        })
                        .to_vec();
                    assert_eq!(app.home_rows(cx).len(), 2);
                    cx.notify();
                });
                window.render_frame(cx);
            });
            for (key, index) in [("j", 1), ("k", 0)] {
                cx.simulate_keystrokes(key);
                cx.update(|_, cx| assert_eq!(view.read(cx).home.selected, index));
            }
        }
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                if target == "filter" {
                    assert!(!app.filter_input.read(cx).value().is_empty());
                    app.filter_input
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    app.filter_files(cx);
                }
                if target == "summary" {
                    assert!(app.panel == Panel::Preview);
                    assert!(
                        app.summary_input
                            .read(cx)
                            .focus_handle(cx)
                            .is_focused(window)
                    );
                }
                app.command(Command::Cancel, window, cx);
            })
        });
    }
}

#[gpui_kit::test]
fn hiding_files_keeps_review_actions_anchored_and_navigation_uses_the_filtered_list(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{px, size};
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1160.), px(760.)));
    cx.update(|w, c| {
        view.update(c, |app, c| {
            install(app, c);
            app.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        let actions =
            |w: &gpui_kit::Window| ["mark-reviewed", "preview"].map(|id| w.find(id).bounds());
        let pinned = actions(w);
        assert!(w.try_find("file-navigation").is_none());
        w.click("files", c);
        w.render_frame(c);
        assert_eq!(actions(w), pinned);
        let dock = w.find("file-navigation").bounds();
        assert!(dock.contains(&w.find("next-file").bounds().center()));
        assert!(dock.contains(&w.find("review-progress").bounds().center()));
        assert!(pinned.iter().all(|b| b.bottom() < dock.top()));
        w.click("next-file", c);
        assert_eq!(selected(view.read(c)), "b.rs");
        w.click("previous-file", c);
        assert_eq!(selected(view.read(c)), "a.rs");
        w.click("mark-reviewed", c);
        assert_eq!(view.read(c).active.as_ref().unwrap().progress, (1, 4));
        assert_eq!(selected(view.read(c)), "b.rs");
        w.click("show-files", c);
        w.render_frame(c);
        assert!(view.read(c).files_peek.shown());
        assert!(!view.read(c).files_visible);
        w.click("filter-reviewed", c);
        assert_eq!(view.read(c).tree().visible_files.len(), 3);
        w.click("show-files", c);
        w.render_frame(c);
        assert!(!view.read(c).files_peek.shown());
        w.click("next-file", c);
        assert_eq!(selected(view.read(c)), "c.rs");
        w.click("previous-file", c);
        assert_eq!(selected(view.read(c)), "b.rs");
        w.click("files", c);
        assert!(view.read(c).files_visible);
    });
}

mod reader_controls {
    use super::*;
    use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent, VisualTestContext, px, size};

    fn open(
        cx: &mut TestAppContext,
        files: bool,
    ) -> (gpui_kit::Entity<Workbench>, &mut VisualTestContext) {
        let (view, cx) = rooted_workbench(cx);
        cx.simulate_resize(size(px(1160.), px(760.)));
        cx.update(|w, c| {
            view.update(c, |app, c| {
                install(app, c);
                app.files_visible = files;
                app.diff_focus.focus(w, c);
            });
            w.render_frame(c);
        });
        (view, cx)
    }

    /// Tab to Files and press Enter, like a keyboard user.
    fn keyboard_open(
        view: &gpui_kit::Entity<Workbench>,
        w: &mut gpui_kit::Window,
        c: &mut gpui_kit::App,
    ) {
        w.press("tab", c);
        w.render_frame(c);
        w.press("enter", c);
        w.render_frame(c);
        assert!(view.read(c).files_peek.shown());
    }

    #[gpui_kit::test]
    fn double_click_marks_two_files_without_zooming(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, true);
        let at = cx.update(|w, _| w.find("mark-reviewed").bounds().center());
        for n in [1, 2] {
            cx.simulate_event(MouseDownEvent {
                position: at,
                button: MouseButton::Left,
                click_count: n,
                ..Default::default()
            });
            cx.simulate_event(MouseUpEvent {
                position: at,
                button: MouseButton::Left,
                click_count: n,
                ..Default::default()
            });
            cx.update(|w, c| {
                w.render_frame(c);
                assert_eq!(view.read(c).active.as_ref().unwrap().progress, (n, 4));
            });
        }
    }

    #[gpui_kit::test]
    fn escape_closes_keyboard_picker(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, false);
        cx.update(|w, c| {
            keyboard_open(&view, w, c);
            w.render_frame(c);
            assert!(view.read(c).files_peek.shown());
            assert!(view.read(c).browser.focus.is_focused(w));
            w.press("escape", c);
            w.render_frame(c);
            assert!(!view.read(c).files_peek.shown());
            assert!(view.read(c).diff_focus.is_focused(w));
        });
    }

    #[gpui_kit::test]
    fn escape_from_home_returns_to_the_reader_after_opening_files(cx: &mut TestAppContext) {
        cx.update(commands::bind);
        let (view, cx) = open(cx, false);
        for via_palette in [false, true] {
            cx.update(|w, c| keyboard_open(&view, w, c));
            if via_palette {
                cx.dispatch_action(commands::Palette);
                cx.simulate_input("go to home");
                cx.simulate_keystrokes("enter");
            } else {
                cx.dispatch_action(commands::Home);
            }
            cx.update(|w, c| {
                w.render_frame(c);
                assert!(view.read(c).showing_home);
                assert!(!view.read(c).files_peek.shown());
                w.press("escape", c);
                w.render_frame(c);
                assert!(!view.read(c).showing_home);
                assert!(view.read(c).diff_focus.is_focused(w));
            });
        }
    }

    #[gpui_kit::test]
    fn hovering_files_keeps_the_find_field_as_the_panel_opener(cx: &mut TestAppContext) {
        cx.update(commands::bind);
        let (view, cx) = open(cx, false);
        cx.update(|w, c| {
            view.update(c, |app, c| {
                app.command(Command::Find, w, c);
                app.files_peek.hover_button(true, false);
            });
            w.render_frame(c);
            w.press("f1", c);
            assert!(view.read(c).panel == Panel::Keys);
            w.press("escape", c);
            assert!(
                view.read(c)
                    .find_input
                    .read(c)
                    .focus_handle(c)
                    .is_focused(w)
            );
        });
    }

    #[gpui_kit::test]
    fn panels_opened_from_files_return_to_the_diff(cx: &mut TestAppContext) {
        cx.update(commands::bind);
        let (view, cx) = open(cx, false);
        for panel in [Panel::Recent, Panel::Keys, Panel::Palette, Panel::Outbox] {
            cx.update(|w, c| {
                keyboard_open(&view, w, c);
                match panel {
                    Panel::Recent => w.click("source-chip", c),
                    Panel::Keys => {
                        w.click("search-files", c);
                        w.render_frame(c);
                        w.press("f1", c);
                    }
                    Panel::Palette => view.update(c, |app, c| app.command(Command::Palette, w, c)),
                    Panel::Outbox => w.click("outbox", c),
                    _ => unreachable!(),
                }
                w.render_frame(c);
                assert!(view.read(c).panel == panel);
                assert!(!view.read(c).files_peek.shown());
                w.press("escape", c);
                w.render_frame(c);
                assert!(view.read(c).diff_focus.is_focused(w));
                w.press("f1", c);
                assert!(view.read(c).panel == Panel::Keys);
                w.press("escape", c);
            });
        }
    }

    #[gpui_kit::test]
    fn keyboard_picker_closes_after_pointer_leaves(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, false);
        cx.update(|w, c| {
            keyboard_open(&view, w, c);
            w.render_frame(c);
            assert!(view.read(c).files_peek.shown());
        });
        for x in [900., 100., 900.] {
            cx.simulate_mouse_move(gpui_kit::point(px(x), px(400.)), None, Default::default());
            cx.update(|w, c| w.render_frame(c));
        }
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(3));
        cx.run_until_parked();
        cx.update(|_, c| assert!(!view.read(c).files_peek.shown(), "stuck open"));
    }

    #[gpui_kit::test]
    fn empty_filter_can_be_closed_with_escape_or_its_button(cx: &mut TestAppContext) {
        let (view, cx) = open(cx, true);
        cx.update(|w, c| {
            let button = w.find("search-files").bounds();
            for escape in [true, false] {
                w.click("search-files", c);
                w.render_frame(c);
                assert!(view.read(c).browser.filter_open);
                assert_eq!(w.find("search-files").bounds(), button);
                if escape {
                    w.press("escape", c);
                } else {
                    w.click("search-files", c);
                }
                w.render_frame(c);
                assert!(!view.read(c).browser.filter_open);
                assert!(view.read(c).browser.focus.is_focused(w));
            }
        });
    }

    #[gpui_kit::test]
    fn row_click_with_an_empty_open_filter(cx: &mut TestAppContext) {
        row_click(cx, true)
    }

    #[gpui_kit::test]
    fn row_click_control(cx: &mut TestAppContext) {
        row_click(cx, false)
    }

    fn row_click(cx: &mut TestAppContext, filter: bool) {
        let (view, cx) = open(cx, true);
        if filter {
            cx.update(|w, c| {
                w.click("search-files", c);
                w.render_frame(c);
            });
        }
        let at = cx.update(|w, c| {
            assert_eq!(
                view.read(c)
                    .filter_input
                    .read(c)
                    .focus_handle(c)
                    .is_focused(w),
                filter
            );
            {
                let a = view.read(c);
                let i = a
                    .browser
                    .rows
                    .iter()
                    .position(|r| r.label == "c.rs")
                    .unwrap();
                a.browser.list.bounds_for_item(i).unwrap().center()
            }
        });
        cx.simulate_mouse_move(at, None, Default::default());
        cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
        cx.update(|w, c| w.render_frame(c));
        cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
        cx.update(|_, c| assert_eq!(selected(view.read(c)), "c.rs"));
    }
}
