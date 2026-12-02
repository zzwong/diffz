use super::{
    Workbench,
    rich_ownership_test::{offline_workbench, opened},
};
use crate::home::state::HomeNav;
use diffz_core::{
    domain::{ProviderId, SnapshotId},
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
        assert!(window.simulate_next_frame(cx) > 0, "syncing animates");
        workbench.update(cx, |app, cx| {
            app.home.refreshing = false;
            cx.notify();
        });
        window.render_frame(cx);
        assert_eq!(window.simulate_next_frame(cx), 0, "idle renders park");
    })
    .unwrap();
}
