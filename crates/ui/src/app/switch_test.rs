use super::{Panel, Workbench, rich_ownership_test::rooted_workbench};
use crate::{commands, home::state::HomeNav};
use diffz_adapters::service::Services;
use diffz_core::provider::{OpenRequest, WorkbenchServices};
use gpui_kit::{Entity, Focusable, TestAppContext, VisualTestContext, test::TestWindowExt};
use std::{sync::Arc, time::Duration};

fn patch(dir: &tempfile::TempDir, value: &str) -> OpenRequest {
    let path = dir.path().join("defaults.patch");
    let text: String = [("a", value), ("b", "2"), ("c", "3")]
        .into_iter()
        .map(|(p, n)| {
            format!("diff --git a/{p} b/{p}\n--- a/{p}\n+++ b/{p}\n@@ -1 +1 @@\n-old\n+{n}\n")
        })
        .collect();
    std::fs::write(&path, text).unwrap();
    OpenRequest::Patch(path)
}

fn offered(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Arc<Services>,
    Entity<Workbench>,
    &mut VisualTestContext,
) {
    let dir = tempfile::tempdir().unwrap();
    let services = Arc::new(Services::new(dir.path(), false).unwrap());
    cx.update(commands::bind);
    let (view, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        Workbench::bind_quit(&view, cx);
        view.update(cx, |app, cx| {
            app.services = services.clone();
            app.diff_focus.focus(window, cx);
            app.open(patch(&dir, "1"), false, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|_, cx| view.update(cx, |app, cx| app.open(patch(&dir, "4"), true, cx)));
    cx.run_until_parked();
    cx.update(|w, c| w.render_frame(c));
    (dir, services, view, cx)
}

fn hold_write(view: &Entity<Workbench>, cx: &mut VisualTestContext) -> smol::channel::Receiver<()> {
    let (pending, done) = smol::channel::bounded(1);
    cx.update(|_, c| view.update(c, |app, _| app.recent_write = Some(pending)));
    done
}

fn flush(cx: &VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
}

fn quit_blocked(view: &Entity<Workbench>, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-q"
    } else {
        "ctrl-q"
    });
    cx.update(|_, c| {
        let app = view.read(c);
        assert!(app.status.contains("before you close"), "{}", app.status);
        assert!(!app.open_cancel.cancelled());
    });
    assert!(!cx.simulate_close());
}

#[gpui_kit::test]
fn keyboard_accept_and_queued_home_resume_restore_diff_shortcuts(cx: &mut TestAppContext) {
    let (_dir, services, view, cx) = offered(cx);
    let first = services.recent().unwrap()[0].id.clone();
    cx.simulate_keystrokes("shift-tab");
    cx.update(|w, c| {
        assert!(view.read(c).revision_focus.is_focused(w));
        w.press("enter", c);
    });
    cx.run_until_parked();
    assert_ne!(services.recent().unwrap()[0].id, first);
    for resume in [false, true] {
        if resume {
            let held = hold_write(&view, cx);
            cx.update(|w, c| {
                view.update(c, |app, c| {
                    app.showing_home = true;
                    app.home.nav = HomeNav::Continue;
                    app.home.focus.focus(w, c);
                });
                w.render_frame(c);
            });
            cx.simulate_keystrokes("down enter");
            cx.update(|_, c| assert!(view.read(c).loading));
            drop(held);
            cx.run_until_parked();
            assert_eq!(services.recent().unwrap()[0].id, first);
        }
        cx.update(|w, c| {
            w.render_frame(c);
            assert!(view.read(c).diff_focus.is_focused(w));
        });
        for (key, index) in [("shift-j", 1), ("]", 2), ("shift-k", 1), ("[", 0)] {
            cx.simulate_keystrokes(key);
            cx.update(|_, c| assert_eq!(view.read(c).browser.cursor, index));
        }
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-k"
        } else {
            "ctrl-k"
        });
        cx.update(|w, c| {
            assert!(
                view.read(c)
                    .palette_input
                    .read(c)
                    .focus_handle(c)
                    .is_focused(w)
            )
        });
        cx.simulate_keystrokes("escape");
        flush(cx);
    }
}

#[gpui_kit::test]
fn a_second_click_on_open_revision_does_not_hit_the_diff(cx: &mut TestAppContext) {
    let (_dir, services, view, cx) = offered(cx);
    let first = services.recent().unwrap()[0].id.clone();
    let held = hold_write(&view, cx);
    let action = cx.debug_bounds("accept-revision").unwrap().center();
    cx.simulate_click(action, Default::default());
    cx.update(|w, c| w.render_frame(c));
    cx.simulate_click(action, Default::default());
    quit_blocked(&view, cx);
    drop(held);
    cx.run_until_parked();
    let recent = services.recent().unwrap();
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[1].id, first);
    cx.update(|w, c| {
        w.render_frame(c);
        assert!(!view.read(c).unsaved());
        assert!(view.read(c).diff_focus.is_focused(w));
    });
    for (key, index) in [("shift-j", 1), ("]", 2)] {
        cx.simulate_keystrokes(key);
        cx.update(|_, c| assert_eq!(view.read(c).browser.cursor, index));
    }
}

#[gpui_kit::test]
fn a_field_focused_during_acceptance_keeps_navigation_keys(cx: &mut TestAppContext) {
    let (_dir, _services, view, cx) = offered(cx);
    let held = hold_write(&view, cx);
    let action = cx.debug_bounds("accept-revision").unwrap().center();
    cx.simulate_click(action, Default::default());
    cx.update(|w, c| {
        w.render_frame(c);
        view.read(c)
            .filter_input
            .read(c)
            .focus_handle(c)
            .focus(w, c);
    });
    drop(held);
    cx.run_until_parked();
    cx.update(|w, c| w.render_frame(c));
    cx.simulate_keystrokes("shift-j ]");
    cx.update(|w, c| {
        let app = view.read(c);
        let field = app.filter_input.read(c);
        assert!(field.focus_handle(c).is_focused(w));
        assert_eq!(field.value().as_ref(), "J]");
        let active = app.active.as_ref().unwrap();
        assert_eq!(
            app.viewport.as_ref().unwrap().borrow().file,
            active.snapshot.patch.files[0].id
        );
    });
}

#[gpui_kit::test]
fn interrupted_acceptance_keeps_typing_and_retries_with_current_marks(cx: &mut TestAppContext) {
    let (_dir, services, view, cx) = offered(cx);
    let first = services.recent().unwrap()[0].id.clone();
    let held = hold_write(&view, cx);
    cx.update(|_, c| {
        view.update(c, |app, c| {
            app.accept_offer(c);
            app.accept_offer(c);
            assert!(app.accepting && !app.busy);
        })
    });
    quit_blocked(&view, cx);
    cx.simulate_keystrokes("shift-c n o t e");
    flush(cx);
    drop(held);
    cx.run_until_parked();
    cx.update(|w, c| {
        w.render_frame(c);
        let app = view.read(c);
        assert!(app.panel == Panel::Line && app.offered.is_some() && !app.accepting);
        assert!(
            app.composer
                .draft_input
                .read(c)
                .focus_handle(c)
                .is_focused(w)
        );
        assert_eq!(app.active.as_ref().unwrap().drafts[0].body, "note");
        assert!(!app.unsaved());
    });
    let recent = services.recent().unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].id, first);
    assert_eq!(recent[0].draft_count, 1);
    cx.simulate_keystrokes("escape shift-j");
    cx.update(|_, c| view.update(c, |app, c| app.toggle_reviewed(c)));
    flush(cx);
    cx.update(|w, c| {
        view.update(c, |app, c| {
            app.filter_input.read(c).focus_handle(c).focus(w, c);
            app.accept_offer(c);
        })
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        w.render_frame(c);
        let app = view.read(c);
        assert!(app.filter_input.read(c).focus_handle(c).is_focused(w));
        assert_eq!(app.active.as_ref().unwrap().progress, (1, 3));
    });
    let recent = services.recent().unwrap();
    assert_eq!(recent[1].id, first);
    assert_eq!(recent[0].reviewed_files, 1);
}

#[gpui_kit::test]
fn quit_and_window_close_wait_for_marks_drafts_and_recency(cx: &mut TestAppContext) {
    let (_dir, services, view, cx) = offered(cx);
    cx.update(|_, c| view.update(c, |app, c| app.toggle_reviewed(c)));
    quit_blocked(&view, cx);
    flush(cx);
    cx.simulate_keystrokes("shift-c x");
    quit_blocked(&view, cx);
    flush(cx);
    let held = hold_write(&view, cx);
    quit_blocked(&view, cx);
    drop(held);
    assert!(cx.simulate_close());
    let recent = services.recent().unwrap();
    assert_eq!((recent[0].reviewed_files, recent[0].draft_count), (1, 1));
}

#[gpui_kit::test]
fn failed_saves_require_an_explicit_choice_and_retry_keeps_the_editor_live(
    cx: &mut TestAppContext,
) {
    let (_dir, services, view, cx) = offered(cx);
    let empty = tempfile::tempdir().unwrap();
    cx.update(|_, c| {
        view.update(c, |app, c| {
            // A different database has no parent snapshot for either save.
            app.services = Arc::new(Services::new(empty.path(), false).unwrap());
            app.toggle_reviewed(c);
        })
    });
    cx.simulate_keystrokes("shift-c x");
    flush(cx);
    assert!(!cx.simulate_close());
    assert!(!cx.simulate_close());
    cx.update(|w, c| {
        view.update(c, |app, _| {
            assert!(app.failed_close && app.unsaved());
            app.services = services.clone();
        });
        w.render_frame(c);
    });
    let retry = cx.debug_bounds("retry-line-save").unwrap();
    cx.simulate_click(retry.center(), Default::default());
    flush(cx);
    cx.simulate_keystrokes("y");
    flush(cx);
    cx.simulate_keystrokes("escape");
    assert!(
        !cx.update(|_, c| view.read(c).unsaved()),
        "the editor retries both saves"
    );
    cx.update(|_, c| {
        view.update(c, |app, c| {
            app.services = Arc::new(Services::new(empty.path(), false).unwrap());
            app.schedule_view_save(c);
        })
    });
    flush(cx);
    cx.update(|_, c| view.update(c, |app, _| app.services = services.clone()));
    cx.update(|_, c| assert!(view.read(c).footer_status().contains("View not saved")));
    assert!(!cx.simulate_close(), "view still dirty");
    cx.update(|w, c| w.render_frame(c));
    assert!(cx.debug_bounds("discard-on-exit").is_some());
    let button = cx.debug_bounds("retry-saves").unwrap();
    cx.simulate_click(button.center(), Default::default());
    quit_blocked(&view, cx);
    flush(cx);
    cx.update(|_, c| assert!(!view.read(c).footer_status().contains("View not saved")));
    assert!(cx.simulate_close());
    let recent = services.recent().unwrap();
    assert_eq!(recent[0].reviewed_files, 1);
    let saved = services
        .preview(
            OpenRequest::Resume(recent[0].id.clone()),
            Default::default(),
        )
        .unwrap();
    assert_eq!(saved.drafts[0].body, "xy");
}

#[gpui_kit::test]
fn a_failed_resume_write_retains_home_order_and_can_retry(cx: &mut TestAppContext) {
    let (_dir, services, view, cx) = offered(cx);
    let empty = tempfile::tempdir().unwrap();
    let id = services.recent().unwrap()[0].id.clone();
    services.hide_recent(Some(id.clone())).unwrap();
    cx.update(|_, c| {
        view.update(c, |app, c| {
            app.services = Arc::new(Services::new(empty.path(), false).unwrap());
            app.open(OpenRequest::Resume(id.clone()), false, c);
        })
    });
    cx.run_until_parked();
    assert!(!cx.simulate_close());
    cx.update(|w, c| {
        view.update(c, |app, _| {
            assert_eq!(app.recent[0].id, id);
            assert!(app.install_failed());
            app.services = services.clone();
        });
        w.render_frame(c);
    });
    let button = cx.debug_bounds("retry-saves").unwrap();
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    assert_eq!(services.recent().unwrap()[0].id, id);
    assert!(cx.simulate_close());
}

mod installation;

#[gpui_kit::test]
fn platform_quit_flushes_edits_before_the_debounce(cx: &mut TestAppContext) {
    let (_dir, services, view, visual) = offered(cx);
    visual.update(|_, c| view.update(c, |app, c| app.toggle_reviewed(c)));
    visual.simulate_keystrokes("shift-c x");
    // Quitting drops the visual context. Run shutdown from its owning test app.
    cx.quit();
    let recent = services.recent().unwrap();
    assert_eq!((recent[0].reviewed_files, recent[0].draft_count), (1, 1));
}
