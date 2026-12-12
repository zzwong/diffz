use super::*;
use crate::app::Installation;
use crate::media::tests::hosted;
use diffz_core::{
    domain::{ProviderId, Side, Snapshot},
    patch::ImageProof,
    provider::{Opened, SavedView},
};
use gpui_kit::Task;

fn fail_promotions(dir: &tempfile::TempDir) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(dir.path().join("review.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_open BEFORE INSERT ON snapshot_opens
         BEGIN SELECT RAISE(ABORT, 'cannot record open'); END;",
    )
    .unwrap();
    db
}

fn restart<'a>(
    dir: &tempfile::TempDir,
    view: Entity<Workbench>,
    cx: &'a mut VisualTestContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    assert!(cx.simulate_close());
    cx.update(|w, _| w.remove_window());
    drop(view);
    cx.run_until_parked();
    let (view, cx) = rooted_workbench(cx);
    cx.update(|_, c| {
        view.update(c, |app, _| {
            app.services = Arc::new(Services::new(dir.path(), false).unwrap());
        })
    });
    (view, cx)
}

fn retry(cx: &mut VisualTestContext) {
    cx.update(|w, c| w.render_frame(c));
    let button = cx.debug_bounds("retry-saves").unwrap();
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
}

#[gpui_kit::test]
fn failed_install_survives_home_retry_switch_and_startup_pruning(cx: &mut TestAppContext) {
    let (dir, services, view, cx) = offered(cx);
    let a = services.recent().unwrap()[0].id.clone();
    drop(services);
    let db = fail_promotions(&dir);
    cx.update(|_, c| {
        view.update(c, |app, c| {
            app.toggle_reviewed(c);
            app.toggle_reviewed(c);
        })
    });
    flush(cx);
    cx.update(|_, c| view.update(c, |app, c| app.accept_offer(c)));
    cx.run_until_parked();
    assert!(!cx.simulate_close());
    let b = cx.update(|w, c| {
        view.update(c, |app, c| {
            let active = app.active.as_ref().unwrap();
            assert_eq!(active.progress, (1, 3));
            let b = active.snapshot.id.clone();
            assert!(app.install_failed());
            // This test uses real SQLite services. Entering Home through the
            // command would also start provider discovery on the test host.
            app.showing_home = true;
            app.home.nav = HomeNav::Continue;
            app.home.focus.focus(w, c);
            app.open(OpenRequest::Resume(a.clone()), false, c);
            b
        })
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        let app = view.read(c);
        assert!(app.showing_home && app.install_failed());
        assert_eq!(app.active.as_ref().unwrap().snapshot.id, b);
        w.render_frame(c);
    });
    retry(cx);
    cx.update(|w, c| {
        view.update(c, |app, c| {
            assert!(app.install_failed());
            assert!(
                app.take_handoff(Some(OpenRequest::Resume(a.clone())), c)
                    .is_err()
            );
            app.open(OpenRequest::Resume(b.clone()), false, c);
            assert!(!app.showing_home);
            assert!(app.install_failed());
            app.showing_home = true;
            app.home.focus.focus(w, c);
        })
    });
    db.execute_batch("DROP TRIGGER fail_open").unwrap();
    cx.update(|w, c| w.render_frame(c));
    assert!(cx.debug_bounds("discard-on-exit").is_none());
    retry(cx);
    cx.update(|_, c| {
        view.update(c, |app, c| {
            app.open(OpenRequest::Resume(a.clone()), false, c)
        })
    });
    cx.run_until_parked();
    cx.update(|_, c| {
        let active = view.read(c).active.as_ref().unwrap();
        assert_eq!(active.snapshot.id, a);
        assert_eq!(active.progress, (2, 3));
    });
    let (view, cx) = restart(&dir, view, cx);
    cx.update(|_, c| {
        view.update(c, |app, c| {
            app.open(OpenRequest::Resume(b.clone()), false, c)
        })
    });
    cx.run_until_parked();
    cx.update(|_, c| {
        let active = view.read(c).active.as_ref().unwrap();
        assert_eq!(active.snapshot.id, b);
        assert_eq!(active.progress, (1, 3));
        assert!(
            active
                .view
                .preferences
                .changed_since_review
                .contains(&active.snapshot.patch.files[0].id)
        );
    });
}

#[gpui_kit::test]
fn queued_reopen_cannot_restage_a_failed_install_and_edits_still_save(cx: &mut TestAppContext) {
    let (dir, services, view, cx) = offered(cx);
    let db = fail_promotions(&dir);
    let held = hold_write(&view, cx);
    let request = patch(&dir, "4");
    let id = cx.update(|_, c| {
        view.update(c, |app, c| {
            // Stop between installation and its ordered recency transaction.
            let mut offer = app.offered.take().unwrap();
            let mut marks = diffz_core::domain::Preferences::default();
            marks.toggle_reviewed(&offer.opened.snapshot.patch.files[1].id);
            services.accept_revision(&mut offer.opened, marks).unwrap();
            let id = offer.opened.snapshot.id.clone();
            app.install_review(offer.opened, offer.reports, Installation::Fresh, c);
            app.open(OpenRequest::Resume(id.clone()), false, c);
            assert!(app.take_handoff(Some(request.clone()), c).is_err());
            app.open(request, false, c);
            assert!(app.loading);
            id
        })
    });
    quit_blocked(&view, cx);
    drop(held);
    cx.run_until_parked();
    let saved = || {
        services
            .preview(OpenRequest::Resume(id.clone()), Default::default())
            .unwrap()
    };
    let staged = saved();
    assert!(
        staged
            .view
            .preferences
            .reviewed(&staged.snapshot.patch.files[1].id)
    );
    assert!(!cx.simulate_close());
    cx.update(|_, c| {
        view.update(c, |app, c| {
            assert!(!app.loading && app.install_failed());
            app.toggle_reviewed(c);
        })
    });
    flush(cx);
    assert_eq!(saved().view.preferences.viewed.len(), 2);
    let held = hold_write(&view, cx);
    cx.update(|_, c| view.update(c, |app, c| app.save_settings(c)));
    quit_blocked(&view, cx);
    drop(held);
    cx.run_until_parked();
    cx.update(|w, c| w.render_frame(c));
    assert!(cx.debug_bounds("discard-on-exit").is_none());
    db.execute_batch("DROP TRIGGER fail_open").unwrap();
    retry(cx);
    let recent = services.recent().unwrap();
    assert_eq!(recent[0].id, id);
    assert_eq!(recent[0].reviewed_files, 2);
    assert!(cx.simulate_close());
}

fn accept_preview(snapshot: Snapshot, view: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let opened = Opened {
        snapshot,
        view: Default::default(),
        drafts: vec![],
    };
    cx.update(|_, c| {
        view.update(c, |app, c| {
            app.open_pending(
                OpenRequest::Remote {
                    provider: ProviderId::GITHUB,
                    address: "owner/repo#1".into(),
                },
                true,
                Some((Default::default(), Task::ready(Ok(opened)))),
                c,
            );
        })
    });
    cx.run_until_parked();
    cx.update(|_, c| {
        view.update(c, |app, c| {
            assert!(app.offered.is_some(), "{}", app.status);
            app.accept_offer(c);
        })
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn accepting_the_resumed_id_persists_the_new_listing_and_restores_the_view(
    cx: &mut TestAppContext,
) {
    for (rename, replace) in [(true, false), (false, false), (false, true)] {
        let (view, cx) = rooted_workbench(cx);
        let dir = tempfile::tempdir().unwrap();
        let mut a = hosted(&["cover.png", "scene.png"]);
        let selected = a.patch.files[1].id.clone();
        let resume = OpenRequest::Resume(a.id.clone());
        let services = Arc::new(Services::new(dir.path(), false).unwrap());
        services.record_install(&a).unwrap();
        let mut saved = SavedView {
            revision: 7,
            selected_file: Some(selected.clone()),
            ..Default::default()
        };
        saved.preferences.toggle_reviewed(&selected);
        services.save_view(&a.id, saved).unwrap();
        cx.update(|_, c| {
            view.update(c, |app, c| {
                app.services = services;
                app.open(resume.clone(), false, c);
            })
        });
        cx.run_until_parked();
        accept_preview(hosted(&["other.png"]), &view, cx);
        if rename {
            a.title = "New title".into();
        }
        a.patch.files[1].image_proof =
            replace.then(|| ImageProof::new(&a.id, &selected, false, Some(Side::Right)));
        let failure = replace.then(|| fail_promotions(&dir));
        accept_preview(a.clone(), &view, cx);
        if let Some(db) = failure {
            cx.update(|_, c| {
                view.update(c, |app, c| {
                    assert!(app.install_failed());
                    app.open(resume.clone(), false, c);
                    assert!(app.install_failed());
                })
            });
            db.execute_batch("DROP TRIGGER fail_open").unwrap();
            retry(cx);
        }
        cx.update(|_, c| {
            let first = &view.read(c).recent[0];
            assert_eq!(first.id, a.id);
            assert_eq!(first.title, a.title);
        });
        let (view, cx) = restart(&dir, view, cx);
        cx.update(|_, c| view.update(c, |app, c| app.open(resume.clone(), false, c)));
        cx.run_until_parked();
        cx.update(|w, c| {
            w.render_frame(c);
            let app = view.read(c);
            let active = app.active.as_ref().unwrap();
            assert_eq!(active.snapshot.title, a.title);
            assert_eq!(
                active.snapshot.patch.files[1].image_proof,
                a.patch.files[1].image_proof
            );
            assert_eq!(app.viewport.as_ref().unwrap().borrow().file, selected);
            assert_eq!(active.view.revision, 7);
            assert_eq!(active.progress, (1, 2));
        });
    }
}
