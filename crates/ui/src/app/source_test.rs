use super::{
    Workbench,
    rich_ownership_test::{offline_workbench, opened},
};
use crate::home::state::HomeNav;
use crate::viewport::ContextRequest;
use diffz_core::{
    domain::{ProviderId, RemoteTarget, RepositoryKey, Snapshot, SnapshotId},
    home::HomeCache,
    provider::{Cancellation, OpenRequest, ServiceError},
};
use gpui_kit::{AppContext, Task, TestAppContext, test::TestWindowExt};

#[gpui_kit::test]
fn duplicate_open_keeps_the_original_request_and_cancels_the_home_briefing(
    cx: &mut TestAppContext,
) {
    let (window, workbench) = offline_workbench(cx);
    let request = OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: "owner/repo#123".into(),
    };
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.showing_home = true;
            let briefing = app.home.briefing_cancel.clone();
            app.home.briefing_loading = Some((ProviderId::GITHUB, "owner/repo".into(), 123));
            let cancel = Cancellation::default();
            app.open_pending(
                request.clone(),
                false,
                Some((
                    cancel.clone(),
                    Task::ready(Err(ServiceError::from("original response"))),
                )),
                cx,
            );
            assert!(briefing.cancelled());
            assert!(app.home.briefing_loading.is_none());
            assert_eq!(app.status, "Opening owner/repo#123…");
            assert!(app.is_opening(&request));
            assert!(!app.is_opening(&OpenRequest::LocalIndex("/repo".into())));
            let generation = app.open_generation;
            app.open(request.clone(), false, cx);
            assert!(!cancel.cancelled());
            assert_eq!(app.open_generation, generation);
            assert!(app.is_opening(&request));
        });
    })
    .unwrap();

    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert_eq!(app.status, "original response");
            assert!(!app.loading);
            assert!(!app.is_opening(&request));
            assert!(app.loading_request.is_none());
            let original = Cancellation::default();
            let superseded = Task::ready(Err(ServiceError::from("superseded response")));
            app.open_pending(
                request.clone(),
                false,
                Some((original.clone(), superseded)),
                cx,
            );
            app.open_pending(
                request.clone(),
                true,
                Some((
                    Cancellation::default(),
                    Task::ready(Err(ServiceError::from("refresh failed"))),
                )),
                cx,
            );
            assert!(
                original.cancelled(),
                "an explicit refresh restarts the request"
            );
        });
    })
    .unwrap();

    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert_eq!(app.status, "refresh failed");
            assert!(!app.loading);
            assert!(app.loading_request.is_none());
            let cancel = Cancellation::default();
            app.open_pending(
                request.clone(),
                false,
                Some((
                    cancel.clone(),
                    Task::ready(Err(ServiceError::from("late result"))),
                )),
                cx,
            );
            app.cancel_source_selection();
            assert!(cancel.cancelled());
            assert!(!app.is_opening(&request));
            assert!(app.loading_request.is_none());
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert_eq!(app.status, "Opening cancelled.");
            app.open_pending(
                request.clone(),
                false,
                Some((
                    Cancellation::default(),
                    Task::ready(Ok(opened("file.rs", "new"))),
                )),
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        assert!(app.active.is_some());
        assert!(!app.loading);
        assert!(app.loading_request.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_failed_open_with_no_review_keeps_its_cause_for_the_body_until_the_next_open(
    cx: &mut TestAppContext,
) {
    let (window, workbench) = offline_workbench(cx);
    let request = OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: "owner/repo#123".into(),
    };
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(app.open_failure.is_none());
            app.open_pending(
                request.clone(),
                false,
                Some((
                    Cancellation::default(),
                    Task::ready(Err(ServiceError::from("Select a login first."))),
                )),
                cx,
            );
            assert!(app.open_failure.is_none(), "nothing failed while it opens");
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert_eq!(app.status, "Select a login first.");
            let failure = app.open_failure.as_ref().expect("the failure is kept");
            assert_eq!(failure.message, "Select a login first.");
            assert_eq!(failure.request, request);
            app.track_status(cx);
            assert_eq!(app.status_message(), None, "the body already says it");
            app.open_pending(
                request.clone(),
                false,
                Some((
                    Cancellation::default(),
                    Task::ready(Ok(opened("file.rs", "new"))),
                )),
                cx,
            );
            assert!(app.open_failure.is_none(), "a new open clears it");
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        assert!(workbench.read(cx).active.is_some());
        assert!(workbench.read(cx).open_failure.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn same_id_refresh_survives_reopening_without_saving_the_view(cx: &mut TestAppContext) {
    use diffz_adapters::{service::Services, store::Store};
    use diffz_core::provider::{SavedView, WorkbenchServices};
    use std::sync::Arc;

    let state = tempfile::tempdir().unwrap();
    let request = OpenRequest::Fixture("F18".into());
    let fresh = Services::new(state.path(), false)
        .unwrap()
        .preview(request.clone(), Default::default())
        .unwrap()
        .snapshot;
    let id = fresh.id.clone();
    let selected = fresh.patch.files[1].id.clone();
    let mut saved = SavedView {
        revision: 7,
        selected_file: Some(selected.clone()),
        ..Default::default()
    };
    saved.preferences.toggle_reviewed(&fresh.patch.files[0].id);
    {
        let store = Store::open(state.path()).unwrap();
        let mut stale = fresh.clone();
        stale.comments.clear();
        stale.overview = Default::default();
        store.put_snapshot(&stale).unwrap();
        store.save_view(&id, &saved).unwrap();
    }
    let (window, workbench) = offline_workbench(cx);
    let services = Arc::new(Services::new(state.path(), false).unwrap());
    let original = cx
        .update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                let offline = std::mem::replace(&mut app.services, services);
                app.open(OpenRequest::Resume(id.clone()), false, cx);
                offline
            })
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(app.active.as_ref().unwrap().snapshot.comments.is_empty());
            // The store rejects a mismatched patch even if the source claims the current ID.
            let mut invalid = fresh.clone();
            invalid.origin = "not the saved source".into();
            app.open_pending(
                request.clone(),
                true,
                Some((
                    Default::default(),
                    Task::ready(Ok(diffz_core::provider::Opened {
                        snapshot: invalid,
                        view: saved.clone(),
                        drafts: vec![],
                    })),
                )),
                cx,
            );
        })
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(
                app.status.contains("Could not save the refreshed snapshot"),
                "{}",
                app.status
            );
            assert!(app.active.as_ref().unwrap().snapshot.comments.is_empty());
            assert!(!app.loading && app.offered.is_none());
            app.open(request, true, cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, _| {
            assert!(app.offered.is_none() && !app.loading, "{}", app.status);
            let active = app.active.as_ref().unwrap();
            assert_eq!(active.snapshot.comments.len(), 2);
            assert_eq!(active.progress, (1, 2));
            assert_eq!(app.viewport.as_ref().unwrap().borrow().file, selected);
            assert!(app.view_task.is_none());
            app.services = original;
        })
    })
    .unwrap();
    let reopened = Services::new(state.path(), false)
        .unwrap()
        .open(OpenRequest::Resume(id), Default::default())
        .unwrap();
    assert_eq!(
        reopened.snapshot.overview.description,
        fresh.overview.description
    );
    assert_eq!(reopened.snapshot.overview.decision, fresh.overview.decision);
    assert_eq!(reopened.snapshot.overview.checks, fresh.overview.checks);
    assert_eq!(
        serde_json::to_value(reopened.snapshot.comments).unwrap(),
        serde_json::to_value(fresh.comments).unwrap()
    );
    assert_eq!(
        serde_json::to_value(reopened.view).unwrap(),
        serde_json::to_value(saved).unwrap()
    );
}

#[gpui_kit::test]
fn a_failed_open_over_a_review_leaves_the_review_alone(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    let request = OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: "owner/repo#123".into(),
    };
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.open_pending(
                request.clone(),
                false,
                Some((
                    Cancellation::default(),
                    Task::ready(Ok(opened("file.rs", "new"))),
                )),
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            // The helper's review has an unsaved view, which would block the second open.
            let active = app.active.as_mut().unwrap();
            active.view_ack = active.view.revision;
            app.open_pending(
                request.clone(),
                false,
                Some((
                    Cancellation::default(),
                    Task::ready(Err(ServiceError::from("Could not reach the host."))),
                )),
                cx,
            );
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        assert_eq!(app.status, "Could not reach the host.");
        assert!(app.active.is_some());
        assert!(app.open_failure.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn home_loading_labels_follow_the_active_source_and_idle_home_requests_no_frame(
    cx: &mut TestAppContext,
) {
    assert_eq!(
        Workbench::opening_status(&OpenRequest::LocalWorktree("/repo".into())),
        "Opening local repository…",
    );
    assert_eq!(
        Workbench::opening_status(&OpenRequest::Resume(SnapshotId("saved".into()))),
        "Resuming saved review…",
    );
    assert_eq!(
        Workbench::opening_status(&OpenRequest::Patch("/tmp/test.patch".into())),
        "Opening test.patch…",
    );

    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, _| window.activate_window())
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.showing_home = true;
            assert_eq!(app.home.empty_loading_label(), None);
            app.home.refreshing = true;
            assert_eq!(app.home.empty_loading_label(), Some("Syncing inbox…"));
            app.home.nav = HomeNav::Continue;
            assert_eq!(app.home.empty_loading_label(), None);
            app.home.nav = HomeNav::Repo {
                provider: ProviderId::GITHUB,
                slug: "owner/repo".into(),
            };
            app.home.repo_loading = Some(HomeCache::repo_key(&ProviderId::GITHUB, "other/repo"));
            assert_eq!(app.home.empty_loading_label(), None);
            app.home.repo_loading = Some(HomeCache::repo_key(&ProviderId::GITHUB, "owner/repo"));
            assert_eq!(
                app.home.empty_loading_label(),
                Some("Loading open pull requests…"),
            );
            app.home.repo_loading = None;
            app.home.nav = HomeNav::Inbox;
            cx.notify();
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(window.simulate_next_frame(cx), 0, "dots wait between steps");
    })
    .unwrap();
    let notifications = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = notifications.clone();
    let _watch = cx.update(|cx| cx.observe(&workbench, move |_, _| count.set(count.get() + 1)));
    // Only the three changes of ink wake the view, even if the read takes longer.
    for expected in [1, 2, 3, 3] {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(120));
        cx.run_until_parked();
        assert_eq!(notifications.get(), expected);
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.home.refreshing = false;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.simulate_next_frame(cx), 0, "idle renders park");
    })
    .unwrap();
}

#[gpui_kit::test]
fn context_expands_after_a_cancelled_load_leaves_the_review_open(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    let patch = b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -20 +20 @@\n-old\n+new\n";
    let target = RemoteTarget {
        provider: ProviderId::GITHUB,
        repository: RepositoryKey {
            host: "github.com".into(),
            id: 1,
            owner: "owner".into(),
            name: "repo".into(),
        },
        account: "alice".into(),
        pr: 1,
        target_tip: "a".repeat(40),
        comparison_base: "b".repeat(40),
        head: "c".repeat(40),
        open: true,
        draft: false,
        merged: false,
        pending_review: false,
        compare: None,
        entire: None,
    };
    let mut review = opened("a.rs", "new");
    review.snapshot = Snapshot::new(
        "review".into(),
        diffz_core::patch::parse_patch(patch, Default::default()).unwrap(),
        Some(target),
        vec![],
    );
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(review, vec![], cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            // The debounced view save has not run; without this the open is refused.
            let active = app.active.as_mut().unwrap();
            active.view_ack = active.view.revision;
            let cancel = Cancellation::default();
            app.open_pending(
                OpenRequest::Remote {
                    provider: ProviderId::GITHUB,
                    address: "owner/repo#2".into(),
                },
                false,
                Some((cancel.clone(), Task::ready(Err(ServiceError::from("late"))))),
                cx,
            );
            assert!(app.loading, "{}", app.status);
            app.cancel_source_selection();
            assert!(cancel.cancelled());
            app.expand_context(ContextRequest::Above, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        assert!(!app.context_busy);
        assert!(
            app.status.starts_with("Added 10 unchanged lines"),
            "{}",
            app.status
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn home_defers_only_the_loading_frame_for_local_git(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.run_until_parked();
    let notifications = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = notifications.clone();
    let _watch = cx.update(|cx| cx.observe(&workbench, move |_, _| count.set(count.get() + 1)));
    let (send, receive) = smol::channel::bounded(1);
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.showing_home = true;
            let task = cx.background_spawn(async move { receive.recv().await.unwrap() });
            app.open_pending(
                OpenRequest::LocalWorktree("/repo".into()),
                false,
                Some((Cancellation::default(), task)),
                cx,
            );
            assert!(app.loading);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(notifications.get(), 0);
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(notifications.get(), 1);
    send.try_send(Err(ServiceError::from("read failed")))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        assert!(!app.loading);
        assert_eq!(app.status, "read failed");
    })
    .unwrap();
}

#[gpui_kit::test]
fn saved_excerpt_never_installs_and_retires_on_failure_or_supersession(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    let lines = || diffz_core::provider::SavedExcerpt {
        path: "f".into(),
        revision: "o/r #1 · 12345678".into(),
        rows: opened("f", "saved").snapshot.patch.files[0].hunks[0]
            .rows
            .iter()
            .map(|r| r.into_owned())
            .collect(),
    };
    let request = |pr| OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: format!("o/r#{pr}"),
    };
    let failed = || {
        Some((
            Cancellation::default(),
            Task::ready(Err(ServiceError::from("unavailable"))),
        ))
    };
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.open_pending(request(1), false, failed(), cx);
            let (tx, rx) = smol::channel::bounded(1);
            tx.try_send(lines()).unwrap();
            app.watch_excerpt(rx, cx);
            assert!(app.saved_excerpt.is_some());
            assert!(app.active.is_none() && app.viewport.is_none());
            assert!(app.loading && app.last_request.is_none());
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(app.saved_excerpt.is_none() && app.active.is_none());
            assert!(app.open_failure.is_some());
            app.open_pending(request(1), false, failed(), cx);
            let (tx, rx) = smol::channel::bounded(1);
            app.watch_excerpt(rx, cx);
            app.open_pending(request(2), false, failed(), cx);
            tx.try_send(lines()).unwrap();
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(app.saved_excerpt.is_none() && app.active.is_none());
            app.open_pending(request(1), false, failed(), cx);
            let (tx, rx) = smol::channel::bounded(1);
            tx.try_send(lines()).unwrap();
            app.watch_excerpt(rx, cx);
            assert!(app.saved_excerpt.is_some());
            app.cancel_source_selection();
            assert!(app.saved_excerpt.is_none() && app.active.is_none());
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn handoff_excerpt_keeps_the_current_reader_and_focus_until_install(cx: &mut TestAppContext) {
    use super::rich_ownership_test::rooted_workbench;
    use diffz_core::provider::SavedExcerpt;
    let (view, cx) = rooted_workbench(cx);
    let old = opened("old.rs", "original");
    let old_id = old.snapshot.id.clone();
    let request = OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: "owner/repo#123".into(),
    };
    cx.update(|w, c| {
        view.update(c, |app, c| {
            w.activate_window();
            app.install(old, vec![], c);
            app.diff_focus.focus(w, c);
        })
    });
    cx.run_until_parked();
    let (send, receive) = smol::channel::bounded(1);
    let (emit, rx) = super::source::excerpt_channel(&request).unwrap();
    cx.update(|_, c| {
        view.update(c, |app, c| {
            let active = app.active.as_mut().unwrap();
            active.view_ack = active.view.revision;
            let task = c.background_spawn(async move { receive.recv().await.unwrap() });
            app.open_pending(
                request.clone(),
                false,
                Some((Cancellation::default(), task)),
                c,
            );
            app.watch_excerpt(rx, c);
        })
    });
    emit(SavedExcerpt {
        revision: "owner/repo #123 · 12345678".into(),
        path: "saved.rs".into(),
        rows: opened("saved.rs", "preview").snapshot.patch.files[0].hunks[0]
            .rows
            .iter()
            .map(|r| r.into_owned())
            .collect(),
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        let app = view.read(c);
        assert!(app.is_opening(&request));
        assert_eq!(app.active.as_ref().unwrap().snapshot.id, old_id);
        assert!(app.diff_focus.is_focused(w));
    });
    let bounds = cx.debug_bounds("opening-saved-preview").unwrap();
    assert!(
        bounds.size.height > gpui_kit::px(80.) && bounds.size.width > gpui_kit::px(300.),
        "{bounds:?}"
    );
    let live = opened("current.rs", "pushed");
    let id = live.snapshot.id.clone();
    send.try_send(Ok(live)).unwrap();
    cx.run_until_parked();
    cx.update(|_, c| {
        let app = view.read(c);
        assert_eq!(app.active.as_ref().unwrap().snapshot.id, id);
        assert!(app.saved_excerpt.is_none() && !app.loading);
    });
    assert!(cx.debug_bounds("opening-saved-preview").is_none());
}

#[gpui_kit::test]
fn github_loading_frame_yields_to_saved_lines_but_has_a_deadline(cx: &mut TestAppContext) {
    use std::{cell::Cell, rc::Rc, time::Duration};
    let (window, workbench) = offline_workbench(cx);
    cx.run_until_parked();
    let notifications = Rc::new(Cell::new(0));
    let count = notifications.clone();
    let _watch = cx.update(|cx| cx.observe(&workbench, move |_, _| count.set(count.get() + 1)));
    // Hold the source read behind a pending write so the timer is deterministic.
    let (pending, done) = smol::channel::bounded(1);
    let request = OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: "owner/repo#123".into(),
    };
    let (send, rx) = super::source::excerpt_channel(&request).unwrap();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.recent_write = Some(pending);
            app.open(request.clone(), false, cx);
            app.watch_excerpt(rx, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(notifications.get(), 0);
    send(diffz_core::provider::SavedExcerpt {
        revision: "owner/repo #123 · 12345678".into(),
        path: "saved.rs".into(),
        rows: opened("saved.rs", "saved").snapshot.patch.files[0].hunks[0]
            .rows
            .iter()
            .map(|r| r.into_owned())
            .collect(),
    });
    cx.run_until_parked();
    assert_eq!(notifications.get(), 1);
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        notifications.get(),
        1,
        "no redundant loading frame after saved lines"
    );
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.cancel_source_selection();
            app.open(request, false, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(notifications.get(), 1);
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    assert_eq!(
        notifications.get(),
        2,
        "show progress if no excerpt arrives"
    );
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, _| app.cancel_source_selection());
    })
    .unwrap();
    drop(done);
    cx.run_until_parked();
}

#[gpui_kit::test]
fn late_checks_cannot_overwrite_a_second_install_of_the_same_revision(cx: &mut TestAppContext) {
    use diffz_adapters::service::Services;
    use diffz_core::{provider::WorkbenchServices, review_details::PendingChecks};
    use std::sync::Arc;

    let state = tempfile::tempdir().unwrap();
    let services = Arc::new(Services::new(state.path(), false).unwrap());
    let make_review = || {
        services
            .preview(OpenRequest::Fixture("F18".into()), Default::default())
            .unwrap()
    };
    let mut first = make_review();
    let mut second = make_review();
    let id = first.snapshot.id.clone();
    assert_eq!(id, second.snapshot.id);
    second.snapshot.title = "New capture".into();
    let pending = Arc::new(PendingChecks::default());
    first.snapshot.overview.pending_checks = Some(pending.clone());
    let (window, app) = offline_workbench(cx);
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.services = services.clone();
            app.install(first, vec![], cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    let keep_first = cx
        .update_window(window, |_, _, cx| {
            app.update(cx, |app, cx| {
                // Simulate an outstanding reader that still owns the old snapshot.
                let old = app.active.as_ref().unwrap().snapshot.clone();
                app.install(second, vec![], cx);
                old
            })
        })
        .unwrap();
    cx.run_until_parked();
    pending.finish(Default::default());
    cx.run_until_parked();
    let saved = services
        .preview(OpenRequest::Resume(id), Default::default())
        .unwrap()
        .snapshot;
    assert_eq!(saved.title, "New capture");
    assert!(!saved.overview.checks.is_empty());
    drop(keep_first);
}
