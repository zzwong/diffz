use super::{
    rich_ownership_test::{opened, rooted_workbench},
    *,
};
use crate::commands::Command;
use core::prelude::v1::test;
use diffz_adapters::{
    github::{GithubProvider, GithubReader},
    service::Services,
};
use diffz_core::scope::*;
use gpui_kit::{
    VisualTestContext,
    test::{TestEventExt, TestQueryExt, TestWindowExt},
};
use std::fs;

struct History {
    dir: tempfile::TempDir,
    services: Arc<Services>,
}

impl History {
    fn new() -> Self {
        Self::setup(&[])
    }
    fn setup(extra: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let gh = dir.path().join("gh");
        fake_cli::write_executable(
            &gh,
            include_str!("../../../adapters/tests/support/fake_scope.py"),
        );
        assert!(
            std::process::Command::new(&gh)
                .args(["setup", "sha1"])
                .args(extra)
                .status()
                .unwrap()
                .success()
        );
        let mut services = Services::new(&dir.path().join("state"), true).unwrap();
        services.register(
            Arc::new(GithubProvider::new(Some(Arc::new(GithubReader::new(gh))))),
            true,
        );
        Self {
            dir,
            services: Arc::new(services),
        }
    }
    fn pr(&self, head: &str) -> Opened {
        fs::write(self.dir.path().join("head"), head).unwrap();
        self.services
            .open(
                OpenRequest::Remote {
                    provider: ProviderId::GITHUB,
                    address: "demo/delta#7".into(),
                },
                Cancellation::default(),
            )
            .unwrap()
    }
    fn local(&self, head: &str) -> OpenRequest {
        self.compare("A", head)
    }
    fn compare(&self, base: &str, head: &str) -> OpenRequest {
        OpenRequest::LocalGit {
            root: self.dir.path().join("repo"),
            base: base.into(),
            head: head.into(),
        }
    }
    fn confirm(&self, head: &str) {
        let id = self.pr(head).snapshot.id;
        let prepared = self
            .services
            .prepare(&id, vec![], Verdict::Comment, "Reviewed".into())
            .unwrap();
        assert_eq!(
            self.services.publish(prepared).unwrap().state,
            OutboxState::Confirmed
        );
    }
}

fn settle(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|w, c| w.render_frame(c));
}
fn keys(cx: &mut VisualTestContext, sequence: &str) {
    for key in sequence.split_whitespace() {
        if key == "enter" {
            cx.update(|w, c| w.press(key, c));
        } else {
            cx.simulate_keystrokes(key);
        }
        settle(cx);
    }
}
fn install<'a>(
    cx: &'a mut TestAppContext,
    h: &History,
    request: OpenRequest,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    cx.update(commands::bind);
    let (view, cx) = rooted_workbench(cx);
    cx.update(|w, c| {
        view.update(c, |app, c| {
            w.activate_window();
            app.services = h.services.clone();
            app.diff_focus.focus(w, c);
            app.open(request, false, c);
        })
    });
    settle(cx);
    cx.update(|_, c| assert_eq!(view.read(c).scope_blocker(), None));
    (view, cx)
}

#[gpui_kit::test]
fn two_confirmations_narrow_to_the_latest_head_without_touching_the_saved_review(
    cx: &mut TestAppContext,
) {
    let h = History::new();
    h.confirm("B");
    h.confirm("C");
    let full = h.pr("D").snapshot;
    let id = full.id.clone();
    let file = full.patch.files[0].id.clone();
    let mut saved = SavedView {
        revision: 2,
        review_summary: "Unsent summary".into(),
        selected_file: Some(file.clone()),
        ..Default::default()
    };
    saved.preferences.viewed.insert(file.0.clone(), true);
    h.services.save_view(&id, saved).unwrap();
    h.services
        .save_draft(Draft {
            id: DraftId("note".into()),
            snapshot: id.clone(),
            file,
            side: Side::Right,
            start_line: 1,
            line: 1,
            file_level: false,
            body: "Unsent draft".into(),
            version: 1,
            saved_version: 1,
            published: false,
        })
        .unwrap();
    let (app, cx) = install(cx, &h, OpenRequest::Resume(id.clone()));
    let db = rusqlite::Connection::open(h.dir.path().join("state/review.sqlite3")).unwrap();
    let saved_rows = || {
        let version: i64 = db
            .query_row("pragma data_version", [], |r| r.get(0))
            .unwrap();
        let installed = h
            .services
            .preview(OpenRequest::Resume(id.clone()), Cancellation::default())
            .unwrap();
        serde_json::json!([
            version,
            installed.view,
            installed.drafts,
            h.services.recent().unwrap()
        ])
    };
    let before = saved_rows();
    keys(cx, "m");
    let original = cx.update(|w, c| {
        app.update(c, |a, c| {
            a.filter_input
                .update(c, |input, c| input.set_value("already", w, c));
            a.filter_files(c);
            assert_eq!(a.browser.visible_files.len(), 1);
            a.viewport.clone().unwrap()
        })
    });
    let selected = original
        .borrow()
        .selection
        .clone()
        .expect("saved draft marker");
    assert!(original.borrow().selected_marker());
    keys(cx, "s down enter down enter m shift-m enter");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let display = a.scope.display.as_ref().expect("Since comparison");
            assert_eq!(display.snapshot.patch.files.len(), 1);
            assert_eq!(display.snapshot.patch.files[0].display_path(), "last");
            assert!(Rc::ptr_eq(a.displayed_stats().unwrap(), &display.stats));
            let file = &display.snapshot.patch.files[0];
            assert_eq!(display.stats.totals, (file.additions(), file.deletions()));
            assert!(matches!(display.choice, ReviewScope::Since(_)));
            assert!(a.diff_focus.is_focused(w));
            assert!(!a.displayed_viewport().unwrap().borrow().has_markers());
            a.toggle_hide_reviewed(c);
            a.toggle_reviewed(c);
            a.new_draft(w, c);
            a.new_draft_file(w, c);
            a.edit_draft("not saved".into(), c);
            a.prepare(c);
            a.publish(c);
            a.open_marker(w, c);
            a.step_marker(true, w, c);
            a.refresh_markers();
            assert!(!a.displayed_viewport().unwrap().borrow().has_markers());
            assert!(a.marker_hint.is_none());
            let split = a.settings.split;
            a.command(Command::Split, w, c);
            assert_ne!(a.preferred_split(), split);
            assert_eq!(a.settings.split, split);
            a.schedule_view_save(c);
            assert!(!a.discard_selected(c));
            assert!(a.panel == Panel::None && a.view_task.is_none());
            a.command(Command::Find, w, c);
        })
    });
    keys(cx, "t h r e e enter");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            assert_eq!(a.scope.display.as_ref().unwrap().hits.len(), 1);
            a.command(Command::Copy, w, c);
            assert_eq!(
                c.read_from_clipboard().unwrap().text().as_deref(),
                Some("three")
            );
        })
    });
    keys(cx, "escape pagedown c shift-c escape");
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(!a.scoped() && a.diff_focus.is_focused(w));
        assert!(Rc::ptr_eq(&original, a.viewport.as_ref().unwrap()));
        assert!(Rc::ptr_eq(
            a.displayed_stats().unwrap(),
            &a.active.as_ref().unwrap().stats
        ));
        let restored = original.borrow().selection.clone().unwrap();
        assert_eq!(restored.start, selected.start);
        assert_eq!(restored.end, selected.end);
        assert!(original.borrow().selected_marker());
        assert_eq!(a.filter_input.read(c).value(), "already");
        assert_eq!(a.active.as_ref().unwrap().progress, (1, 3));
        assert_eq!(
            a.active.as_ref().unwrap().view.review_summary,
            "Unsent summary"
        );
        assert_eq!(a.active.as_ref().unwrap().drafts[0].body, "Unsent draft");
    });
    keys(cx, "enter");
    cx.update(|_, c| assert!(app.read(c).panel == Panel::Line));
    keys(cx, "escape s down enter down down enter down enter enter");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let d = a.scope.display.as_ref().unwrap();
            assert_eq!(d.browser.visible_files.len(), 2);
            d.browser.focus.focus(w, c);
        })
    });
    keys(cx, "end space");
    cx.update(|_, c| {
        let a = app.read(c);
        let v = a.displayed_viewport().unwrap();
        assert_ne!(
            v.borrow().file,
            a.tree().rows[a.tree().cursor].file.clone().unwrap()
        );
    });
    keys(cx, "enter [ ]");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let display = a.scope.display.as_ref().unwrap();
            display.filter.read(c).focus_handle(c).focus(w, c);
        })
    });
    keys(cx, "l a t e r");
    cx.update(|_, c| assert_eq!(app.read(c).tree().visible_files.len(), 1));
    let flush = cx.update(|_, c| app.update(c, |a, c| a.flush_on_shutdown(c)));
    smol::block_on(flush);
    assert_eq!(saved_rows(), before);
    cx.update(|_, c| app.update(c, |a, c| a.open(h.local("B"), false, c)));
    settle(cx);
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(!a.scoped());
        assert_ne!(a.active.as_ref().unwrap().snapshot.id, id);
    });
    drop(db);
    assert!(cx.simulate_close());
    cx.update(|w, c| {
        app.update(c, |a, _| {
            a.services = Arc::new(rich_ownership_test::Offline::default())
        });
        w.remove_window();
    });
    drop(app);
    drop(h.services);
    cx.run_until_parked();
    let resumed = Services::new(&h.dir.path().join("state"), false)
        .unwrap()
        .open(OpenRequest::Resume(id), Cancellation::default())
        .unwrap();
    assert_eq!(resumed.snapshot.patch.files.len(), 3);
    assert_eq!(resumed.drafts[0].body, "Unsent draft");
    assert_eq!(resumed.view.review_summary, "Unsent summary");
}

#[gpui_kit::test]
fn scoped_gutter_selects_only_the_comparison_and_everything_restores_the_plus(
    cx: &mut TestAppContext,
) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("D"));
    let gutter = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            w.render_frame(c);
            let view = app.read(c).displayed_viewport().unwrap();
            let v = view.borrow();
            let frame = v.last.as_ref().unwrap();
            let (row, cell) = frame
                .rows
                .iter()
                .find_map(|row| row.row.cells.first().map(|cell| (row, cell)))
                .unwrap();
            frame.bounds.origin + point(px(cell.x + cell.gutter - 14.), px(row.y + 10.))
        })
    };
    keys(cx, "s down enter down down enter enter");
    let plus = gutter(cx);
    let source = plus + point(px(20.), px(0.));
    cx.simulate_mouse_down(source, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(source, MouseButton::Right, Default::default());
    cx.update(|w, c| {
        w.render_frame(c);
        assert!(w.try_find("quick-copy").is_some());
        assert!(w.try_find("quick-comment").is_none());
        w.press("escape", c);
        assert!(app.read(c).scoped() && app.read(c).quick_menu.is_none());
    });
    cx.simulate_click(plus, Default::default());
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(a.scoped() && a.panel == Panel::None);
        assert!(a.viewport.as_ref().unwrap().borrow().selection.is_none());
        let view = a.displayed_viewport().unwrap();
        let v = view.borrow();
        assert_eq!(v.selection.as_ref().unwrap().end.snapshot, v.snapshot.id);
    });
    keys(cx, "escape");
    let plus = gutter(cx);
    cx.simulate_click(plus, Default::default());
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(a.panel == Panel::Line && a.composer.from_gutter);
        assert_eq!(a.line_context.as_ref().unwrap().end.line, 1);
    });
    keys(cx, "escape");
    cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
}

#[gpui_kit::test]
fn local_done_and_continue_are_explicit_and_refresh_leaves_scope(cx: &mut TestAppContext) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("B"));
    let options = |cx: &mut VisualTestContext| {
        let full = cx.update(|_, c| app.read(c).active.as_ref().unwrap().snapshot.clone());
        h.services
            .scope_options(&full, Cancellation::default())
            .unwrap()
    };
    keys(cx, "s end enter");
    assert_eq!(options(cx).since, Err(Unavailable::NoCompletion));
    keys(cx, "down");
    cx.update(|w, c| w.key_down("enter", false, c));
    cx.simulate_resize(size(px(900.), px(620.)));
    settle(cx);
    cx.update(|w, c| {
        w.key_down("enter", true, c);
        w.key_up("enter", c);
    });
    settle(cx);
    assert_eq!(options(cx).since, Err(Unavailable::NoCompletion));
    keys(cx, "enter escape");
    let b = options(cx).since.unwrap();
    keys(cx, "s down enter");
    cx.update(|_, c| {
        assert!(
            app.read(c)
                .scope
                .display
                .as_ref()
                .unwrap()
                .snapshot
                .patch
                .files
                .is_empty()
        )
    });
    keys(cx, "escape");
    cx.update(|_, c| app.update(c, |a, c| a.open(h.local("C"), false, c)));
    settle(cx);
    assert_eq!(options(cx).since, Err(Unavailable::NoCompletion));
    keys(cx, "s down down enter down enter down enter escape");
    assert_eq!(options(cx).since.unwrap(), b);
    keys(cx, "s down enter");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            assert_eq!(
                a.scope.display.as_ref().unwrap().snapshot.patch.files[0].display_path(),
                "later"
            );
            a.command(Command::Refresh, w, c);
            assert!(!a.scoped());
        })
    });
    settle(cx);
    assert_eq!(options(cx).since.unwrap(), b);
    keys(cx, "s down enter");
    cx.update(|_, c| assert!(app.read(c).scoped()));
}

#[gpui_kit::test]
fn done_refuses_hidden_pointers_without_advancing_the_linked_head(cx: &mut TestAppContext) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("J"));
    cx.simulate_resize(size(px(900.), px(620.)));
    let open = |cx: &mut VisualTestContext, head| {
        cx.update(|_, c| app.update(c, |a, c| a.open(h.local(head), false, c)));
        settle(cx);
    };
    let tip = |cx: &mut VisualTestContext| {
        let full = cx.update(|_, c| app.read(c).active.as_ref().unwrap().snapshot.clone());
        h.services
            .scope_options(&full, Cancellation::default())
            .unwrap()
            .since
            .unwrap()
    };
    let db = rusqlite::Connection::open(h.dir.path().join("state/review.sqlite3")).unwrap();
    let version = || {
        db.query_row("pragma data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let refuse = |cx: &mut VisualTestContext, expected: &Completion, reason: Unavailable| {
        let before = version();
        keys(cx, "s end enter down enter");
        cx.update(|w, c| {
            let a = app.read(c);
            assert!(!a.scoped() && a.panel == Panel::Scope && a.panel_focus.is_focused(w));
            a.scope.assert_refusal(reason);
        });
        let notice = cx.debug_bounds("scope-error").unwrap();
        let picker = cx.debug_bounds("scope-picker").unwrap();
        assert_eq!(notice.intersect(&picker), notice);
        keys(cx, "enter");
        cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
        assert_eq!(&tip(cx), expected);
        assert_eq!(version(), before);
    };
    keys(cx, "s end enter down enter escape");
    let j = tip(cx);
    let settings = h.dir.path().join("repo/.gitmodules");
    fs::write(&settings, "[submodule \"sub\"]\npath = sub\nignore = all\n").unwrap();
    open(cx, "K");
    keys(cx, "s down down enter down enter down enter escape");
    refuse(cx, &j, Unavailable::HiddenSubmodule);
    keys(cx, "s down enter");
    cx.update(|_, c| {
        let a = app.read(c);
        let display = a.scope.display.as_ref().unwrap();
        assert_eq!(display.from, j.head);
        assert!(
            display
                .snapshot
                .patch
                .files
                .iter()
                .any(|f| f.display_path() == "sub")
        );
        assert!(
            !a.active
                .as_ref()
                .unwrap()
                .snapshot
                .patch
                .files
                .iter()
                .any(|f| f.display_path() == "sub")
        );
    });
    keys(cx, "escape");
    fs::remove_file(settings).unwrap();
    refuse(cx, &j, Unavailable::ComparisonMismatch);
    open(cx, "K");
    keys(cx, "s end enter down enter escape");
    let k = tip(cx);
    assert!(k.sequence > j.sequence);
    // N removes the pointer present at K but absent from the comparison base.
    open(cx, "N");
    keys(cx, "s down down enter down enter down enter escape");
    refuse(cx, &k, Unavailable::HiddenSinceCompletion);
}

fn acknowledge(cx: &mut TestAppContext, prior: &str, head: &str, linked: bool) {
    let h = History::setup(&["renames"]);
    let (app, cx) = install(cx, &h, h.compare("J", prior));
    cx.simulate_resize(size(px(900.), px(620.)));
    keys(cx, "s end enter down enter escape");
    cx.update(|_, c| app.update(c, |a, c| a.open(h.compare("J", head), false, c)));
    settle(cx);
    if linked {
        keys(cx, "s down down enter down enter down enter escape");
    }
    let full = cx.update(|_, c| app.read(c).active.as_ref().unwrap().snapshot.clone());
    let since = || {
        h.services
            .scope_options(&full, Cancellation::default())
            .unwrap()
            .since
    };
    let before = since();
    assert_eq!(before.is_ok(), linked);
    keys(cx, "s end enter down enter");
    cx.update(|_, c| {
        app.read(c)
            .scope
            .assert_refusal(Unavailable::HiddenSinceCompletion)
    });
    // Queue the opener, movement and a second Enter before the disclosure paints.
    cx.update(|w, c| {
        app.update(c, |a, c| {
            for key in ["end", "enter", "down", "enter"] {
                a.handle_keys(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    w,
                    c,
                );
            }
        });
        w.render_frame(c);
        w.key_up("enter", c);
    });
    settle(cx);
    cx.update(|w, c| {
        app.read(c).scope.assert_pointer(0, 0);
        w.key_down("enter", false, c);
        w.key_down("enter", true, c);
        w.key_up("enter", c);
    });
    settle(cx);
    cx.update(|_, c| app.read(c).scope.assert_pointer(0, 0));
    keys(cx, "escape");
    cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
    assert_eq!(since(), before);
    keys(cx, "s end enter down enter end enter down");
    if head == "Masked" {
        keys(cx, "enter down");
        cx.update(|_, c| app.read(c).scope.assert_pointer(1, 0));
        assert_eq!(since(), before);
    }
    if linked {
        let point = cx.update(|_, c| app.read(c).scope.pointer_target());
        cx.simulate_click(point, Default::default());
        settle(cx);
    } else {
        keys(cx, "enter");
    }
    let tip = since().unwrap();
    assert_eq!(tip.head.as_str(), full.local_head.as_deref().unwrap());
    cx.update(|_, c| app.read(c).scope.assert_done_disabled());
    keys(cx, "escape s down enter");
    cx.update(|_, c| {
        assert!(
            app.read(c)
                .scope
                .display
                .as_ref()
                .unwrap()
                .snapshot
                .patch
                .files
                .is_empty()
        )
    });
    let db = rusqlite::Connection::open(h.dir.path().join("state/review.sqlite3")).unwrap();
    let counts: (i64, i64) = db
        .query_row(
            "SELECT count(*), count(distinct coalesce(chain,sequence)) FROM local_completions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(counts, (2, if linked { 1 } else { 2 }));
}

const PENDING_SAVE: &str = "Wait for saving to finish, then try again.";
const FAILED_SAVE: &str = "Save failed. Press Esc, then choose Retry Saving.";

fn assert_save_notice(
    cx: &mut VisualTestContext,
    app: &Entity<Workbench>,
    reason: &str,
    action: &str,
) {
    settle(cx);
    let notice = cx.debug_bounds("scope-blocker").unwrap();
    let picker = cx.debug_bounds("scope-picker").unwrap();
    assert_eq!(picker.intersect(&notice), notice);
    cx.update(|w, c| {
        assert_eq!(app.read(c).scope_save_blocker().unwrap().1, reason);
        app.read(c).scope.assert_save_visible();
        let row = w.find_by_label(action);
        assert!(row.visible() && row.bounds().bottom() <= notice.top());
    });
}

#[gpui_kit::test]
fn a_view_save_during_the_last_acknowledgment_requires_a_fresh_press(cx: &mut TestAppContext) {
    let h = History::setup(&["renames"]);
    let (app, cx) = install(cx, &h, h.compare("J", "Both"));
    cx.simulate_resize(size(px(900.), px(620.)));
    keys(cx, "s end enter down enter escape");
    cx.update(|_, c| app.update(c, |a, c| a.open(h.compare("J", "Masked"), false, c)));
    settle(cx);
    keys(cx, "s end enter down enter end enter down enter down");
    let db = rusqlite::Connection::open(h.dir.path().join("state/review.sqlite3")).unwrap();
    let completions = || {
        db.query_row("SELECT count(*) FROM local_completions", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    cx.update(|w, c| {
        app.read(c).scope.assert_pointer(1, 0);
        w.key_down("enter", false, c);
        app.update(c, |a, c| a.schedule_view_save(c));
        assert!(app.read(c).scope_blocker().is_some());
        w.key_up("enter", c);
        w.render_frame(c);
        app.read(c).scope.assert_pointer(1, 0);
    });
    assert_save_notice(cx, &app, PENDING_SAVE, "Acknowledge and Mark Done");
    assert_eq!(completions(), 1);
    // A press begun while saving cannot become consent on release.
    cx.update(|w, c| w.key_down("space", false, c));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(300));
    settle(cx);
    assert!(cx.debug_bounds("scope-blocker").is_none());
    cx.update(|w, c| {
        assert_eq!(app.read(c).scope_blocker(), None);
        app.read(c).scope.assert_pointer(1, 0);
        w.key_up("space", c);
        w.key_down("enter", true, c);
        w.key_up("enter", c);
    });
    settle(cx);
    assert_eq!(completions(), 1);
    keys(cx, "enter");
    cx.update(|_, c| app.read(c).scope.assert_done_disabled());
    assert_eq!(completions(), 2);
}

fn failed_view_save(cx: &mut TestAppContext, pointer: bool, constrained: bool) {
    let h = History::new();
    if pointer {
        fs::write(
            h.dir.path().join("repo/.gitmodules"),
            "[submodule \"sub\"]\npath = sub\nignore = all\n",
        )
        .unwrap();
    }
    let mut request = h.local("K");
    if constrained && let OpenRequest::LocalGit { root, .. } = &mut request {
        // Wrap the source until the selected group reaches the bottom of the scroll mask.
        let folder = format!("{}project/", "workspace ".repeat(14));
        let parent = h.dir.path().join(folder.repeat(6));
        fs::create_dir_all(&parent).unwrap();
        let nested = parent.join("repo");
        fs::rename(&*root, &nested).unwrap();
        *root = nested;
    }
    let (app, cx) = install(cx, &h, request);
    if constrained {
        cx.simulate_resize(size(px(780.), px(520.)));
    }
    let (path, action) = if pointer {
        (
            "s end enter down enter end enter down",
            "Acknowledge and Mark Done",
        )
    } else {
        ("s end enter down", "Mark Review Done")
    };
    keys(cx, path);
    let db = rusqlite::Connection::open(h.dir.path().join("state/review.sqlite3")).unwrap();
    let count = || {
        db.query_row("SELECT count(*) FROM local_completions", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    db.execute_batch(
        "CREATE TRIGGER fail_view BEFORE INSERT ON views BEGIN SELECT RAISE(ABORT, 'full'); END;",
    )
    .unwrap();
    cx.update(|w, c| {
        app.read(c).scope.assert_save_visible();
        w.key_down("enter", false, c);
        app.update(c, |a, c| a.schedule_view_save(c));
        w.key_up("enter", c);
        w.render_frame(c);
        app.read(c).scope.assert_save_visible();
    });
    assert_save_notice(cx, &app, PENDING_SAVE, action);
    let target = cx.update(|w, _| w.find_by_label(action).bounds().center());
    cx.simulate_click(target, Default::default());
    let flush = |cx: &mut VisualTestContext| {
        settle(cx);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        settle(cx);
    };
    flush(cx);
    assert_save_notice(cx, &app, FAILED_SAVE, action);
    cx.simulate_resize(size(px(900.), px(620.)));
    keys(cx, "enter");
    assert_save_notice(cx, &app, FAILED_SAVE, action);
    let target = cx.update(|w, _| w.find_by_label(action).bounds().center());
    cx.simulate_click(target, Default::default());
    assert_save_notice(cx, &app, FAILED_SAVE, action);
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.can_retry_saves() && a.panel_focus.is_focused(w));
        if pointer {
            a.scope.assert_pointer(0, 0);
        }
    });
    assert_eq!(count(), 0);
    db.execute_batch("DROP TRIGGER fail_view").unwrap();
    keys(cx, "escape");
    assert!(cx.debug_bounds("scope-blocker").is_none());
    let retry = cx.update(|w, c| {
        assert!(app.read(c).diff_focus.is_focused(w));
        w.find_by_label("Retry Saving").bounds().center()
    });
    cx.simulate_click(retry, Default::default());
    flush(cx);
    cx.update(|_, c| assert_eq!(app.read(c).scope_blocker(), None));
    keys(cx, path);
    assert!(cx.debug_bounds("scope-blocker").is_none());
    cx.update(|_, c| app.update(c, |a, c| a.schedule_view_save(c)));
    assert_save_notice(cx, &app, PENDING_SAVE, action);
    let target = cx.update(|w, _| w.find_by_label(action).bounds().center());
    cx.simulate_mouse_down(target, MouseButton::Left, Default::default());
    flush(cx);
    assert!(cx.debug_bounds("scope-blocker").is_none());
    cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
    settle(cx);
    second_click(cx, action);
    assert_eq!(count(), 0);
    cx.simulate_click(target, Default::default());
    settle(cx);
    cx.update(|_, c| app.read(c).scope.assert_done_disabled());
    assert_eq!(count(), 1);
}

#[gpui_kit::test]
fn failed_view_save_on_confirm_can_be_retried(cx: &mut TestAppContext) {
    failed_view_save(cx, false, false);
}

#[gpui_kit::test]
fn failed_view_save_on_acknowledgment_can_be_retried(cx: &mut TestAppContext) {
    failed_view_save(cx, true, false);
}

#[gpui_kit::test]
fn save_notice_keeps_confirm_visible_at_minimum_size(cx: &mut TestAppContext) {
    failed_view_save(cx, false, true);
}

#[gpui_kit::test]
fn save_notice_keeps_acknowledgment_visible_at_minimum_size(cx: &mut TestAppContext) {
    failed_view_save(cx, true, true);
}

#[gpui_kit::test]
fn linked_reversion(cx: &mut TestAppContext) {
    acknowledge(cx, "K", "Reverted", true);
}
#[gpui_kit::test]
fn unlinked_reversion(cx: &mut TestAppContext) {
    acknowledge(cx, "K", "Reverted", false);
}
#[gpui_kit::test]
fn linked_masked_update(cx: &mut TestAppContext) {
    acknowledge(cx, "Both", "Masked", true);
}
#[gpui_kit::test]
fn unlinked_masked_update(cx: &mut TestAppContext) {
    acknowledge(cx, "Both", "Masked", false);
}

#[gpui_kit::test]
fn unlinked_confirmation_rechecks_all_tips_and_skips_siblings(cx: &mut TestAppContext) {
    let h = History::new();
    let save = |head| {
        let shot = h
            .services
            .open(h.local(head), Cancellation::default())
            .unwrap()
            .snapshot;
        h.services
            .local_review(
                &shot,
                LocalAction::Done { expected: None },
                Cancellation::default(),
            )
            .unwrap();
    };
    save("K");
    let (app, cx) = install(cx, &h, h.local("N"));
    keys(cx, "s end enter down enter end enter down");
    cx.update(|_, c| app.read(c).scope.assert_pointer(0, 0));
    save("L");
    save("P");
    keys(cx, "enter");
    cx.update(|_, c| app.read(c).scope.assert_refusal(Unavailable::Stale));
    keys(cx, "end enter down enter end enter down enter down");
    cx.update(|_, c| app.read(c).scope.assert_pointer(1, 0));
    keys(cx, "enter");
    cx.update(|_, c| app.read(c).scope.assert_done_disabled());
}

#[gpui_kit::test]
fn a_move_without_a_pointer_update_needs_no_acknowledgment(cx: &mut TestAppContext) {
    let h = History::setup(&["renames"]);
    let (app, cx) = install(cx, &h, h.compare("J", "Still"));
    keys(cx, "s end enter down enter escape");
    cx.update(|_, c| app.update(c, |a, c| a.open(h.compare("J", "Moved"), false, c)));
    settle(cx);
    keys(
        cx,
        "s down down enter down enter down enter end enter down enter",
    );
    cx.update(|_, c| app.read(c).scope.assert_done_disabled());
}

#[gpui_kit::test]
fn long_hidden_paths_require_every_part_and_a_fresh_press_after_replacement(
    cx: &mut TestAppContext,
) {
    let h = History::setup(&["renames"]);
    assert!(
        std::process::Command::new("git")
            .current_dir(h.dir.path().join("repo"))
            .args(["config", "diff.ignoreSubmodules", "all"])
            .status()
            .unwrap()
            .success()
    );
    let (app, cx) = install(cx, &h, h.compare("J", "Odd"));
    cx.simulate_resize(size(px(900.), px(620.)));
    let full = cx.update(|_, c| app.read(c).active.as_ref().unwrap().snapshot.clone());
    let since = || {
        h.services
            .scope_options(&full, Cancellation::default())
            .unwrap()
            .since
    };
    keys(cx, "s end enter down enter end enter down enter down");
    cx.update(|_, c| app.read(c).scope.assert_pointer(0, 144));
    keys(cx, "enter down");
    cx.update(|w, c| {
        app.read(c).scope.assert_pointer(1, 0);
        w.key_down("enter", false, c);
        app.update(c, |a, _| {
            a.active.as_mut().unwrap().snapshot = Arc::new((*full).clone())
        });
        w.key_up("enter", c);
    });
    settle(cx);
    assert_eq!(since(), Err(Unavailable::NoCompletion));
    keys(
        cx,
        "s end enter down enter end enter down enter down enter down enter",
    );
    assert!(since().is_ok());
}

// Dispatch both halves after the replacement row paints. A stale release
// alone exercises page identity, not the second click of the same gesture.
fn second_click(cx: &mut VisualTestContext, label: &str) {
    let position = cx.update(|w, _| w.try_find_by_label(label).unwrap().bounds().center());
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(MouseUpEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    settle(cx);
}

#[gpui_kit::test]
fn double_click_cannot_save_local_history(cx: &mut TestAppContext) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("B"));
    let db = rusqlite::Connection::open(h.dir.path().join("state/review.sqlite3")).unwrap();
    let counts = || {
        db.query_row(
            "SELECT (SELECT count(*) FROM local_links), count(*) FROM local_completions",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .unwrap()
    };
    keys(cx, "s end enter");
    second_click(cx, "Mark Review Done");
    assert_eq!(counts(), (0, 0));
    keys(cx, "down enter escape");
    assert_eq!(counts(), (1, 1));
    let label = cx.update(|_, c| {
        let snapshot = &app.read(c).active.as_ref().unwrap().snapshot;
        format!(
            "Continue From {}…",
            &snapshot.local_head.as_ref().unwrap()[..10]
        )
    });
    cx.update(|_, c| app.update(c, |a, c| a.open(h.local("C"), false, c)));
    settle(cx);
    keys(cx, "s down down enter");
    let target = cx.update(|w, _| w.try_find_by_label(&label).unwrap().bounds().center());
    cx.simulate_click(target, Default::default());
    settle(cx);
    second_click(cx, "Continue Local Review");
    assert_eq!(counts(), (1, 1));
    keys(cx, "down enter");
    assert_eq!(counts(), (2, 1));
}

#[gpui_kit::test]
fn double_click_cannot_start_hosted_reads(cx: &mut TestAppContext) {
    let h = History::new();
    h.confirm("B");
    let id = h.pr("D").snapshot.id;
    let (app, cx) = install(cx, &h, OpenRequest::Resume(id));
    let calls = || fs::read_to_string(h.dir.path().join("calls")).unwrap();
    let before = calls();
    keys(cx, "s down");
    second_click(cx, "Check GitHub");
    assert_eq!(calls(), before);
    keys(cx, "enter");
    let checked = calls();
    assert_ne!(checked, before);
    second_click(cx, "Since Last Review");
    assert_eq!(calls(), checked);
    keys(cx, "end enter");
    let target = cx.update(|w, _| {
        w.try_find_by_label("Comparison base, in use")
            .unwrap()
            .bounds()
            .center()
    });
    cx.simulate_click(target, Default::default());
    settle(cx);
    second_click(cx, "Comparison base");
    assert_eq!(calls(), checked);
    keys(cx, "enter");
    assert_eq!(calls()[checked.len()..].matches(" diff").count(), 1);
    cx.update(|_, c| assert!(app.read(c).scoped()));
}

#[gpui_kit::test]
fn reopening_a_range_marks_the_applied_endpoints_not_the_cursor(cx: &mut TestAppContext) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("D"));
    keys(cx, "s down enter down enter up enter");
    let choice = cx.update(|_, c| app.read(c).scope.display.as_ref().unwrap().choice.clone());
    keys(cx, "s down enter end");
    cx.update(|w, _| {
        assert!(w.try_find_by_label("B, in use").unwrap().visible());
        assert!(w.try_find_by_label("Comparison base, in use").is_none());
    });
    keys(cx, "home down down enter home");
    cx.update(|w, _| {
        assert!(w.try_find_by_label("C, in use").unwrap().visible());
        assert!(w.try_find_by_label("D, in use").is_none());
    });
    keys(cx, "escape");
    cx.update(|w, c| {
        let a = app.read(c);
        assert_eq!(a.scope.display.as_ref().unwrap().choice, choice);
        assert!(a.diff_focus.is_focused(w));
    });
}

fn check_scope_button(app: &Entity<Workbench>, cx: &mut VisualTestContext) {
    for &(width, height) in super::chrome_test::NARROW_HEADERS {
        cx.simulate_resize(size(px(width), px(height)));
        settle(cx);
        let target = cx.update(|w, _| {
            let scope = w.find("review-scope");
            assert!(scope.visible());
            assert_eq!(scope.label(), Some("Review scope: Everything"));
            let ring = scope.bounds().dilate(px(3.));
            assert!(ring.left() >= px(0.));
            assert!(ring.top() >= w.find("review-title").bounds().bottom());
            assert!(ring.bottom() <= w.find("search-files").bounds().top());
            if let Some(author) = w.try_find("review-author") {
                assert!(ring.right() <= author.bounds().left());
            }
            assert!(w.find("review-title").visible());
            scope.bounds().center()
        });
        // Click before the hover timer fires. It must not put a tip over the modal.
        cx.simulate_mouse_move(target, None, Default::default());
        cx.simulate_click(target, Default::default());
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        settle(cx);
        cx.update(|_, c| assert!(app.read(c).panel == Panel::Scope));
        assert!(
            cx.debug_bounds("tooltip-Review scope: Everything")
                .is_none()
        );
        cx.simulate_resize(size(px(1360.), px(900.)));
        keys(cx, "escape");
        cx.update(|w, c| assert!(app.read(c).scope_focus.is_focused(w)));
        keys(cx, "enter");
        cx.update(|_, c| assert!(app.read(c).panel == Panel::Scope));
        keys(cx, "escape");
        cx.update(|w, c| assert!(app.read(c).scope_focus.is_focused(w)));
    }
}

#[gpui_kit::test]
fn empty_local_comparison_keeps_the_scope_button(cx: &mut TestAppContext) {
    let h = History::setup(&["renames"]);
    let (app, cx) = install(cx, &h, h.compare("J", "Reverted"));
    cx.update(|_, c| assert!(app.read(c).viewport.is_none()));
    check_scope_button(&app, cx);
}

#[gpui_kit::test]
fn empty_pull_request_opens_scope_without_reading_history(cx: &mut TestAppContext) {
    let h = History::new();
    let id = h.pr("A").snapshot.id;
    let (app, cx) = install(cx, &h, OpenRequest::Resume(id));
    let calls = || fs::read_to_string(h.dir.path().join("calls")).unwrap();
    let before = calls();
    cx.update(|_, c| assert!(app.read(c).viewport.is_none()));
    keys(cx, "s");
    cx.update(|w, c| {
        assert!(app.read(c).panel == Panel::Scope);
        assert!(w.try_find_by_label("Check GitHub").unwrap().visible());
    });
    keys(cx, "escape");
    cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
    assert_eq!(calls(), before);
    check_scope_button(&app, cx);
    assert_eq!(calls(), before);
}

#[gpui_kit::test]
fn github_options_need_a_fresh_press_on_the_visible_prompt(cx: &mut TestAppContext) {
    let h = History::new();
    let id = h.pr("D").snapshot.id;
    let (app, cx) = install(cx, &h, OpenRequest::Resume(id));
    let calls = || fs::read_to_string(h.dir.path().join("calls")).unwrap();
    let before = calls();
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.open_scope(w, c);
            for key in ["down", "enter"] {
                a.handle_keys(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    w,
                    c,
                );
            }
        });
        w.key_up("enter", c);
    });
    settle(cx);
    assert_eq!(calls(), before);
    for key in ["enter", "space"] {
        cx.update(|w, c| {
            w.key_down(key, false, c);
            w.key_down(key, true, c);
            w.key_up(key, c);
        });
        settle(cx);
        assert_eq!(calls(), before);
    }
    let target = cx.update(|w, c| {
        let target = w
            .try_find_by_label("Check GitHub")
            .unwrap()
            .bounds()
            .center();
        w.key_down("enter", true, c);
        w.key_up("enter", c);
        w.key_down("enter", false, c);
        target
    });
    for dy in [100., -100.] {
        cx.simulate_event(ScrollEvent {
            position: target,
            delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
            ..Default::default()
        });
    }
    cx.update(|w, c| {
        w.key_down("enter", true, c);
        w.key_up("enter", c);
        w.key_down("space", false, c);
        w.press("escape", c);
        w.key_up("space", c);
    });
    settle(cx);
    cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
    keys(cx, "s down");
    let covered = cx.update(|w, _| w.find("review-scope").bounds().center());
    cx.simulate_click(covered, Default::default());
    settle(cx);
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.panel == Panel::None && a.diff_focus.is_focused(w));
    });
    keys(cx, "s down");
    cx.update(|w, c| {
        w.key_down("enter", false, c);
        app.update(c, |a, _| {
            let active = a.active.as_mut().unwrap();
            active.snapshot = Arc::new((*active.snapshot).clone());
        });
        w.key_up("enter", c);
    });
    settle(cx);
    cx.update(|_, c| assert!(app.read(c).panel == Panel::None));
    keys(cx, "s down");
    assert_eq!(calls(), before);
    cx.simulate_click(target, Default::default());
    settle(cx);
    assert_ne!(calls(), before);
    cx.update(|w, _| assert!(w.try_find_by_label("Commit Range…").unwrap().visible()));

    // While the check runs, queue the range choices, not the next read.
    keys(cx, "escape s down");
    let checks = calls();
    cx.update(|w, c| {
        for key in ["enter", "down", "enter", "down", "enter", "enter"] {
            w.press(key, c);
        }
    });
    settle(cx);
    let reads = calls();
    assert_ne!(reads, checks);
    assert!(!reads[checks.len()..].contains(" diff"));
    cx.update(|w, c| {
        assert!(app.read(c).panel == Panel::Scope);
        assert!(w.try_find_by_label("D, in use").unwrap().visible());
    });
    keys(cx, "enter");
    cx.update(|_, c| assert!(app.read(c).scoped()));
}

#[gpui_kit::test]
fn local_navigation_during_options_read_keeps_the_selected_endpoints(cx: &mut TestAppContext) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("D"));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.open_scope(w, c);
            for key in ["down", "enter", "down", "down", "enter", "enter"] {
                a.handle_keys(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    w,
                    c,
                );
            }
            assert!(a.panel == Panel::Scope);
        });
    });
    settle(cx);
    cx.update(|_, c| {
        let d = app.read(c).scope.display.as_ref().unwrap();
        assert_eq!(d.snapshot.patch.files.len(), 1);
        assert_eq!(d.snapshot.patch.files[0].display_path(), "last");
    });
}

#[gpui_kit::test]
fn everything_restores_the_exact_full_commit_opener_after_resize(cx: &mut TestAppContext) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("D"));
    let opener = cx.update(|w, c| {
        app.update(c, |a, c| {
            a.files_visible = true;
            a.toggle_commit_groups(c);
            let opener = a.browser.commit_stops.values().last().unwrap().clone();
            opener.focus(w, c);
            opener
        })
    });
    settle(cx);
    cx.update(|w, c| app.update(c, |a, c| a.command(Command::Palette, w, c)));
    keys(cx, "s c o p e enter down enter enter enter");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            assert!(a.scoped());
            a.tree().focus.focus(w, c);
            for key in ["end", "enter"] {
                a.handle_keys(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    w,
                    c,
                );
            }
            assert!(a.diff_focus.is_focused(w));
            assert_eq!(
                a.tree().visible_files.last(),
                Some(&a.displayed_viewport().unwrap().borrow().file)
            );
            assert!(a.view_task.is_none());
        })
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    keys(cx, "escape");
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(!a.scoped() && opener.is_focused(w));
        let i = a.browser.focused_commit(Some(&opener)).unwrap();
        let list = &a.browser.list;
        let row = list.bounds_for_item(i).unwrap();
        assert_eq!(row.intersect(&list.viewport_bounds()), row);
    });
}

#[gpui_kit::test]
fn plain_s_belongs_only_to_the_uncovered_diff(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", "test"), vec![], c);
            a.diff_focus.focus(w, c);
        })
    });
    settle(cx);
    cx.update(|w, c| {
        w.key_down("s", true, c);
        w.key_up("s", c);
        assert!(app.read(c).panel == Panel::None);
    });
    keys(cx, "s");
    cx.update(|_, c| assert!(app.read(c).panel == Panel::Scope));
    keys(cx, "escape");
    cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
    for key in ["c", "shift-c"] {
        keys(cx, key);
        cx.update(|_, c| assert!(app.read(c).panel == Panel::Line));
        keys(cx, "escape");
    }
    let split = cx.update(|_, c| app.read(c).settings.split);
    keys(
        cx,
        if cfg!(target_os = "macos") {
            "cmd-alt-s"
        } else {
            "ctrl-alt-s"
        },
    );
    cx.update(|_, c| assert_ne!(app.read(c).settings.split, split));
    cx.update(|w, c| app.update(c, |a, c| a.command(Command::Palette, w, c)));
    keys(cx, "s c o p e enter");
    cx.update(|_, c| assert!(app.read(c).panel == Panel::Scope));
    keys(cx, "escape");
    for target in [
        "filter", "find", "palette", "summary", "open", "base", "head", "export", "composer",
        "tree", "home",
    ] {
        cx.update(|w, c| {
            app.update(c, |a, c| match target {
                "filter" => a.filter_input.read(c).focus_handle(c).focus(w, c),
                "find" => a.command(Command::Find, w, c),
                "palette" => a.command(Command::Palette, w, c),
                "summary" => a.command(Command::Preview, w, c),
                "open" => a.command(Command::Open, w, c),
                "base" | "head" => {
                    a.source_mode = SourceMode::Compare;
                    a.command(Command::Open, w, c);
                    let field = if target == "base" {
                        &a.base_input
                    } else {
                        &a.head_input
                    };
                    field.update(c, |input, c| input.set_value("", w, c));
                    field.read(c).focus_handle(c).focus(w, c);
                }
                "export" => {
                    let view = a.viewport.as_ref().unwrap();
                    let v = view.borrow();
                    let point = SourcePoint {
                        snapshot: v.snapshot.id.clone(),
                        file: v.file.clone(),
                        side: Side::Right,
                        line: 1,
                        byte_column: 0,
                    };
                    drop(v);
                    view.borrow_mut().select_source_line(point);
                    a.command(Command::Export, w, c);
                }
                "composer" => a.command(Command::CommentFile, w, c),
                "tree" => a.browser.focus.focus(w, c),
                _ => {
                    a.command(Command::Home, w, c);
                    a.home.omnibox_input.read(c).focus_handle(c).focus(w, c);
                }
            })
        });
        settle(cx);
        keys(cx, "s");
        cx.update(|w, c| {
            app.update(c, |a, c| {
                assert!(a.panel != Panel::Scope, "{target}");
                let value = match target {
                    "filter" => a.filter_input.read(c).value(),
                    "find" => a.find_input.read(c).value(),
                    "palette" => a.palette_input.read(c).value(),
                    "summary" => a.summary_input.read(c).value(),
                    "open" => a.open_input.read(c).value(),
                    "base" => a.base_input.read(c).value(),
                    "head" => a.head_input.read(c).value(),
                    "home" => a.home.omnibox_input.read(c).value(),
                    "export" => a.export_input.read(c).value(),
                    "composer" => a.composer.draft_input.read(c).value(),
                    _ => return,
                };
                assert_eq!(value, "s", "{target}");
                a.command(Command::Cancel, w, c);
            })
        });
    }
}

#[gpui_kit::test]
fn scope_from_the_transient_tree_returns_live_focus(cx: &mut TestAppContext) {
    let h = History::new();
    let (app, cx) = install(cx, &h, h.local("D"));
    cx.simulate_resize(size(px(1160.), px(760.)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.files_visible = false;
            a.diff_focus.focus(w, c);
            c.notify();
        });
        w.render_frame(c);
        w.click("show-files", c);
        w.render_frame(c);
        assert!(app.read(c).files_peek.shown());
    });
    let at = cx.update(|w, _| w.find("review-scope").bounds().center());
    cx.simulate_mouse_move(at, None, Default::default());
    cx.simulate_click(at, Default::default());
    settle(cx);
    cx.update(|_, c| assert!(app.read(c).panel == Panel::Scope));
    cx.simulate_mouse_move(
        gpui_kit::point(px(1000.), px(600.)),
        None,
        Default::default(),
    );
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    settle(cx);
    keys(cx, "escape");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    settle(cx);
    cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        assert!(!a.files_peek.shown());
        assert!(a.diff_focus.is_focused(w));
    });
    keys(cx, "s");
    cx.update(|_, c| assert!(app.read(c).panel == Panel::Scope));
}
