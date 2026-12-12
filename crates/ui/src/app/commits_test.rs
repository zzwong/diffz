//! A local compare's commits in the tree and the overview, read from a real repository.
use super::Workbench;
use diffz_adapters::service::Services;
use diffz_core::{commits::EMPTY_TREE_SHA1, patch::ChangeKind, registry::Registry};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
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
