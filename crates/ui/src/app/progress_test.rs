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
        source
            .snapshot
            .patch
            .files
            .extend(opened(name, "next").snapshot.patch.files);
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
        ("j k n p alt-z", "b.rs"),
    ] {
        cx.simulate_keystrokes(keys);
        cx.update(|_, cx| assert_eq!(selected(view.read(cx)), file, "{keys}"));
    }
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
