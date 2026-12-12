//! A local compare's commits in the tree and the overview, read from a real repository.
use super::Workbench;
use diffz_adapters::service::Services;
use diffz_core::{commits::EMPTY_TREE_SHA1, patch::ChangeKind, registry::Registry};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions, px, size};
use std::{path::Path, process::Command, sync::Arc};

fn git(root: &Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(o.status.success(), "{:?}", o.stderr);
}

fn workbench(cx: &mut TestAppContext, state: &Path) -> (AnyWindowHandle, Entity<Workbench>) {
    let services = Arc::new(Services::new(state, false).unwrap());
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Workbench::new(
                    services,
                    Arc::new(Registry::default()),
                    None,
                    None,
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    })
}

fn open_buttons(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut gpui_kit::VisualTestContext) {
    grouped_buttons(cx, 1)
}

fn grouped_buttons(
    cx: &mut TestAppContext,
    first_size: usize,
) -> (Entity<Workbench>, &mut gpui_kit::VisualTestContext) {
    use super::rich_ownership_test::{opened, rooted_workbench};
    use diffz_core::commits::{CommitFile, CommitInfo, CommitList};

    cx.update(crate::commands::bind);
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1360.), px(900.)));
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            let mut source = opened("f", "work");
            source.snapshot.overview.commits = Some(CommitList {
                root: Some("demo".into()),
                commits: (1..=9)
                    .map(|i| CommitInfo {
                        sha: format!("{i:040x}"),
                        parent: Some(format!("{:040x}", i - 1)),
                        other_parents: vec![],
                        subject: format!("Edit {i}"),
                        trailers: vec![],
                        files: vec![CommitFile {
                            path: "f".into(),
                            previous: None,
                            added: false,
                            deleted: false,
                        }],
                    })
                    .collect(),
                truncated: false,
            });
            if first_size > 1 {
                let commits = &mut source.snapshot.overview.commits.as_mut().unwrap().commits;
                let extra = (1..first_size).map(|i| (0, format!("f{i:03}")));
                for (index, path) in extra.chain([(8, "z".to_owned())]) {
                    source
                        .snapshot
                        .patch
                        .files
                        .extend(opened(&path, "work").snapshot.patch.files);
                    let mut file = commits[index].files[0].clone();
                    file.path = path;
                    commits[index].files.push(file);
                }
            }
            app.install(source, vec![], cx);
            app.files_visible = true;
            app.toggle_commit_groups(cx);
            app.browser.reviewed_filter_focus.focus(window, cx);
        });
        window.render_frame(cx);
        window.press("tab", cx);
        window.render_frame(cx);
    });
    (view, cx)
}

fn check_open(app: &Workbench, window: &gpui_kit::Window, index: usize) {
    let row = *app.browser.commit_stops.keys().nth(index).unwrap();
    let list = &app.browser.list;
    assert_eq!(app.browser.rows[row].commit, Some(index));
    let bounds = list.bounds_for_item(row).expect("measured header");
    assert_eq!(
        bounds.intersect(&list.viewport_bounds()),
        bounds,
        "commit {index}"
    );
    assert!(window.find(("tree-open-commit", row)).visible());
    assert!(app.browser.commit_stops[&row].is_focused(window));
    assert!(app.loading_request.is_none());
}

fn press_open(
    app: &Entity<Workbench>,
    window: &mut gpui_kit::Window,
    cx: &mut gpui_kit::App,
    key: &str,
    index: usize,
) {
    window.press(key, cx);
    app.update(cx, |app, _| {
        let commits = app
            .active
            .as_ref()
            .unwrap()
            .snapshot
            .overview
            .commits
            .as_ref()
            .unwrap();
        assert_eq!(
            app.loading_request.as_ref().unwrap(),
            &commits.open_request(index).unwrap()
        );
        app.cancel_source_selection();
    });
}

#[gpui_kit::test]
fn tree_open_resize_keeps_the_commit(cx: &mut TestAppContext) {
    let (view, cx) = open_buttons(cx);
    cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab");
    let opener = cx.update(|w, cx| {
        check_open(view.read(cx), w, 8);
        w.focused(cx).unwrap()
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.run_until_parked();
    cx.update(|w, cx| {
        w.render_frame(cx);
        check_open(view.read(cx), w, 8);
        assert!(opener.is_focused(w));
        press_open(&view, w, cx, "enter", 8);
    });
}

#[gpui_kit::test]
fn tree_open_tabs_across_viewport_in_both_directions(cx: &mut TestAppContext) {
    let (view, cx) = open_buttons(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    for i in 0..9 {
        cx.simulate_keystrokes("tab");
        cx.update(|w, cx| check_open(view.read(cx), w, i));
    }
    cx.simulate_keystrokes("tab shift-tab");
    cx.update(|w, cx| check_open(view.read(cx), w, 8));
    for i in (0..8).rev() {
        cx.simulate_keystrokes("shift-tab");
        cx.update(|w, cx| check_open(view.read(cx), w, i));
    }
    cx.update(|w, cx| {
        view.read(cx).browser.list.scroll_to_reveal_item(16);
        w.render_frame(cx);
    });
    cx.simulate_keystrokes("shift-tab tab");
    cx.update(|w, cx| check_open(view.read(cx), w, 0));
}

#[gpui_kit::test]
fn tree_open_repeats_long_jumps_in_both_directions(cx: &mut TestAppContext) {
    let (view, cx) = grouped_buttons(cx, 100);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.simulate_keystrokes("tab");
    for _ in 0..3 {
        cx.update(|w, cx| check_open(view.read(cx), w, 0));
        cx.simulate_keystrokes("tab");
        cx.update(|w, cx| check_open(view.read(cx), w, 1));
        cx.simulate_keystrokes("shift-tab");
    }
    cx.simulate_keystrokes("tab");
    cx.update(|w, cx| {
        check_open(view.read(cx), w, 1);
        press_open(&view, w, cx, "enter", 1);
    });
}

#[gpui_kit::test]
fn tree_open_after_scrolling_away_needs_a_fresh_enter(cx: &mut TestAppContext) {
    let (view, cx) = grouped_buttons(cx, 100);
    cx.simulate_keystrokes("tab tab shift-tab tab");
    cx.update(|w, cx| {
        check_open(view.read(cx), w, 1);
        view.read(cx).browser.list.scroll_to(Default::default());
        w.render_frame(cx);
    });
    cx.simulate_keystrokes("f1");
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| {
        assert_eq!(view.read(cx).browser.list.logical_scroll_top().item_ix, 0);
        w.press("enter", cx);
        w.render_frame(cx);
        check_open(view.read(cx), w, 1);
        press_open(&view, w, cx, "enter", 1);
    });
}

#[gpui_kit::test]
fn tree_tab_return_reveals_the_unique_last_file(cx: &mut TestAppContext) {
    let (view, cx) = grouped_buttons(cx, 100);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, cx| view.read(cx).browser.focus.clone().focus(w, cx));
    cx.simulate_keystrokes("end");
    let last = cx.update(|w, cx| {
        let tree = &view.read(cx).browser;
        assert!(tree.cursor_visible(w));
        assert_eq!(tree.cursor, tree.rows.len() - 1);
        tree.rows[tree.cursor].file.clone().unwrap()
    });
    cx.simulate_keystrokes("tab tab tab tab tab");
    cx.update(|w, cx| check_open(view.read(cx), w, 0));
    cx.simulate_keystrokes("shift-tab shift-tab shift-tab shift-tab shift-tab");
    cx.update(|w, cx| {
        let app = view.read(cx);
        let tree = &app.browser;
        assert!(tree.focus.is_focused(w));
        assert_eq!(tree.cursor, tree.rows.len() - 1);
        assert_eq!(app.active.as_ref().unwrap().progress, (0, 101));
        assert_ne!(app.viewport.as_ref().unwrap().borrow().file, last);
        assert!(tree.cursor_visible(w));
        w.press("enter", cx);
        assert_eq!(view.read(cx).viewport.as_ref().unwrap().borrow().file, last);
    });
}

#[gpui_kit::test]
fn tree_open_palette_resize_and_manual_scroll(cx: &mut TestAppContext) {
    let (view, cx) = open_buttons(cx);
    cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab");
    let palette = |w: &mut gpui_kit::Window, cx: &mut gpui_kit::App| {
        view.update(cx, |app, cx| {
            app.command(crate::commands::Command::Palette, w, cx)
        });
        w.render_frame(cx);
    };
    cx.update(palette);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| {
        check_open(view.read(cx), w, 8);
        view.read(cx).browser.list.scroll_to(Default::default());
        w.render_frame(cx);
        palette(w, cx);
    });
    cx.simulate_resize(size(px(900.), px(600.)));
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| {
        assert_eq!(view.read(cx).browser.list.logical_scroll_top().item_ix, 0);
        w.press("space", cx);
        w.render_frame(cx);
        check_open(view.read(cx), w, 8);
        press_open(&view, w, cx, "space", 8);
    });
}

#[gpui_kit::test]
fn tree_open_cannot_finish_a_hidden_or_replaced_press(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};
    let (view, cx) = open_buttons(cx);
    cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab");
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, cx| {
        let list = view.read(cx).browser.list.clone();
        let key = || Keystroke::parse("enter").unwrap();
        let down = |is_held| {
            KeyDownEvent {
                keystroke: key(),
                is_held,
                prefer_character_input: false,
            }
            .to_platform_input()
        };
        let up = || KeyUpEvent { keystroke: key() }.to_platform_input();
        list.scroll_to(Default::default());
        w.render_frame(cx);
        w.dispatch_event(down(false), cx);
        list.scroll_to_reveal_item(16);
        w.render_frame(cx);
        w.dispatch_event(down(true), cx);
        w.dispatch_event(up(), cx);
        check_open(view.read(cx), w, 8);
        w.dispatch_event(down(false), cx);
        view.update(cx, |a, cx| a.filter_files(cx));
        w.render_frame(cx);
        w.dispatch_event(up(), cx);
        assert!(view.read(cx).loading_request.is_none());
    });
}

#[gpui_kit::test]
fn commits_group_the_tree_and_each_opens_alone(cx: &mut TestAppContext) {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    std::fs::write(root.join("base.txt"), "base\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "base"]);
    git(root, &["checkout", "-b", "change"]);
    std::fs::write(
        root.join("old.txt"),
        "long enough\nfor Git\nto find a rename\n",
    )
    .unwrap();
    git(root, &["add", "."]);
    git(
        root,
        &[
            "commit",
            "-m",
            "Agent work",
            "-m",
            "Entire-Checkpoint: 0a1b2c",
        ],
    );
    git(root, &["mv", "old.txt", "new.txt"]);
    git(root, &["commit", "-m", "Rename"]);

    let state = tempfile::tempdir().unwrap();
    let (window, workbench) = workbench(cx, state.path());
    let open = |cx: &mut TestAppContext,
                f: &dyn Fn(&mut Workbench, &mut gpui_kit::Context<Workbench>)| {
        cx.update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                // Selecting a file saves the view after a real-time delay the test scheduler
                // cannot wait for, and a review with that save pending keeps its source.
                app.view_task = None;
                if let Some(a) = &mut app.active {
                    a.view_ack = a.view.revision;
                }
                f(app, cx)
            })
        })
        .unwrap();
        cx.run_until_parked();
    };
    let root_path = root.to_path_buf();
    open(cx, &|app, cx| {
        app.open(
            diffz_core::provider::OpenRequest::LocalGit {
                root: root_path.clone(),
                base: "main".into(),
                head: "HEAD".into(),
            },
            false,
            cx,
        );
    });
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            let list = app
                .active
                .as_ref()
                .unwrap()
                .snapshot
                .overview
                .commits
                .clone()
                .unwrap();
            assert_eq!(list.commits.len(), 2);
            assert_eq!(list.commits[0].chips(), ["Entire checkpoint"]);
            assert!(list.commits[1].chips().is_empty());
            app.inspector_visible = true;
            app.toggle_commit_groups(cx);
            let rows: Vec<_> = app
                .browser
                .rows
                .iter()
                .map(|r| (r.depth, r.label.clone(), r.commit))
                .collect();
            assert_eq!(
                rows,
                [
                    (0, "Agent work".into(), Some(0)),
                    (1, "new.txt".into(), None),
                    (0, "Rename".into(), Some(1)),
                    (1, "new.txt".into(), None),
                ]
            );
            assert_eq!(app.browser.visible_files.len(), 1);
        });
        window.render_frame(cx);
        workbench.update(cx, |app, cx| {
            app.toggle_commit_groups(cx);
            assert_eq!(app.browser.rows.len(), 1);
            app.toggle_commit_groups(cx);
        });
        workbench.update(cx, |app, cx| {
            // The palette command and the tree's control flip the same state.
            use crate::commands::{COMMANDS, Command as Run};
            app.palette_input
                .update(cx, |input, cx| input.set_value("group files", window, cx));
            let listed: Vec<_> = app
                .palette_matches(cx)
                .into_iter()
                .map(|hit| COMMANDS[hit.index].1)
                .collect();
            assert_eq!(listed, ["Group files by commit"]);
            assert!(app.group_by_commit);
            app.command(Run::GroupByCommit, window, cx);
            assert!(!app.group_by_commit);
            assert_eq!(app.browser.rows.len(), 1);
            app.command(Run::GroupByCommit, window, cx);
            assert!(app.group_by_commit);
            assert_eq!(app.browser.rows.len(), 4);
        });
    })
    .unwrap();

    let filter = |cx: &mut TestAppContext, query: &str, rows, files| {
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.filter_input.update(cx, |input, cx| {
                    // Programmatic changes are silent; typing also sends the event.
                    input.set_value(query, window, cx);
                    cx.emit(super::InputEvent::Change);
                });
            });
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, _, cx| {
            let app = workbench.read(cx);
            assert_eq!(app.browser.rows.len(), rows, "{query}");
            assert_eq!(app.browser.visible_files.len(), files, "{query}");
        })
        .unwrap();
    };
    // The range adds new.txt. Only the rename commit has an old path to search.
    filter(cx, "other", 0, 0);
    filter(cx, "OLD", 0, 0);
    filter(cx, "NEW", 4, 1);
    filter(cx, "", 4, 1);
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.toggle_reviewed(cx);
            assert_eq!(app.active.as_ref().unwrap().progress, (1, 1));
            app.toggle_hide_reviewed(cx);
            assert!(app.browser.rows.is_empty(), "both occurrences disappear");
            assert_eq!(app.active.as_ref().unwrap().progress, (1, 1));
        });
    })
    .unwrap();
    filter(cx, "NEW", 0, 0);
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| app.toggle_hide_reviewed(cx));
    })
    .unwrap();
    filter(cx, "", 4, 1);

    open(cx, &|app, cx| app.open_commit(1, cx));
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, _| {
            let s = &app.active.as_ref().unwrap().snapshot;
            assert_eq!(s.patch.files.len(), 1);
            assert_eq!(s.patch.files[0].kind, ChangeKind::Renamed);
            let list = s.overview.commits.as_ref().unwrap();
            assert_eq!(list.commits.len(), 1);
            assert_eq!(list.commits[0].subject, "Rename");
            assert_eq!(app.browser.rows[0].commit, Some(0));
        });
        window.render_frame(cx);
    })
    .unwrap();
    filter(cx, "OLD", 2, 1);
    filter(cx, "", 2, 1);

    open(cx, &|app, cx| {
        app.open(
            diffz_core::provider::OpenRequest::LocalGit {
                root: root_path.clone(),
                base: EMPTY_TREE_SHA1.into(),
                head: "main".into(),
            },
            false,
            cx,
        );
    });
    open(cx, &|app, cx| app.open_commit(0, cx));
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, _| {
            let s = &app.active.as_ref().unwrap().snapshot;
            assert_eq!(s.patch.files.len(), 1);
            assert_eq!(s.patch.files[0].display_path(), "base.txt");
            assert_eq!(s.patch.files[0].kind, ChangeKind::Added);
            let list = s.overview.commits.as_ref().unwrap();
            assert_eq!(list.commits[0].parent, None);
        });
    })
    .unwrap();
}
