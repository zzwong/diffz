//! The context panel's kinds: which a review has, what the header says and what the menu does.
use super::{
    ApprovalRead, ApprovalsView, Workbench,
    conversation::workbench_tests::entire_review,
    rich_ownership_test::{offline_workbench, opened, rooted_workbench},
};
use crate::commands::Command;
use crate::review_panels::{CheckGroup, ContextKind};
use diffz_core::{
    provider::{Cancellation, OpenRequest, Opened},
    review_details::{AgentSessions, Check, SessionCoverage},
};
use gpui_kit::{
    AppContext, Element, ElementId, Entity, ScrollDelta, Task, TestAppContext, VisualTestContext,
    Window, accesskit, point, px, size, test::TestWindowExt,
};

mod activation;
mod gitlab_suggestions;

fn with_sessions() -> Opened {
    let mut review = opened("a.rs", "new");
    review.snapshot.overview.sessions = Some(AgentSessions {
        coverage: SessionCoverage::Complete,
        rows: vec![],
        url: None,
    });
    review
}

/// What assistive technology reads from the selector the header draws: its name and whether
/// it says its menu is open.
fn selector_node(app: &Workbench, cx: &mut gpui_kit::Context<Workbench>) -> accesskit::Node {
    let control = app.context_selector(app.shown_kind(), cx).control();
    let mut node = accesskit::Node::new(control.a11y_role().expect("the selector is a button"));
    control.write_a11y_info(&mut node);
    node
}

fn selector_name(app: &Workbench, cx: &mut gpui_kit::Context<Workbench>) -> String {
    selector_node(app, cx)
        .label()
        .expect("the selector has a name")
        .to_string()
}

/// Draws twice, which lets the selector report where it is so its menu can open.
fn settle(window: &mut Window, cx: &mut gpui_kit::App) {
    window.render_frame(cx);
    window.render_frame(cx);
}

#[gpui_kit::test]
fn the_selector_names_each_kind_whether_or_not_the_pointer_is_on_the_panel(
    cx: &mut TestAppContext,
) {
    for (review, count) in [(opened("a.rs", "new"), 6), (with_sessions(), 7)] {
        let (window, workbench) = offline_workbench(cx);
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.install(review, vec![], cx);
                app.showing_home = false;
                app.inspector_visible = true;
            });
            settle(window, cx);
            let kinds = workbench.read(cx).available_kinds();
            assert_eq!(kinds.len(), count);
            for &kind in kinds {
                for hovered in [true, false] {
                    workbench.update(cx, |app, cx| {
                        app.choose_kind(kind, window, cx);
                        app.overview_hovered = hovered;
                    });
                    settle(window, cx);
                    workbench.update(cx, |app, cx| {
                        assert_eq!(app.shown_kind(), kind);
                        assert_eq!(selector_name(app, cx), kind.label());
                    });
                }
            }
        })
        .unwrap();
    }
}

#[gpui_kit::test]
fn a_panel_over_a_narrow_window_leaves_the_toolbar_uncovered(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    let mut visual = VisualTestContext::from_window(window, cx);
    // The window's minimum size, below the width where the panel docks beside the diff.
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.showing_home = false;
            app.inspector_visible = true;
        });
        settle(window, cx);
    });
    let toolbar = visual
        .debug_bounds("toolbar")
        .expect("the toolbar is drawn");
    let panel = visual
        .debug_bounds("inspector-overlay")
        .expect("the panel floats over the diff");
    assert!(
        panel.top() >= toolbar.bottom(),
        "the panel starts at {:?}, over the toolbar that ends at {:?}",
        panel.top(),
        toolbar.bottom()
    );
}

fn linked_checks(path: &str, results: &[&str]) -> Opened {
    let mut review = opened(path, "new");
    review.snapshot.overview.checks = results
        .iter()
        .enumerate()
        .map(|(index, result)| Check {
            kind: "Job".into(),
            name: format!("Job {index}"),
            status: "completed".into(),
            conclusion: Some((*result).into()),
            url: Some(format!("https://ci.example/jobs/{index}")),
        })
        .collect();
    review
}

#[gpui_kit::test]
fn summary_cells_fit_the_narrow_panel_and_return_focus_to_its_title(cx: &mut TestAppContext) {
    let mut review = opened("src/review.rs", "new");
    diffz_adapters::fixtures::decorate(&mut review.snapshot, "F18");
    let (app, visual) = narrow_checks(review, cx);
    visual.update(|window, cx| {
        // F18 has two messages in one thread and one conversation comment.
        for (index, (kind, count, key)) in [
            (ContextKind::Comments, 2, "enter"),
            (ContextKind::Checks, 4, "space"),
            (ContextKind::Annotations, 0, "enter"),
        ]
        .into_iter()
        .enumerate()
        {
            app.update(cx, |app, cx| {
                app.choose_kind(ContextKind::Description, window, cx)
            });
            settle(window, cx);
            assert_eq!(app.read(cx).kind_count(kind), Some(count));
            window.press("down", cx);
            window.press("down", cx);
            for _ in 0..index {
                window.press("tab", cx);
            }
            // The summary tracks focus for its three implicit tab stops.
            // The view opened by the key identifies the focused button.
            assert_eq!(window.find("review-summary").focused(), Some(true));
            let control = window.find(format!("summary-{}", kind.id()));
            assert!(control.visible());
            let ring = control.bounds().dilate(px(3.));
            let viewport = window.find("overview-scroll-description").bounds();
            assert_eq!(viewport.intersect(&ring), ring);
            window.press(key, cx);
            settle(window, cx);
            assert_eq!(app.read(cx).shown_kind(), kind);
            assert!(app.read(cx).context_selector.is_focused(window));
        }
        window.press("right", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Lenses);
        window.press("right", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Evidence);
        window.press("right", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Description);
        window.press("down", cx);
        window.press("down", cx);
        window.press("right", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Comments);
        assert!(app.read(cx).context_selector.is_focused(window));
    });
}

fn description(
    review: Opened,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (app, visual) = narrow_checks(review, cx);
    visual.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.choose_kind(ContextKind::Description, window, cx)
        });
        settle(window, cx);
    });
    (app, visual)
}

fn assert_description_ring(window: &Window, id: impl Into<ElementId>) {
    let control = window.find(id);
    let viewport = window.find("overview-scroll-description").bounds();
    let ring = control.bounds().dilate(px(3.));
    assert!(
        control.visible() && viewport.intersect(&ring) == ring,
        "{:?}: {ring:?} outside {viewport:?}",
        control.path()
    );
}

fn long_change() -> Opened {
    let mut review = entire_review();
    review.snapshot.overview.trail = Some(diffz_core::trail::TrailIntent {
        number: 42,
        title: "Project intent".into(),
        intent: Some("Keep the greeting short.".repeat(160)),
    });
    review
}

#[gpui_kit::test]
fn summary_reveals_each_new_focus_without_undoing_manual_scroll(cx: &mut TestAppContext) {
    let (app, visual) = description(long_change(), cx);
    visual.update(|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
        let comments = window.focused(cx).unwrap();
        for (key, id) in [
            ("tab", "summary-checks"),
            ("tab", "summary-annotations"),
            ("shift-tab", "summary-checks"),
            ("shift-tab", "summary-comments"),
        ] {
            let old_focus = window.focused(cx).unwrap();
            window.press("end", cx);
            settle(window, cx);
            assert!(!window.find(id).visible());
            assert!(old_focus.is_focused(window));
            window.press(key, cx);
            settle(window, cx);
            assert!(!old_focus.is_focused(window));
            assert_eq!(window.find("review-summary").focused(), Some(true));
            assert_description_ring(window, id);
        }
        assert!(comments.is_focused(window));
        window.scroll(
            "overview-scroll-description",
            ScrollDelta::Pixels(point(px(0.), px(-325.))),
            cx,
        );
        settle(window, cx);
        assert!(comments.is_focused(window));
        assert!(!window.find("summary-comments").visible());
        window.press("tab", cx);
        assert_description_ring(window, "summary-checks");
        window.press("enter", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Checks);
        assert!(app.read(cx).context_selector.is_focused(window));
    });
}

#[gpui_kit::test]
fn summary_release_elsewhere_leaves_the_next_press_available(cx: &mut TestAppContext) {
    use gpui_kit::{InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};
    let (app, visual) = description(long_change(), cx);
    visual.update(|w, c| {
        for key in ["down", "down", "tab", "tab", "end"] {
            w.press(key, c);
        }
        let keystroke = Keystroke::parse("enter").unwrap();
        w.dispatch_event(
            KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            }
            .to_platform_input(),
            c,
        );
        settle(w, c);
        assert_description_ring(w, "summary-annotations");
        w.press("tab", c);
        assert_eq!(w.find("trail-action").focused(), Some(true));
        w.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), c);
        w.press("shift-tab", c);
        w.press("enter", c);
        assert_eq!(app.read(c).shown_kind(), ContextKind::Annotations);
    });
}

#[gpui_kit::test]
fn summary_enter_follows_the_focused_shortcut_after_clipping(cx: &mut TestAppContext) {
    clipped_summary(cx, "enter");
}

#[gpui_kit::test]
fn summary_space_follows_the_focused_shortcut_after_clipping(cx: &mut TestAppContext) {
    clipped_summary(cx, "space");
}

fn clipped_summary(cx: &mut TestAppContext, key: &'static str) {
    use gpui_kit::{InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};
    const LIST: &str = "overview-scroll-description";
    let (app, visual) = description(long_change(), cx);
    for kind in [
        ContextKind::Comments,
        ContextKind::Checks,
        ContextKind::Annotations,
    ] {
        let id = format!("summary-{}", kind.id());
        for when in ["end", "wheel", "during", "away and back"] {
            visual.update(|w, c| {
                app.update(c, |a, c| a.choose_kind(ContextKind::Description, w, c));
                settle(w, c);
                w.press("down", c);
                w.press("down", c);
                if kind != ContextKind::Comments {
                    w.press("tab", c);
                }
                if kind == ContextKind::Annotations {
                    w.press("tab", c);
                }
                assert_description_ring(w, id.clone());
                let keystroke = Keystroke::parse(key).unwrap();
                let down = |is_held| {
                    KeyDownEvent {
                        keystroke: keystroke.clone(),
                        is_held,
                        prefer_character_input: false,
                    }
                    .to_platform_input()
                };
                let pressed = matches!(when, "during" | "away and back");
                if pressed {
                    w.dispatch_event(down(false), c);
                }
                if when == "end" {
                    w.press("end", c);
                } else {
                    let delta =
                        w.find(LIST).bounds().top() - w.find(id.clone()).bounds().top() - px(5.);
                    w.scroll(LIST, ScrollDelta::Pixels(point(px(0.), delta)), c);
                }
                settle(w, c);
                assert!(w.find(id.clone()).bounds().top() < w.find(LIST).bounds().top());
                if when == "away and back" {
                    w.scroll(LIST, ScrollDelta::Pixels(point(px(0.), px(500.))), c);
                    settle(w, c);
                }
                if !pressed {
                    w.dispatch_event(down(false), c);
                }
                settle(w, c);
                let up = || {
                    KeyUpEvent {
                        keystroke: keystroke.clone(),
                    }
                    .to_platform_input()
                };
                // A duplicate down can arrive without the repeat flag. X11 can
                // also deliver marked repeat pairs after a synthetic release.
                for held in [false, true, true] {
                    w.dispatch_event(down(held), c);
                    settle(w, c);
                }
                assert_eq!(app.read(c).shown_kind(), ContextKind::Description);
                w.dispatch_event(up(), c);
                settle(w, c);
                assert_eq!(app.read(c).shown_kind(), kind, "{id} {when}");
                assert!(app.read(c).context_selector.is_focused(w));
            });
        }
    }
}

#[gpui_kit::test]
fn approval_history_reveals_focus_then_the_first_result(cx: &mut TestAppContext) {
    let (app, visual) = description(long_change(), cx);
    visual.update(|window, cx| {
        app.update(cx, |app, _| {
            app.approvals = Some(ApprovalsView {
                snapshot: app.active.as_ref().unwrap().snapshot.id.clone(),
                open: false,
                read: ApprovalRead::Loading,
                cancel: Cancellation::default(),
            });
        });
        for key in ["down", "down", "tab", "tab", "end", "tab"] {
            window.press(key, cx);
        }
        assert_description_ring(window, "trail-action");
        window.press("tab", cx);
        assert_description_ring(window, "history-action");
        assert_eq!(window.find("history-action").focused(), Some(true));
        window.press("enter", cx);
        settle(window, cx);
        assert!(app.read(cx).approvals.as_ref().unwrap().open);
        assert_description_ring(window, "history-action");
        app.update(cx, |app, cx| {
            app.approvals.as_mut().unwrap().read =
                ApprovalRead::Read(vec![diffz_core::trail::ApprovalEvent {
                    id: "1".into(),
                    author: "Sam".into(),
                    event: "approve".into(),
                    body: None,
                    commit: None,
                    created_at: "2026-01-01T00:00:00Z".into(),
                }]);
            cx.notify();
        });
        settle(window, cx);
        assert_description_ring(window, "history-action");
        let first = window.find(("approval-entry", 0usize));
        let viewport = window.find("overview-scroll-description").bounds();
        assert!(first.visible());
        assert_eq!(viewport.intersect(&first.bounds()), first.bounds());
        window.press("shift-tab", cx);
        assert_description_ring(window, "trail-action");
        assert_eq!(window.find("trail-action").focused(), Some(true));
        activation::hide_and_reveal(window, cx, "description", "trail-action", "end");
        window.press("tab", cx);
        activation::hide_and_reveal(window, cx, "description", "history-action", "home");
        assert!(app.read(cx).approvals.as_ref().unwrap().open);
        window.press("space", cx);
        assert!(!app.read(cx).approvals.as_ref().unwrap().open);
    });
}

#[gpui_kit::test]
fn local_drafts_count_in_the_shortcut_and_checks_need_no_provider(cx: &mut TestAppContext) {
    let (app, visual) = description(opened("greeting.txt", "Hello"), cx);
    visual.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.new_draft_file(window, cx);
            app.edit_draft("Keep the greeting.".into(), cx);
        });
        window.press("escape", cx);
        app.update(cx, |app, cx| {
            app.choose_kind(ContextKind::Description, window, cx)
        });
        settle(window, cx);
        assert_eq!(app.read(cx).kind_count(ContextKind::Comments), Some(1));
        assert_eq!(window.find("summary-comments").label(), Some("Comments: 1"));
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Comments);
        assert_eq!(app.read(cx).active.as_ref().unwrap().drafts.len(), 1);
        window.press("right", cx);
        assert_eq!(
            window.find("checks-missing").label(),
            Some("This local review has no saved checks.")
        );
    });
}

#[gpui_kit::test]
fn a_compare_without_checks_is_not_an_empty_provider_report(cx: &mut TestAppContext) {
    use diffz_core::domain::{CompareRefs, ProviderId};
    for provider in [ProviderId::GITHUB, ProviderId::GITLAB] {
        let mut review = entire_review();
        let remote = review.snapshot.remote.as_mut().unwrap();
        remote.provider = provider;
        remote.compare = Some(CompareRefs {
            base: "a".into(),
            head: "b".into(),
            direct: false,
        });
        review.snapshot.overview.captured_at = Some(1);
        let (_, visual) = narrow_checks(review, cx);
        visual.update(|window, _| {
            assert_eq!(
                window.find("checks-compare").label(),
                Some("Checks are not captured for this compare.")
            );
        });
    }
    let mut review = entire_review();
    review.snapshot.overview.captured_at = Some(1);
    let (_, visual) = narrow_checks(review, cx);
    visual.update(|window, _| {
        assert_eq!(
            window.find("checks-empty").label(),
            Some("This revision reported no checks.")
        );
    });
}

#[gpui_kit::test]
fn delayed_checks_show_loading_until_the_installed_capture_finishes(cx: &mut TestAppContext) {
    use diffz_core::review_details::PendingChecks;
    use std::sync::Arc;
    let pending = Arc::new(PendingChecks::default());
    let mut review = linked_checks("a.rs", &[]);
    review.snapshot.overview.pending_checks = Some(pending.clone());
    let (app, visual) = narrow_checks(review, cx);
    visual.update(|window, cx| {
        assert_eq!(app.read(cx).kind_count(ContextKind::Checks), None);
        assert!(window.try_find("checks-loading").is_some());
        assert!(window.try_find("checks-empty").is_none());
    });
    pending.finish(linked_checks("a.rs", &["failure"]).snapshot.overview);
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        assert_eq!(app.read(cx).kind_count(ContextKind::Checks), Some(1));
        assert!(window.try_find("checks-loading").is_none());
        assert!(window.find(("check-details", 0usize)).visible());
    });
}

#[gpui_kit::test]
fn empty_checks_follow_the_collection_result_not_the_notice_text(cx: &mut TestAppContext) {
    use diffz_core::review_details::{CheckCollection, ReviewNotice};
    for (collection, empty) in [
        (Some(CheckCollection::Complete), true),
        (Some(CheckCollection::Incomplete), false),
        (None, false),
    ] {
        let mut review = entire_review();
        review.snapshot.remote.as_mut().unwrap().provider = diffz_core::domain::ProviderId::GITLAB;
        let overview = &mut review.snapshot.overview;
        overview.captured_at = Some(1);
        overview.check_collection = collection;
        overview
            .notices
            .push(ReviewNotice::Error("Read failed.".into()));
        let (_, visual) = narrow_checks(review, cx);
        visual.update(|window, _| {
            assert_eq!(window.try_find("checks-empty").is_some(), empty);
        });
    }
}

#[gpui_kit::test]
fn hosted_checks_keep_the_provider_recovery_action(cx: &mut TestAppContext) {
    let (_, visual) = narrow_checks(entire_review(), cx);
    visual.update(|window, _| {
        assert_eq!(window.find("checks-missing").label(), Some("The saved review did not capture the checks; reload it from the provider to bring them in."));
    });
}

#[gpui_kit::test]
fn sessions_reveal_each_copy_action_after_keys_and_wheel_scrolling(cx: &mut TestAppContext) {
    let mut review = entire_review();
    review.snapshot.overview.sessions = Some(AgentSessions {
        coverage: SessionCoverage::Complete,
        rows: (0..10)
            .map(|index| diffz_core::review_details::AgentSession {
                id: format!("session-{index}"),
                agent: Some("Demo".into()),
                model: None,
                started_at: Some("2026-01-01T00:00:00Z".into()),
                last_activity_at: None,
            })
            .collect(),
        url: Some("https://entire.com/et/acme/-/trails/42".into()),
    });
    let (app, visual) = narrow_checks(review, cx);
    visual.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.choose_kind(ContextKind::Sessions, window, cx)
        });
        settle(window, cx);
        let check = |window: &Window, index: usize| {
            let viewport = window.find("overview-scroll-sessions").bounds();
            let item = window.find(("session-action", index));
            assert_eq!(item.focused(), Some(true));
            let ring = item.bounds().dilate(px(3.));
            assert_eq!(viewport.intersect(&ring), ring, "session {index}");
        };
        window.press("down", cx);
        window.press("down", cx);
        check(window, 0);
        let status = app.read(cx).status.clone();
        window.press("enter", cx);
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "session-0"
        );
        assert_eq!(
            app.read(cx).status,
            status,
            "Copy ID gives its own feedback"
        );
        activation::hide_and_reveal(window, cx, "sessions", ("session-action", 0usize), "end");
        window.press("end", cx);
        assert!(!window.find(("session-action", 0usize)).visible());
        for index in 1..10 {
            window.press("tab", cx);
            check(window, index);
        }
        window.press("tab", cx);
        assert_eq!(window.find("sessions-footer").focused(), Some(true));
        activation::hide_and_reveal(window, cx, "sessions", "sessions-footer", "home");
        window.press("home", cx);
        assert!(!window.find("sessions-footer").visible());
        for index in (0..10).rev() {
            window.press("shift-tab", cx);
            check(window, index);
        }
        for (delta, key, index) in [(-400., "tab", 1), (-400., "shift-tab", 0)] {
            window.scroll(
                "overview-scroll-sessions",
                ScrollDelta::Pixels(point(px(0.), px(delta))),
                cx,
            );
            settle(window, cx);
            assert!(!window.find(("session-action", index)).visible());
            window.press(key, cx);
            check(window, index);
        }
    });
}

fn commit_range() -> Opened {
    use diffz_core::commits::{CommitInfo, CommitList};
    let mut review = opened("greeting.txt", "Hello");
    review.snapshot.overview.commits = Some(CommitList {
        root: Some("demo".into()),
        truncated: false,
        commits: (1..=20)
            .map(|i| CommitInfo {
                sha: format!("{i:040x}"),
                parent: None,
                other_parents: vec![],
                subject: format!("Greeting {i}"),
                trailers: vec![],
                files: vec![],
            })
            .collect(),
    });
    review
}

#[gpui_kit::test]
fn description_reveals_commit_actions_in_a_long_range(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (app, visual) = description(commit_range(), cx);
    visual.update(|window, cx| {
        for key in ["down", "down", "tab", "tab"] {
            window.press(key, cx);
        }
        for index in 0..20usize {
            window.press("tab", cx);
            let action = ("commit-action", index);
            assert_eq!(window.find(action).focused(), Some(true));
            assert_description_ring(window, action);
        }
        for key in ["enter", "space"] {
            window.press("home", cx);
            assert!(!window.find(("commit-action", 19usize)).visible());
            window.press(key, cx);
            settle(window, cx);
            assert_description_ring(window, ("commit-action", 19usize));
            super::commits_test::expect_open(&app, cx, 19);
        }
        app.update(cx, |a, _| {
            a.services = std::sync::Arc::new(super::rich_ownership_test::Offline {
                next: Some(opened("next.txt", "Next")),
                ..Default::default()
            });
        });
        window.press("enter", cx);
    });
    visual.run_until_parked();
    visual.update(|w, cx| {
        assert!(app.read(cx).diff_focus.is_focused(w));
        w.press("f1", cx);
        assert_eq!(app.read(cx).panel, super::Panel::Keys);
    });
}

#[gpui_kit::test]
fn a_long_local_title_gives_both_revisions_the_full_panel_width(cx: &mut TestAppContext) {
    let mut review = opened("greeting.txt", "Hello");
    let title = "/projects/examples/greeting/demo · base…main · f07109fd1b3c → 1d968710fb72";
    review.snapshot.title = title.into();
    review.snapshot.local = Some(diffz_core::domain::LocalRepository {
        root: "/projects/examples/greeting/demo".into(),
        capture: diffz_core::domain::LocalCapture::Compare,
        base: Some("f07109fd1b3c0000000000000000000000000000".into()),
    });
    let (_, visual) = description(review, cx);
    visual.update(|window, _| {
        let heading = window.find("description-title");
        assert_eq!(heading.label(), Some(title));
        let revisions = window.find("description-revisions").bounds();
        assert!(revisions.top() > heading.bounds().top());
        assert_eq!(
            revisions.size.width,
            heading.bounds().size.width - crate::design::TEXT_EDGE * 2.
        );
        assert_eq!(
            revisions.size.height,
            px(crate::design::Role::Title.line_height())
        );
        assert_eq!(heading.bounds().intersect(&revisions), revisions);
    });
}

#[gpui_kit::test]
fn description_omits_only_the_matching_review_identity(cx: &mut TestAppContext) {
    use diffz_core::domain::ProviderId;
    for (provider, suffix) in [
        (ProviderId::GITHUB, "acme/widget #7"),
        (ProviderId::GITLAB, "acme/widget !7"),
    ] {
        let mut review = entire_review();
        review.snapshot.remote.as_mut().unwrap().provider = provider;
        review.snapshot.title = format!("Retry · follow up on {suffix} · {suffix}");
        let (_, visual) = description(review, cx);
        visual.update(|w, _| {
            let title = format!("Retry · follow up on {suffix}");
            assert_eq!(w.find("description-title").label(), Some(title.as_str()));
        });
    }
}

#[gpui_kit::test]
fn hosted_arrows_wrap_without_losing_the_title_repository_or_number(cx: &mut TestAppContext) {
    use diffz_core::domain::ProviderId;
    for (provider, title) in [
        (
            ProviderId::GITLAB,
            "Migrate storage from our local caches → shared storage with automatic retries · team/sub/repo !7",
        ),
        (
            ProviderId::GITHUB,
            "Review · cache → queue → shared storage with automatic retries · team/repo #42",
        ),
        (
            ProviderId::GITHUB,
            "Compare the imported examples for team/repo #42 · f07109fd1b3c → 1d968710fb72",
        ),
    ] {
        let mut review = entire_review();
        review.snapshot.remote.as_mut().unwrap().provider = provider;
        review.snapshot.title = title.into();
        let (_, visual) = description(review, cx);
        visual.update(|window, _| {
            let heading = window.find("description-title");
            assert!(window.try_find("description-revisions").is_none());
            let painted = gpui_kit::base::test_support::texts(window);
            let words: Vec<_> = painted
                .iter()
                .filter(|t| t.path().starts_with(heading.path()) && t.visible())
                .map(|t| {
                    assert_eq!(heading.bounds().intersect(&t.bounds()), t.bounds());
                    t.text()
                })
                .collect();
            assert_eq!(words.join(" "), title);
            assert!(
                heading.bounds().size.height >= px(crate::design::Role::Title.line_height() * 2.)
            );
        });
    }
}

#[gpui_kit::test]
fn a_long_repository_in_an_arrow_title_wraps_inside_the_description(cx: &mut TestAppContext) {
    let repo = "example/the-example-repository-for-lightweight-build-status-monitoring";
    let title =
        format!("Move the build queue → shared storage and keep local caches warm · {repo} #42");
    let mut review = entire_review();
    review.snapshot.remote.as_mut().unwrap().provider = diffz_core::domain::ProviderId::GITHUB;
    review.snapshot.title = title.clone();
    let (app, visual) = description(review, cx);
    for width in [280., 400.] {
        visual.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.preferred_widths.overview = width;
                cx.notify();
            });
            settle(window, cx);
            assert_eq!(
                window.find("review-overview").bounds().size.width,
                px(width)
            );
            let heading = window.find("description-title");
            assert_eq!(heading.label(), Some(title.as_str()));
            let painted = gpui_kit::base::test_support::texts(window);
            let mut words = painted
                .iter()
                .filter(|t| t.path().starts_with(heading.path()) && t.visible());
            let path = words.find(|t| t.text() == repo).unwrap().bounds();
            let number = words.find(|t| t.text() == "#42").unwrap().bounds();
            assert!(path.size.height >= px(crate::design::Role::Title.line_height() * 2.));
            assert!(path.right() <= heading.bounds().right() - crate::design::TEXT_EDGE);
            assert!(number.top() >= path.bottom());
            assert_eq!(heading.bounds().intersect(&number), number);
        });
    }
}

fn release_review() -> Opened {
    let mut review = entire_review();
    let remote = review.snapshot.remote.as_mut().unwrap();
    remote.provider = diffz_core::domain::ProviderId::GITHUB;
    remote.compare = Some(diffz_core::domain::CompareRefs {
        base: "v1".into(),
        head: "v2".into(),
        direct: false,
    });
    review.snapshot.overview.releases = vec![diffz_core::review_details::Release {
        tag: Some("v2".into()),
        commit: remote.head.clone(),
        date: None,
        commits: 1,
        files: vec![diffz_core::review_details::ReleaseFile {
            path: "new.txt".into(),
            additions: 1,
            deletions: 0,
            previous: None,
        }],
        notes: Some("Shorten the greeting.".into()),
        url: Some("https://example.com/v2".into()),
        shas: vec![],
    }];
    review.snapshot.overview.description = Some("More details. ".repeat(160));
    review
}

#[gpui_kit::test]
fn a_release_row_keeps_focus_when_enter_applies_and_clears_the_filter(cx: &mut TestAppContext) {
    use diffz_core::{palette::Palette, theme::Theme};

    // The middle two palettes switch hover treatments when the row becomes current.
    for selection in ["#504945", "#696969", "#6a6a6a", "#6c6c6c"] {
        let palette = include_str!("../../../core/tests/fixtures/themes/gruvbox/colors.toml")
            .replace("#504945", selection);
        let (app, visual) = description(release_review(), cx);
        visual.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.theme = Some(Theme::from_palette(Palette::parse(&palette).unwrap()));
                cx.notify();
            });
            settle(window, cx);
            for key in ["down", "down", "tab", "tab", "tab"] {
                window.press(key, cx);
            }
            // A strong handle would keep the row's implicit focus alive for the test.
            let focus = window.focused(cx).unwrap().downgrade();
            for expected in [Some(0), None] {
                window.press("enter", cx);
                settle(window, cx);
                assert_eq!(app.read(cx).release_filter, expected, "{selection}");
                assert!(
                    focus.upgrade().is_some_and(|f| f.is_focused(window)),
                    "{selection}"
                );
                assert_description_ring(window, ("release", 0usize));
            }
            for expected in [Some(0), None] {
                window.click(("release", 0usize), cx);
                settle(window, cx);
                assert_eq!(app.read(cx).release_filter, expected, "{selection}");
            }
        });
    }
}

#[gpui_kit::test]
fn refreshing_returns_only_the_disappearing_release_reset_to_the_selector(cx: &mut TestAppContext) {
    for on_reset in [true, false] {
        let (app, visual) = description(release_review(), cx);
        visual.update(|window, cx| {
            for key in ["down", "down", "tab", "tab", "tab", "enter", "shift-tab"] {
                window.press(key, cx);
            }
            assert_eq!(window.find("release-reset").focused(), Some(true));
            if !on_reset {
                window.press("shift-tab", cx);
                assert_eq!(window.find("review-summary").focused(), Some(true));
            }
        });
        refresh(&app, release_review(), visual);
        visual.update(|window, cx| {
            assert!(window.try_find("release-reset").is_none());
            if on_reset {
                assert!(app.read(cx).context_selector.is_focused(window));
                window.press("right", cx);
                assert_eq!(app.read(cx).shown_kind(), ContextKind::Comments);
            } else {
                assert_eq!(window.find("review-summary").focused(), Some(true));
            }
        });
    }
}

#[gpui_kit::test]
fn description_reveals_release_actions_and_notes(cx: &mut TestAppContext) {
    let (app, visual) = description(release_review(), cx);
    visual.update(|window, cx| {
        for key in ["down", "down", "tab", "tab"] {
            window.press(key, cx);
        }
        for (id, protected) in [
            ("release-actions", false),
            ("release-actions", true),
            ("release-actions", true),
            ("release-disclosure", false),
        ] {
            window.press("end", cx);
            let item = (id, 0usize);
            assert!(!window.find(item).visible());
            window.press("tab", cx);
            assert_eq!(window.find(item).focused(), Some(true));
            assert_description_ring(window, item);
            if protected {
                activation::hide_and_reveal(window, cx, "description", item, "end");
            } else {
                window.press("end", cx);
                window.press("space", cx);
                settle(window, cx);
                assert_description_ring(window, item);
                assert!(
                    app.read(cx).release_filter.is_some() || !app.read(cx).release_notes.is_empty()
                );
                window.press("enter", cx);
            }
            assert!(app.read(cx).release_notes.is_empty());
            assert_eq!(app.read(cx).release_filter, None);
        }
        window.press("enter", cx);
        assert!(app.read(cx).release_notes.contains(&0));
        assert_description_ring(window, ("release-disclosure", 0usize));
        for _ in 0..3 {
            window.press("shift-tab", cx);
        }
        window.press("enter", cx);
        assert_eq!(app.read(cx).release_filter, Some(0));
        window.press("shift-tab", cx);
        assert_eq!(window.find("release-reset").focused(), Some(true));
        window.press("end", cx);
        assert!(!window.find("release-reset").visible());
        assert_eq!(app.read(cx).release_filter, Some(0));
        window.press("enter", cx);
        settle(window, cx);
        assert_eq!(app.read(cx).release_filter, None);
        assert!(window.try_find("release-reset").is_none());
        assert!(app.read(cx).context_selector.is_focused(window));
        window.press("right", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Comments);
        assert!(app.read(cx).context_selector.is_focused(window));
    });
}

#[gpui_kit::test]
fn a_saved_reviewer_vote_is_not_a_provider_verdict(cx: &mut TestAppContext) {
    for provider in [
        diffz_core::domain::ProviderId::GITHUB,
        diffz_core::domain::ProviderId::GITLAB,
    ] {
        let mut review = entire_review();
        review.snapshot.remote.as_mut().unwrap().provider = provider;
        review.snapshot.overview.decision =
            Some(diffz_core::review_details::ReviewDecision::Approved);
        let (_, visual) = description(review, cx);
        visual.update(|window, _| {
            assert_eq!(
                window.find("summary-status").label(),
                Some("Approval recorded")
            );
        });
    }
}

#[gpui_kit::test]
fn lifecycle_takes_precedence_over_an_earlier_approval(cx: &mut TestAppContext) {
    let mut review = entire_review();
    review.snapshot.overview.decision = Some(diffz_core::review_details::ReviewDecision::Approved);
    let (app, visual) = description(review, cx);
    visual.update(|window, cx| {
        for (open, merged, compare, status) in [
            (true, false, false, "Draft review"),
            (false, false, false, "Closed review"),
            (false, true, false, "Merged review"),
            (false, true, true, "Read-only compare"),
        ] {
            app.update(cx, |app, cx| {
                let snapshot = std::sync::Arc::make_mut(&mut app.active.as_mut().unwrap().snapshot);
                let remote = snapshot.remote.as_mut().unwrap();
                remote.draft = true;
                remote.open = open;
                remote.merged = merged;
                remote.compare = compare.then(|| diffz_core::domain::CompareRefs {
                    base: "v1".into(),
                    head: "v2".into(),
                    direct: false,
                });
                cx.notify();
            });
            settle(window, cx);
            assert_eq!(window.find("summary-status").label(), Some(status));
        }
    });
}

#[gpui_kit::test]
fn changing_context_from_close_keeps_close_focused(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(linked_checks("a.rs", &["success"]), vec![], cx);
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Checks, window, cx);
        });
        settle(window, cx);
        window.press("down", cx);
        let close = window.focused(cx).unwrap();
        window.press("right", cx);
        assert_eq!(workbench.read(cx).shown_kind(), ContextKind::Annotations);
        assert!(close.is_focused(window));
        window.press("enter", cx);
        assert!(!workbench.read(cx).inspector_visible);
    })
    .unwrap();
}

fn assert_revealed(window: &Window, id: impl Into<ElementId>) {
    assert_visible_focus(window, "overview-scroll-checks", id);
}

pub(super) fn assert_visible_focus(window: &Window, list: &'static str, id: impl Into<ElementId>) {
    let viewport = window.find(list).bounds();
    let control = window.find(id);
    assert_eq!(control.focused(), Some(true), "{:?}", control.path());
    let ring = control.bounds().dilate(px(3.));
    assert!(
        control.visible() && viewport.intersect(&ring) == ring,
        "{ring:?} outside {viewport:?}"
    );
}

fn threaded_review() -> Opened {
    use diffz_core::domain::{Side, ThreadComment};
    let mut review = opened("a.rs", &"long_name".repeat(150));
    review.snapshot.comments = (1..=12)
        .map(|id| ThreadComment {
            id,
            root_id: id,
            path: "a.rs".into(),
            side: Some(Side::Right),
            line: Some(1),
            start_line: None,
            start_side: None,
            gitlab_refs: None,
            file_level: None,
            body: "Resolved.".into(),
            author: "Bo".into(),
            commit_id: String::new(),
            created_at: None,
        })
        .collect();
    review
}

#[gpui_kit::test]
fn comments_name_the_source_side_without_a_placeholder_capture_time(cx: &mut TestAppContext) {
    let mut review = threaded_review();
    review.snapshot.overview.captured_at = Some(0);
    let (app, visual) = narrow_checks(review, cx);
    visual.update(|w, c| {
        app.update(c, |a, c| a.choose_kind(ContextKind::Comments, w, c));
        settle(w, c);
        assert!(
            !w.find("comments-summary")
                .label()
                .unwrap()
                .contains("captured")
        );
        let content = ElementId::NamedChild(
            std::sync::Arc::new(("overview-thread", 0usize).into()),
            "content".into(),
        );
        assert!(w.find(content).label().unwrap().contains("Right · line 1"));
        assert_eq!(
            w.find(("overview-open", 0usize)).label(),
            Some("Open Thread")
        );
    });
}

#[gpui_kit::test]
fn jump_then_enter_reads_the_marked_line_and_refresh_removes_stale_markers(
    cx: &mut TestAppContext,
) {
    use diffz_core::domain::Side;
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    let review = || {
        let mut r = threaded_review();
        r.snapshot.comments.truncate(1);
        r.snapshot.comments[0].side = Some(Side::Left);
        r
    };
    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.install(review(), vec![], cx);
            a.jump_to_thread(1, window, cx);
            assert!(
                a.viewport
                    .as_ref()
                    .unwrap()
                    .borrow()
                    .markers
                    .thread_lines()
                    .contains(&(Side::Left, 1))
            );
        });
        settle(window, cx);
        window.press("enter", cx);
        settle(window, cx);
        assert!(window.find("thread-code-1").visible());
        assert_eq!(app.read(cx).composer.reading_threads, [1]);
        assert!(window.try_find("comment-draft").is_none());
        assert!(app.read(cx).panel_focus.contains_focused(window, cx));
        window.press("escape", cx);
        assert!(app.read(cx).diff_focus.is_focused(window));
    });
    // A jump schedules a view save. Refresh waits for it to finish.
    visual
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    visual.run_until_parked();
    let mut stale = review();
    stale.snapshot.comments[0].commit_id = "unknown".into();
    refresh(&app, stale, visual);
    visual.update(|window, cx| {
        assert!(
            app.read(cx)
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .markers
                .thread_lines()
                .is_empty()
        );
        app.update(cx, |a, cx| a.show_thread(1, window, cx));
        settle(window, cx);
        assert!(window.find("thread-code-1").visible());
        assert!(app.read(cx).line_context.is_none());
    });
}

#[gpui_kit::test]
fn files_and_comments_navigate_the_same_index_until_source_replacement(cx: &mut TestAppContext) {
    use diffz_adapters::fixtures;
    use diffz_core::{
        domain::{Side, Snapshot},
        patch::parse_patch,
    };

    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.update(|window, cx| {
        let mut review = opened("src/review.rs", "new");
        let patch = parse_patch(fixtures::patch("F18").unwrap(), Default::default()).unwrap();
        review.snapshot = Snapshot::new("Review".into(), patch, None, vec![]);
        fixtures::decorate(&mut review.snapshot, "F18");
        let source = review.snapshot.patch.files[0].id.clone();
        let other = review.snapshot.patch.files[1].id.clone();
        app.update(cx, |a, cx| {
            a.install(review, vec![], cx);
            a.files_visible = true;
            a.inspector_visible = true;
            a.browser.cursor = a
                .browser
                .rows
                .iter()
                .position(|r| r.file.as_ref() == Some(&other))
                .unwrap();
            a.browser.focus.focus(window, cx);
        });
        settle(window, cx);
        window.press("enter", cx);
        settle(window, cx);
        let check = |a: &Workbench, marked: bool| {
            let active = a.active.as_ref().unwrap();
            let view = a.viewport.as_ref().unwrap().borrow();
            assert!(std::sync::Arc::ptr_eq(&active.snapshot, &view.snapshot));
            let threads = view.markers.thread_lines();
            assert_eq!(threads.contains(&(Side::Right, 12)), marked);
            assert_eq!(threads.len(), usize::from(marked));
        };
        check(app.read(cx), false);
        assert_eq!(app.read(cx).viewport.as_ref().unwrap().borrow().file, other);
        app.update(cx, |a, cx| a.choose_kind(ContextKind::Comments, window, cx));
        settle(window, cx);
        assert_eq!(app.read(cx).kind_count(ContextKind::Comments), Some(2));
        assert_eq!(
            app.read(cx).active.as_ref().unwrap().threads.counts()["src/review.rs"],
            1
        );
        for key in ["down", "down", "tab", "enter"] {
            window.press(key, cx);
        }
        settle(window, cx);
        check(app.read(cx), true);
        assert_eq!(
            app.read(cx).viewport.as_ref().unwrap().borrow().file,
            source
        );
        assert!(app.read(cx).diff_focus.is_focused(window));
        window.press("enter", cx);
        settle(window, cx);
        assert!(
            window
                .within("line-comment")
                .find("thread-code-6001")
                .visible()
        );
        assert!(window.find(("line-thread-comment", 6002usize)).visible());
        window.press("escape", cx);
        app.update(cx, |a, cx| a.install(opened("other.rs", "new"), vec![], cx));
        settle(window, cx);
        check(app.read(cx), false);
        assert_eq!(app.read(cx).kind_count(ContextKind::Comments), Some(0));
        assert!(
            app.read(cx)
                .active
                .as_ref()
                .unwrap()
                .threads
                .counts()
                .is_empty()
        );
    });
}

#[gpui_kit::test]
fn gutter_reader_keeps_interleaved_replies_under_their_own_excerpt(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.update(|window, cx| {
        let mut review = threaded_review();
        let comments = &mut review.snapshot.comments;
        comments.truncate(4);
        // A reply arrives before its root. Preserve that order and the first
        // appearance of each thread rather than sorting by provider ID.
        comments[0].root_id = 3;
        comments[3].root_id = 3;
        app.update(cx, |a, cx| {
            a.install(review, vec![], cx);
            a.jump_to_thread(3, window, cx);
        });
        settle(window, cx);
        window.press("enter", cx);
        settle(window, cx);
        assert!(window.find(("marker-choice", 2usize)).visible());
        window.press("end", cx);
        settle(window, cx);
        window.press("enter", cx);
        settle(window, cx);
        let message = |id: usize| window.find(("line-thread-comment", id)).bounds().top();
        let tops = [
            window.find("thread-code-3").bounds().top(),
            message(1),
            message(3),
            message(4),
            window.find("thread-code-2").bounds().top(),
            message(2),
        ];
        assert!(tops.windows(2).all(|p| p[0] < p[1]), "{tops:?}");
    });
}

#[gpui_kit::test]
fn suggested_code_is_selectable_inside_the_thread_modal(cx: &mut TestAppContext) {
    use gpui_kit::base::TextSelection;
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.update(|window, cx| {
        let mut review = threaded_review();
        review.snapshot.comments.truncate(1);
        review.snapshot.comments[0].body = "```suggestion\nlet limit = 32;\n```".into();
        app.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.show_thread(1, window, cx);
        });
        settle(window, cx);
        let row = window.within("thread-change-0-0").find("added").bounds();
        window.drag(
            point(row.left() + px(22.), row.center().y),
            row.center(),
            cx,
        );
        settle(window, cx);
        assert!(TextSelection::selected_text(window, cx).contains("limit = 32;"));
        assert_eq!(app.read(cx).thread_root, Some(1));
        window.press("escape", cx);
        settle(window, cx);
        assert!(app.read(cx).thread_root.is_none());
    });
}

#[gpui_kit::test]
fn suggested_code_copies_the_source_in_both_directions(cx: &mut TestAppContext) {
    use gpui_kit::base::TextSelection;
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        let mut review = threaded_review();
        review.snapshot.patch = diffz_core::patch::parse_patch(
            b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n \told\r\n \n   end \n",
            Default::default(),
        ).unwrap();
        let added = format!("\tone  \r\n\r\n  three\r\n\t{}\r\n five ", "π".repeat(100));
        review.snapshot.comments.truncate(1);
        let root = &mut review.snapshot.comments[0];
        root.start_line = Some(1);
        root.start_side = root.side;
        root.line = Some(3);
        root.body = format!("```suggestion\r\n{added}\r\n```");
        app.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.show_thread(1, window, cx);
        });
        settle(window, cx);
        let change = window.within("thread-change-0-0");
        let old = change.find("removed").bounds();
        let new = change.find("added").bounds();
        // Three single-line Caption rows including the same insets as the excerpt.
        assert_eq!(old.size.height, window.find("thread-code-1").bounds().size.height);
        let removed = "\told\r\n\n  end ";
        for (first, last, expected) in [
            (new, new, added.clone()),
            (old, old, removed.to_string()),
            (old, new, format!("{removed}\n{added}")),
        ] {
            let a = point(first.left() + px(20.), first.top() + px(12.));
            let b = point(last.right() - px(12.), last.bottom() - px(12.));
            for (from, to) in [(a, b), (b, a)] {
                window.drag(from, to, cx);
                settle(window, cx);
                assert_eq!(TextSelection::selected_text(window, cx), expected);
                window.press(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }, cx);
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected);
            }
        }
        // The line break is selectable even when no non-space glyph is in it.
        window.drag(point(old.center().x, old.top() + px(12.)), old.center(), cx);
        settle(window, cx);
        window.press(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }, cx);
        assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), "\r\n");
        window.press("escape", cx);
        settle(window, cx);
        assert!(app.read(cx).thread_root.is_none());
    });
}

fn suggestion_review(side: diffz_core::domain::Side, gitlab: bool) -> Opened {
    use diffz_core::domain::{GitlabRefs, ProviderId};
    let mut review = threaded_review();
    review.snapshot.patch = diffz_core::patch::parse_patch(
        b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n first\n-old\n+new\n last\n",
        Default::default(),
    ).unwrap();
    let mut remote = entire_review().snapshot.remote.unwrap();
    remote.provider = if gitlab {
        ProviderId::GITLAB
    } else {
        ProviderId::GITHUB
    };
    let root = &mut review.snapshot.comments[0];
    root.commit_id = remote.head.clone();
    root.side = Some(side);
    root.line = Some(2);
    root.start_line = Some(1);
    root.start_side = Some(side);
    root.gitlab_refs = gitlab.then(|| GitlabRefs {
        base_sha: remote.comparison_base.clone(),
        start_sha: remote.target_tip.clone(),
        ..Default::default()
    });
    review.snapshot.remote = Some(remote);
    review
}

#[gpui_kit::test]
fn nested_suggestion_with_a_dangling_fence_has_no_removals(cx: &mut TestAppContext) {
    check_suggestion_neighbor(cx, "```rust", "```", false);
}

#[gpui_kit::test]
fn suggestion_before_a_complete_bare_block_copies_only_its_own_lines(cx: &mut TestAppContext) {
    check_suggestion_neighbor(cx, "   ```sh", "```\nother code\n```", true);
}

fn check_suggestion_neighbor(cx: &mut TestAppContext, inner: &str, next: &str, valid: bool) {
    use diffz_core::{domain::Side, review_details::ThreadPart};
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    for gitlab in [false, true] {
        for eol in ["\n", "\r\n"] {
            for gap in ["", "\n", " \t\n\n"] {
                let body =
                    format!("```suggestion\n{inner}\nfoo\n```\n{gap}{next}").replace('\n', eol);
                visual.update(|window, cx| {
                    let mut review = suggestion_review(Side::Right, gitlab);
                    review.snapshot.comments.truncate(1);
                    review.snapshot.comments[0].body = body.clone();
                    app.update(cx, |a, cx| {
                        a.install(review, vec![], cx);
                        a.show_thread(1, window, cx);
                    });
                    settle(window, cx);
                    let active = app.read(cx).active.as_ref().unwrap();
                    let index = &active.threads;
                    let count = index.suggestion_count(&active.snapshot, index.group(1).unwrap());
                    assert_eq!(count, usize::from(valid), "gitlab={gitlab} {body:?}");
                    let parts = index.message(&active.snapshot, 0);
                    if valid {
                        let [ThreadPart::Suggestion(change), ThreadPart::Markdown(other)] = parts
                        else {
                            panic!("{parts:?}");
                        };
                        assert_eq!(&*change.text, format!("{inner}{eol}foo{eol}"));
                        assert_eq!(other.source, format!("\n{gap}{next}").replace('\n', eol));
                        let block = window.within("thread-change-0-0");
                        let start = block.find("removed").bounds();
                        let end = block.find("added").bounds();
                        window.drag(
                            point(start.left() + px(10.), start.top() + px(10.)),
                            point(end.right() - px(10.), end.bottom() - px(10.)),
                            cx,
                        );
                        settle(window, cx);
                        window.press(
                            if cfg!(target_os = "macos") {
                                "cmd-c"
                            } else {
                                "ctrl-c"
                            },
                            cx,
                        );
                        let removed = if gitlab { "new" } else { "first\nnew" };
                        assert_eq!(
                            cx.read_from_clipboard().unwrap().text().unwrap(),
                            format!("{removed}\n{inner}{eol}foo")
                        );
                    } else {
                        assert!(
                            matches!(parts, [ThreadPart::Markdown(prose)] if prose.source == body)
                        );
                        assert!(window.try_find("thread-change-0-0").is_none());
                    }
                    window.press("escape", cx);
                });
            }
        }
    }
}

#[gpui_kit::test]
fn suggestion_ranges_use_the_verified_side_and_not_the_reply(cx: &mut TestAppContext) {
    use diffz_core::domain::Side;
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(1360.), px(900.)));
    for (side, middle) in [(Side::Left, "old"), (Side::Right, "new")] {
        for gitlab in [true, false] {
            visual.update(|window, cx| {
                let mut review = suggestion_review(side, gitlab);
                let comments = &mut review.snapshot.comments;
                comments.truncate(2);
                comments[0].body = if gitlab {
                    "```suggestion:-1+1\n```\n```suggestion:-0+0\nx\n```\n```suggestion:-0+2\ny\n```"
                } else {
                    "````suggestion\n````"
                }.into();
                comments[1].root_id = 1;
                comments[1].line = Some(3);
                comments[1].body = "```suggestion\nz\n```".into();
                app.update(cx, |a, cx| {
                    a.install(review, vec![], cx);
                    a.show_thread(1, window, cx);
                });
                settle(window, cx);
                if gitlab && side == Side::Left {
                    let active = app.read(cx).active.as_ref().unwrap();
                    let index = &active.threads;
                    assert_eq!(index.suggestion_count(&active.snapshot, index.group(1).unwrap()), 0);
                    assert!(window.try_find("thread-change-0-0").is_none());
                    assert!(window.try_find("thread-change-1-0").is_none());
                    window.press("escape", cx);
                    return;
                }
                let first = window.within("thread-change-0-0");
                assert!(first.try_find("added").is_none());
                let start = first.find("removed").bounds();
                if gitlab {
                    let missing = window.within("thread-change-0-4");
                    assert!(missing.try_find("removed").is_none());
                    assert!(missing.try_find("added").is_some());
                }
                let end = window.within("thread-change-1-0").find("added").bounds();
                window.drag(point(start.left()+px(10.),start.top()+px(10.)), end.center(),cx);
                settle(window, cx);
                window.press(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }, cx);
                let expected = if gitlab {
                    format!("first\n{middle}\nlast\n{middle}\nx\ny\n{middle}\nz")
                } else {
                    format!("first\n{middle}\nfirst\n{middle}\nz")
                };
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected);
                window.press("escape", cx);
            });
        }
    }
}

#[gpui_kit::test]
fn indented_suggestion_copies_fences_as_source_across_a_reply(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    let code = format!("  ```sh\r\n\t{}  \r\n\r\n   ```\r\n", "echo x; ".repeat(22));
    visual.update(|window, cx| {
        let mut review = threaded_review();
        review.snapshot.comments.truncate(2);
        review.snapshot.comments[0].commit_id = "stale".into();
        review.snapshot.comments[0].body =
            format!("Try **this**.\n  ````suggestion\r\n{code}   `````");
        review.snapshot.comments[1].root_id = 1;
        review.snapshot.comments[1].body = "Or this.\n```suggestion\n    ```\n```\nDone.".into();
        app.update(cx, |a, cx| {
            a.install(review, vec![], cx);
            a.show_thread(1, window, cx);
        });
        settle(window, cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        let a = window.find("thread-change-0-1").bounds();
        let b = window.find("thread-change-1-1").bounds();
        window.drag(
            point(a.left(), a.top() - px(14.)),
            point(b.center().x, b.bottom() + px(14.)),
            cx,
        );
        settle(window, cx);
        window.press(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            cx,
        );
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            format!("Try this.\n{code}Or this.\n    ```\nDone.")
        );
    });
}

#[gpui_kit::test]
fn mixed_suggestions_copy_in_reading_order_through_a_reply(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, ClipboardItem, Pixels};
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(1360.), px(900.)));
    visual.update(|window, cx| {
        let mut review = threads_then_conversation(2, 3);
        review.snapshot.patch = diffz_core::patch::parse_patch(
            b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n     old\n",
            Default::default(),
        )
        .unwrap();
        let comments = &mut review.snapshot.comments;
        comments[0].body = concat!(
            "Use **this**.\n```suggestion\r\n\tone  \r\n\r\n  two \r\n```\n",
            "Or [this][ref].\n```suggestion\n\tthree\n```\nDone.\n\n[ref]: #line",
        )
        .into();
        comments[1].root_id = 1;
        comments[1].body = concat!(
            "Reply.\n```suggestion\n\tfour\n```\n",
            "```suggestion\n\n```\nAfter.",
        )
        .into();
        app.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Comments, window, cx);
            app.show_thread(1, window, cx);
        });
        settle(window, cx);
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        let first = window.find("thread-change-0-1").bounds();
        let second = window.find("thread-change-0-3").bounds();
        let reply = window.find("thread-change-1-3").bounds();
        let start = point(first.left(), first.top() - px(14.));
        let end = |block: Bounds<Pixels>| point(block.center().x, block.bottom() - px(12.));
        let after = |block: Bounds<Pixels>| point(block.center().x, block.bottom() + px(14.));
        let added = window.within("thread-change-0-1").find("added").bounds();
        let code = point(added.left() + px(20.), added.top() + px(12.));
        let one = "\tone  \r\n\r\n  two ";
        let two = "Or this.\n    old\n\tthree";
        let three = "Done.\nReply.\n    old\n\tfour\n    old\n";
        for (a, b, expected) in [
            (start, end(first), format!("Use this.\n    old\n{one}")),
            (
                start,
                after(first),
                format!("Use this.\n    old\n{one}\r\nOr this."),
            ),
            (code, end(second), format!("{one}\r\n{two}")),
            (
                code,
                after(reply),
                format!("{one}\r\n{two}\n{three}\nAfter."),
            ),
            (
                start,
                after(reply),
                format!("Use this.\n    old\n{one}\r\n{two}\n{three}\nAfter."),
            ),
        ] {
            for (from, to) in [(a, b), (b, a)] {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                window.drag(from, to, cx);
                settle(window, cx);
                window.press(
                    if cfg!(target_os = "macos") {
                        "cmd-c"
                    } else {
                        "ctrl-c"
                    },
                    cx,
                );
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected);
            }
        }
    });
}

#[gpui_kit::test]
fn suggestions_keep_rendered_reference_labels_across_changes(cx: &mut TestAppContext) {
    use diffz_core::review_details::{ThreadIndex, ThreadPart};
    use gpui_kit::base::text::TextViewState;
    cx.update(gpui_kit::init);
    let mut review = threaded_review();
    let change = "\n\n```suggestion\nx\n```\n\n";
    review.snapshot.comments[0].body =
        format!("[First][ref].{change}[REF]: #limit\n\n[Second][ref].{change}[Third][ref].");
    let index = ThreadIndex::new(&review.snapshot);
    let mut rendered = Vec::new();
    for part in index.message(&review.snapshot, 0) {
        if let ThreadPart::Markdown(text) = part {
            let view = cx.update(|cx| cx.new(|cx| TextViewState::markdown(&text.source, cx)));
            cx.run_until_parked();
            rendered.push(view.read_with(cx, |v, _| v.rendered_text().as_str().trim().to_owned()));
        }
    }
    assert_eq!(rendered, ["First.", "Second.", "Third."]);
}

#[gpui_kit::test]
fn suggestions_follow_the_root_through_replies_and_return_to_comments(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    for stale in [false, true] {
        visual.update(|window, cx| {
            let mut review = threaded_review();
            let comments = &mut review.snapshot.comments;
            comments.truncate(2);
            comments[0].body = format!("{}\n```suggestion\n```", "Why? ".repeat(40));
            if stale {
                comments[0].commit_id = "old".into();
            }
            comments[1].root_id = 1;
            comments[1].body = "```suggestion\n\n```".into();
            if !stale {
                comments[1].line = Some(99);
            }
            app.update(cx, |a, cx| {
                a.install(review, vec![], cx);
                a.inspector_visible = true;
                a.overview_width = 280.;
                a.choose_kind(ContextKind::Comments, window, cx);
            });
            settle(window, cx);
            window.press("down", cx);
            window.press("down", cx);
            let opener = window.focused(cx).unwrap();
            window.press("enter", cx);
            settle(window, cx);
            assert_eq!(app.read(cx).thread_root, Some(1));
            for (id, added) in [("thread-change-0-1", false), ("thread-change-1-0", true)] {
                let change = window.within(id);
                assert_eq!(change.try_find("removed").is_some(), !stale);
                assert_eq!(change.try_find("added").is_some(), added);
            }
            window.press("end", cx);
            settle(window, cx);
            assert!(window.find("thread-change-1-0").visible());
            window.press("escape", cx);
            settle(window, cx);
            assert!(opener.is_focused(window));
            assert_visible_focus(
                window,
                "overview-scroll-comments",
                ("overview-thread", 0usize),
            );
        });
    }
}

#[gpui_kit::test]
fn scrolled_threads_open_by_keyboard_and_return_to_the_visible_opener(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (workbench, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(threaded_review(), vec![], cx);
            app.inspector_visible = true;
            app.preferred_widths.overview = 280.;
            app.choose_kind(ContextKind::Comments, window, cx);
        });
        settle(window, cx);
        let list = "overview-scroll-comments";
        let first = ("overview-thread", 0usize);
        window.press("down", cx);
        window.press("down", cx);
        assert_visible_focus(window, list, first);
        window.scroll(list, ScrollDelta::Pixels(point(px(0.), px(-650.))), cx);
        assert!(!window.find(first).visible());
        for index in 1..=6usize {
            // Go to line and Open thread are siblings of the preview.
            window.press("tab", cx);
            window.press("tab", cx);
            window.press("tab", cx);
            assert_visible_focus(window, list, ("overview-thread", index));
        }
        let opener = window.focused(cx).unwrap();
        window.press("enter", cx);
        settle(window, cx);
        assert!(workbench.read(cx).panel_focus.contains_focused(window, cx));
        assert_eq!(workbench.read(cx).thread_root, Some(7));
        window.press("escape", cx);
        settle(window, cx);
        assert!(opener.is_focused(window));
        assert_visible_focus(window, list, ("overview-thread", 6usize));
        for index in (0..6usize).rev() {
            for _ in 0..3 {
                window.press("shift-tab", cx);
            }
            assert_visible_focus(window, list, ("overview-thread", index));
        }
        window.press("right", cx);
        assert!(workbench.read(cx).context_selector.is_focused(window));
        assert_eq!(workbench.read(cx).shown_kind(), ContextKind::Checks);
    });
}

#[gpui_kit::test]
fn a_wheel_hidden_thread_stays_put_until_enter_after_resize(cx: &mut TestAppContext) {
    let (app, visual) = narrow_comments(threaded_review(), cx);
    let list = "overview-scroll-comments";
    let first = ("overview-thread", 0usize);
    let offset = |w: &Window| w.find(first).bounds().top() - w.find(list).bounds().top();
    visual.simulate_resize(size(px(900.), px(900.)));
    let away = visual.update(|w, cx| {
        settle(w, cx);
        assert_visible_focus(w, list, first);
        w.scroll(list, ScrollDelta::Pixels(point(px(0.), px(-720.))), cx);
        settle(w, cx);
        assert!(!w.find(first).visible());
        offset(w)
    });
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|w, cx| {
        settle(w, cx);
        assert_eq!(offset(w), away);
        assert!(!w.find(first).visible());
        w.press("enter", cx);
        settle(w, cx);
        assert_eq!(app.read(cx).thread_root, Some(1));
        w.press("escape", cx);
        settle(w, cx);
        assert_visible_focus(w, list, first);
    });
}

#[gpui_kit::test]
fn growing_comments_do_not_pull_a_wheel_hidden_opener_back_into_view(cx: &mut TestAppContext) {
    let (app, visual) = narrow_comments(threaded_review(), cx);
    let list = "overview-scroll-comments";
    let opener = ("overview-thread", 6usize);
    visual.update(|w, cx| {
        for _ in 0..18 {
            w.press("tab", cx);
        }
        assert_visible_focus(w, list, opener);
        w.scroll(list, ScrollDelta::Pixels(point(px(0.), px(4000.))), cx);
        settle(w, cx);
        let before = w.find(opener).bounds().top();
        assert!(before > w.find(list).bounds().bottom());
        app.update(cx, |a, cx| {
            let active = a.active.as_mut().unwrap();
            let snapshot = std::sync::Arc::make_mut(&mut active.snapshot);
            snapshot.comments[0].body = "A longer comment. ".repeat(60);
            active.threads = diffz_core::review_details::ThreadIndex::new(snapshot);
            cx.notify();
        });
        settle(w, cx);
        assert!(w.find(opener).bounds().top() > before);
        assert_eq!(w.find(opener).focused(), Some(true));
        w.press("enter", cx);
        assert_eq!(app.read(cx).thread_root, Some(7));
        w.press("escape", cx);
        settle(w, cx);
        assert_visible_focus(w, list, opener);
    });
}

#[gpui_kit::test]
fn thread_focus_survives_resize_reflow_and_keyboard_paging(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    let list = "overview-scroll-comments";
    let card = |i: usize| ("overview-thread", i);
    visual.simulate_resize(size(px(900.), px(900.)));
    visual.update(|window, cx| {
        app.update(cx, |a, cx| {
            a.install(threaded_review(), vec![], cx);
            a.preferred_widths.overview = 280.;
            a.inspector_visible = true;
            a.choose_kind(ContextKind::Comments, window, cx);
        });
        settle(window, cx);
        window.press("down", cx);
        window.press("down", cx);
        for _ in 0..18 {
            window.press("tab", cx);
        }
        assert_visible_focus(window, list, card(6));
        window.simulate_mouse_move(point(px(450.), px(300.)), cx);
    });
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        settle(window, cx);
        assert_visible_focus(window, list, card(6));
        // Content above the opener can grow without resizing the viewport.
        app.update(cx, |a, cx| {
            let active = a.active.as_mut().unwrap();
            let snapshot = std::sync::Arc::make_mut(&mut active.snapshot);
            for c in &mut snapshot.comments[..6] {
                c.body = "a longer message that wraps ".repeat(6);
            }
            active.threads = diffz_core::review_details::ThreadIndex::new(snapshot);
            cx.notify();
        });
        settle(window, cx);
        assert_visible_focus(window, list, card(6));
        for width in [400., 280.] {
            app.update(cx, |a, cx| {
                a.preferred_widths.overview = width;
                cx.notify();
            });
            settle(window, cx);
            assert_visible_focus(window, list, card(6));
        }
        for (key, expected) in [
            ("home", Some(0)),
            ("pagedown", None),
            ("end", Some(11)),
            ("pageup", None),
        ] {
            window.press(key, cx);
            settle(window, cx);
            let i = (0..12)
                .find(|&i| window.find(card(i)).focused() == Some(true))
                .expect("focused card");
            if let Some(index) = expected {
                assert_eq!(i, index);
            } else {
                assert!((1..11).contains(&i));
            }
            assert_visible_focus(window, list, card(i));
            window.press("enter", cx);
            settle(window, cx);
            assert_eq!(app.read(cx).thread_root, Some(i as u64 + 1));
            assert!(app.read(cx).panel_focus.contains_focused(window, cx));
            window.press("escape", cx);
            settle(window, cx);
            assert_visible_focus(window, list, card(i));
        }
    });
}

fn narrow_comments(
    review: Opened,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(crate::commands::bind);
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.install(review, vec![], cx);
            a.preferred_widths.overview = 280.;
            a.inspector_visible = true;
            a.choose_kind(ContextKind::Comments, w, cx);
        });
        settle(w, cx);
        w.press("down", cx);
        w.press("down", cx);
        assert_visible_focus(w, "overview-scroll-comments", ("overview-thread", 0usize));
    });
    (app, visual)
}

fn threads_then_conversation(threads: usize, comments: u64) -> Opened {
    let mut review = threaded_review();
    review.snapshot.comments.truncate(threads);
    review.snapshot.overview.conversation = (1..=comments)
        .map(|id| diffz_core::review_details::ConversationComment {
            id,
            author: "Reader".into(),
            body: format!("General question {id}."),
            created_at: None,
        })
        .collect();
    review
}

#[gpui_kit::test]
fn paging_from_the_last_thread_into_conversation_keeps_focus_usable(cx: &mut TestAppContext) {
    let (app, visual) = narrow_comments(threads_then_conversation(3, 10), cx);
    visual.update(|w, cx| {
        let list = "overview-scroll-comments";
        let third = ("overview-thread", 2usize);
        for _ in 0..6 {
            w.press("tab", cx);
        }
        assert_visible_focus(w, list, third);
        w.press("pagedown", cx);
        settle(w, cx);
        let clipped = w.find(third).bounds();
        let viewport = w.find(list).bounds();
        assert!(clipped.top() < viewport.top() && clipped.center().y >= viewport.top());
        assert_eq!(
            w.find(third).focused(),
            Some(false),
            "{clipped:?} in {viewport:?}"
        );
        assert_eq!(w.find(list).focused(), Some(true));
        w.press("enter", cx);
        assert!(app.read(cx).thread_root.is_none());
        w.press("pagedown", cx);
        settle(w, cx);
        let end = w.find(third).bounds();
        assert!(end.bottom() < viewport.top());
        assert_eq!(w.find(list).focused(), Some(true));
        w.press("end", cx);
        settle(w, cx);
        assert_eq!(w.find(third).bounds(), end);
        assert_eq!(w.find(list).focused(), Some(true));
        w.press("pageup", cx);
        settle(w, cx);
        assert_visible_focus(w, list, third);
        w.press("enter", cx);
        assert_eq!(app.read(cx).thread_root, Some(3));
        w.press("escape", cx);
        settle(w, cx);
        assert_visible_focus(w, list, third);
        let returned = w.find(third).bounds();
        w.press("pageup", cx);
        settle(w, cx);
        assert!(w.find(third).bounds().top() > returned.top());
        assert_visible_focus(w, list, ("overview-thread", 1usize));
        w.press("home", cx);
        settle(w, cx);
        assert_visible_focus(w, list, ("overview-thread", 0usize));
    });
}

#[gpui_kit::test]
fn passive_pages_move_focus_but_wheel_reading_keeps_the_thread_opener(cx: &mut TestAppContext) {
    for key in ["end", "wheel"] {
        let (app, visual) = narrow_comments(threads_then_conversation(1, 16), cx);
        visual.update(|w, cx| {
            let list = "overview-scroll-comments";
            let first = ("overview-thread", 0usize);
            if key == "end" {
                w.press(key, cx);
            } else {
                w.scroll(list, ScrollDelta::Pixels(point(px(0.), px(-650.))), cx);
            }
            settle(w, cx);
            let away = w.find(first).bounds();
            assert!(!w.find(first).visible());
            if key == "wheel" {
                w.press("space", cx);
                assert_eq!(app.read(cx).thread_root, Some(1));
                w.press("escape", cx);
                settle(w, cx);
                assert_visible_focus(w, list, first);
            } else {
                for key in ["enter", "space"] {
                    w.press(key, cx);
                    settle(w, cx);
                    assert!(app.read(cx).thread_root.is_none());
                    assert_eq!(w.find(first).bounds(), away);
                    assert_eq!(w.find(list).focused(), Some(true));
                }
            }
            w.press("home", cx);
            assert_visible_focus(w, list, first);
            w.press("enter", cx);
            assert_eq!(app.read(cx).thread_root, Some(1));
        });
    }
}

#[gpui_kit::test]
fn clicking_a_different_opener_returns_to_that_control(cx: &mut TestAppContext) {
    let mut review = threaded_review();
    review.snapshot.patch.files[0].hunks[0].rows.make_mut()[1].set_text("new".into());
    let (app, visual) = narrow_comments(review, cx);
    visual.update(|w, cx| {
        let second = ("overview-thread", 1usize);
        let list = "overview-scroll-comments";
        for opener in [
            ElementId::from(second),
            ElementId::NamedChild(std::sync::Arc::new(second.into()), "action-1".into()),
        ] {
            w.click(opener.clone(), cx);
            settle(w, cx);
            assert_eq!(app.read(cx).thread_root, Some(2));
            assert!(app.read(cx).panel_focus.contains_focused(w, cx));
            w.press("escape", cx);
            settle(w, cx);
            assert_visible_focus(w, list, opener.clone());
            w.press("enter", cx);
            assert_eq!(app.read(cx).thread_root, Some(2));
            w.press("escape", cx);
            settle(w, cx);
            assert_visible_focus(w, list, opener);
        }
    });
}

fn paged_threads(count: u64) -> Opened {
    let mut review = threaded_review();
    for id in 13..=count {
        let mut c = review.snapshot.comments[0].clone();
        c.id = id;
        c.root_id = id;
        review.snapshot.comments.push(c);
    }
    review
}

#[gpui_kit::test]
fn comments_pager_clicks_and_clipped_space_focus_the_first_thread(cx: &mut TestAppContext) {
    let (app, visual) = narrow_comments(paged_threads(40), cx);
    visual.update(|w, cx| {
        let list = "overview-scroll-comments";
        let top = w.find(("overview-thread", 0usize)).bounds().top();
        for action in ["click", "clipped click", "space"] {
            for (button, first) in [("comments-next", 20usize), ("comments-prev", 0)] {
                w.press("end", cx);
                if action == "space" {
                    for _ in 0..3 {
                        w.press("tab", cx);
                    }
                }
                let viewport = w.find(list).bounds();
                let bounds = w.find(button).bounds();
                assert_eq!(viewport.intersect(&bounds), bounds);
                if action == "click" {
                    w.click(button, cx);
                } else {
                    // Leave just the top four pixels of the button clickable.
                    let delta = viewport.bottom() - bounds.top() - px(4.);
                    w.scroll(list, ScrollDelta::Pixels(point(px(0.), delta)), cx);
                    settle(w, cx);
                    let visible = viewport.intersect(&w.find(button).bounds());
                    assert_eq!(visible.size.height, px(4.));
                    if action == "space" {
                        w.press("space", cx);
                    } else {
                        w.click_at(button, point(bounds.size.width / 2., px(2.)), cx);
                    }
                }
                w.simulate_next_frame(cx);
                settle(w, cx);
                assert_eq!(app.read(cx).comment_page, first / 20);
                let opener = ("overview-thread", first);
                assert_eq!(w.find(opener).bounds().top(), top);
                assert_visible_focus(w, list, opener);
                w.press("enter", cx);
                assert_eq!(app.read(cx).thread_root, Some(first as u64 + 1));
                w.press("escape", cx);
                settle(w, cx);
            }
        }
    });
}

#[gpui_kit::test]
fn replacing_a_comments_page_resets_scroll_and_keyboard_focus(cx: &mut TestAppContext) {
    let (app, visual) = narrow_comments(paged_threads(25), cx);
    visual.update(|w, cx| {
        let list = "overview-scroll-comments";
        for first in [20usize, 0] {
            for key in ["end", "tab", "tab", "tab"] {
                w.press(key, cx);
            }
            // Native callbacks can run before the replacement page is laid
            // out. `press` would force a render immediately after key-up.
            use gpui_kit::{InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};
            let keystroke = Keystroke::parse_with_os("enter", cx.platform_info().os).unwrap();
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
            w.simulate_next_frame(cx);
            settle(w, cx);
            w.simulate_next_frame(cx);
            settle(w, cx);
            assert_visible_focus(w, list, ("overview-thread", first));
            assert!(
                w.find(("overview-thread", first)).bounds().top()
                    < w.find(list).bounds().center().y
            );
            w.press("enter", cx);
            assert_eq!(app.read(cx).thread_root, Some(first as u64 + 1));
            w.press("escape", cx);
            settle(w, cx);
        }
    });
}

fn narrow_checks(
    review: Opened,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (workbench, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.preferred_widths.overview = 280.;
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Checks, window, cx);
        });
        settle(window, cx);
        assert_eq!(window.find("review-overview").bounds().size.width, px(280.));
    });
    (workbench, visual)
}

pub(super) fn refresh(
    workbench: &Entity<Workbench>,
    mut review: Opened,
    visual: &mut VisualTestContext,
) {
    review.snapshot.title = "Refreshed".into();
    visual.update(|_, cx| {
        workbench.update(cx, |app, cx| {
            // The test clock has not reached the debounced view save.
            let active = app.active.as_mut().unwrap();
            active.view_ack = active.view.revision;
            app.open_pending(
                OpenRequest::Fixture("checks".into()),
                true,
                Some((Cancellation::default(), Task::ready(Ok(review)))),
                cx,
            );
            assert!(app.loading, "{}", app.status);
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        settle(window, cx);
        let app = workbench.read(cx);
        assert!(!app.loading && app.offered.is_none());
        assert_eq!(app.active.as_ref().unwrap().snapshot.title, "Refreshed");
    });
}

#[gpui_kit::test]
fn refreshing_the_same_patch_recounts_threads_including_orphan_replies(cx: &mut TestAppContext) {
    let sample = || {
        let mut review = opened("src/review.rs", "new");
        diffz_adapters::fixtures::decorate(&mut review.snapshot, "F18");
        review
    };
    let (app, visual) = description(sample(), cx);
    let mut updated = sample();
    updated.snapshot.comments[1].root_id = 999;
    refresh(&app, updated, visual);
    visual.update(|window, _| {
        assert_eq!(window.find("summary-comments").label(), Some("Comments: 3"));
    });
    refresh(&app, opened("src/review.rs", "new"), visual);
    visual.update(|window, _| {
        assert_eq!(window.find("summary-comments").label(), Some("Comments: 0"));
    });
}

#[gpui_kit::test]
fn refresh_folding_a_running_check_keeps_navigation_in_the_panel(cx: &mut TestAppContext) {
    let (app, visual) = narrow_checks(linked_checks("a.rs", &["running"]), cx);
    visual.update(|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
        assert_revealed(window, ("check-details", 0usize));
    });
    refresh(&app, linked_checks("a.rs", &["success"]), visual);
    visual.update(|window, cx| {
        assert!(window.try_find(("check-details", 0usize)).is_none());
        assert!(app.read(cx).context_selector.is_focused(window));
        window.press("right", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Annotations);
    });
}

#[gpui_kit::test]
fn refresh_resorting_checks_returns_to_the_selector_before_reentry(cx: &mut TestAppContext) {
    let mut results = ["failure"; 16];
    results[0] = "running";
    let (app, visual) = narrow_checks(linked_checks("a.rs", &results), cx);
    visual.update(|window, cx| {
        for _ in 0..=results.len() {
            window.press("down", cx);
        }
        assert_revealed(window, ("check-details", 0usize));
    });
    results[0] = "failure";
    refresh(&app, linked_checks("a.rs", &results), visual);
    visual.update(|window, cx| {
        assert!(app.read(cx).context_selector.is_focused(window));
        window.press("down", cx);
        window.press("down", cx);
        assert_revealed(window, ("check-details", 0usize));
    });
}

#[gpui_kit::test]
fn refresh_keeps_unchanged_details_but_not_a_replacement_at_the_same_index(
    cx: &mut TestAppContext,
) {
    let review = || linked_checks("a.rs", &["failure"; 20]);
    let (app, visual) = narrow_checks(review(), cx);
    let first = ("check-details", 0usize);
    let scrolled = visual.update(|window, cx| {
        window.press("down", cx);
        window.press("down", cx);
        assert_revealed(window, first);
        window.scroll(
            "overview-scroll-checks",
            ScrollDelta::Pixels(point(px(0.), px(-300.))),
            cx,
        );
        assert!(!window.find(first).visible());
        window.find(first).bounds()
    });
    refresh(&app, review(), visual);
    visual.update(|window, _| {
        assert_eq!(window.find(first).focused(), Some(true));
        assert_eq!(window.find(first).bounds(), scrolled);
    });
    let mut replacement = review();
    replacement.snapshot.overview.checks[0].url = Some("https://ci.example/jobs/42".into());
    refresh(&app, replacement, visual);
    visual.update(|window, cx| {
        assert!(app.read(cx).context_selector.is_focused(window));
        assert_eq!(window.find(first).bounds(), scrolled);
    });
}

#[gpui_kit::test]
fn refresh_preserves_close_and_returns_only_list_focus(cx: &mut TestAppContext) {
    let (app, visual) = narrow_checks(linked_checks("a.rs", &["running"]), cx);
    let close = visual.update(|window, cx| {
        window.press("down", cx);
        window.focused(cx).unwrap()
    });
    refresh(&app, linked_checks("a.rs", &["success"]), visual);
    visual.update(|window, cx| {
        assert!(close.is_focused(window));
        window.press("down", cx);
        assert_revealed(window, "check-group-passed");
    });
    refresh(&app, linked_checks("a.rs", &["success", "success"]), visual);
    visual.update(|window, cx| assert!(app.read(cx).context_selector.is_focused(window)));
}

#[gpui_kit::test]
fn checks_page_through_rows_with_or_without_details(cx: &mut TestAppContext) {
    for links in [0, 1, 31] {
        let mut results = ["success"; 32];
        results[31] = "skipped";
        let mut review = linked_checks("a.rs", &results);
        for check in &mut review.snapshot.overview.checks[links..] {
            check.url = None;
        }
        let (_, visual) = narrow_checks(review, cx);
        visual.update(|window, cx| {
            window.press("down", cx);
            window.press("down", cx);
            window.press("enter", cx);
            if links > 0 {
                window.press("tab", cx);
                assert_revealed(window, ("check-details", 0usize));
            } else {
                // Lists without tab stops must also scroll from the selector.
                window.press("up", cx);
                window.press("up", cx);
            }
            let focus = window.focused(cx).unwrap();
            let top = |w: &Window| w.find("check-group-passed").bounds().top();
            let start = top(window);
            window.press("pagedown", cx);
            let page = top(window);
            assert!(page < start);
            window.press("end", cx);
            let end = top(window);
            assert!(end < page && window.find("check-group-skipped").visible());
            window.press("pageup", cx);
            assert!(end < top(window) && top(window) < start);
            window.press("home", cx);
            assert_eq!(top(window), start);
            assert!(focus.is_focused(window));
        });
    }
}

#[gpui_kit::test]
fn narrow_checks_reveal_details_and_disclosures_in_both_directions(cx: &mut TestAppContext) {
    let mut results = ["failure"; 25];
    results[12..24].fill("success");
    results[24] = "skipped";
    let (workbench, visual) = narrow_checks(linked_checks("a.rs", &results), cx);
    visual.update(|window, cx| {
        window.press("down", cx);
        for index in 0..12usize {
            window.press("down", cx);
            assert_revealed(window, ("check-details", index));
        }
        window.press("down", cx);
        assert_revealed(window, "check-group-passed");
        window.press("enter", cx);
        for index in 12..24usize {
            window.press("tab", cx);
            assert_revealed(window, ("check-details", index));
        }
        window.press("tab", cx);
        assert_revealed(window, "check-group-skipped");
        window.press("space", cx);
        // Space toggles on key-up. The next frame paints the new scroll offset.
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert_revealed(window, "check-group-skipped");
        assert!(window.find(("check-details", 24usize)).visible());
        window.press("tab", cx);
        assert_revealed(window, ("check-details", 24usize));
        window.press("shift-tab", cx);
        assert_revealed(window, "check-group-skipped");
        for index in (12..24usize).rev() {
            window.press("shift-tab", cx);
            assert_revealed(window, ("check-details", index));
        }
        window.press("up", cx);
        assert_revealed(window, "check-group-passed");
        for index in (0..12usize).rev() {
            window.press("up", cx);
            assert_revealed(window, ("check-details", index));
        }
        // Reading further down with the wheel must not move focus or snap back.
        window.scroll(
            "overview-scroll-checks",
            ScrollDelta::Pixels(point(px(0.), px(-300.))),
            cx,
        );
        let first = ("check-details", 0usize);
        let scrolled = window.find(first).bounds();
        settle(window, cx);
        assert!(!window.find(first).visible());
        assert_eq!(window.find(first).focused(), Some(true));
        assert_eq!(window.find(first).bounds(), scrolled);
        window.press("right", cx);
        assert_eq!(workbench.read(cx).shown_kind(), ContextKind::Annotations);
        assert!(workbench.read(cx).context_selector.is_focused(window));
    });
}

#[gpui_kit::test]
fn check_disclosures_keep_panel_navigation_and_reset_with_the_review(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    let review = |path| linked_checks(path, &["success", "neutral"]);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(review("a.rs"), vec![], cx);
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Checks, window, cx);
        });
        settle(window, cx);
        let expanded = |cx: &gpui_kit::App| {
            workbench
                .read(cx)
                .active
                .as_ref()
                .unwrap()
                .expanded_checks
                .clone()
        };
        assert!(expanded(cx).is_empty());
        // From the selector, pass Close to reach the first disclosure.
        window.press("down", cx);
        window.press("down", cx);
        window.press("enter", cx);
        assert_eq!(expanded(cx), [CheckGroup::Passed].into());
        window.press("down", cx);
        assert_revealed(window, ("check-details", 0usize));
        window.press("down", cx);
        window.press("space", cx);
        assert_eq!(
            expanded(cx),
            [CheckGroup::Passed, CheckGroup::Neutral].into()
        );
        for index in 0..2usize {
            assert!(window.find(("check-details", index)).visible());
        }
        window.press("space", cx);
        assert!(window.try_find(("check-details", 1usize)).is_none());
        assert!(window.find(("check-details", 0usize)).visible());
        window.press("up", cx);
        window.press("up", cx);
        window.press("space", cx);
        assert!(expanded(cx).is_empty());
        window.press("right", cx);
        assert_eq!(workbench.read(cx).shown_kind(), ContextKind::Annotations);
        assert!(workbench.read(cx).context_selector.is_focused(window));
        window.press("left", cx);
        assert_eq!(workbench.read(cx).shown_kind(), ContextKind::Checks);
        window.press("down", cx);
        window.press("down", cx);
        window.press("down", cx);
        window.press("space", cx);
        assert_eq!(expanded(cx), [CheckGroup::Neutral].into());
        window.press("left", cx);
        assert_eq!(workbench.read(cx).shown_kind(), ContextKind::Comments);
        assert_eq!(expanded(cx), [CheckGroup::Neutral].into());
        workbench.update(cx, |app, cx| app.install(review("b.rs"), vec![], cx));
        assert!(expanded(cx).is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_selector_says_when_its_menu_is_open(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.showing_home = false;
            app.inspector_visible = true;
            assert_eq!(selector_node(app, cx).is_expanded(), Some(false));
            app.toggle_context_menu(window, cx);
            assert_eq!(selector_node(app, cx).is_expanded(), Some(true));
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn esc_closes_the_open_menu_first_and_the_panel_only_when_no_menu_is_open(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.showing_home = false;
            app.inspector_visible = true;
        });
        settle(window, cx);
        workbench.update(cx, |app, cx| app.toggle_context_menu(window, cx));
        settle(window, cx);
        window.press("escape", cx);
        settle(window, cx);
        workbench.update(cx, |app, _| {
            assert!(!app.context_menu, "Esc closes the menu");
            assert!(app.inspector_visible, "and keeps the panel");
            assert!(
                app.context_selector.is_focused(window),
                "and focuses the selector"
            );
        });
        window.press("escape", cx);
        settle(window, cx);
        assert!(
            !workbench.read(cx).inspector_visible,
            "a second Esc closes the panel"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn closing_the_panel_with_the_menu_open_leaves_no_menu_behind(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.showing_home = false;
            app.inspector_visible = true;
        });
        settle(window, cx);
        // The Close button and the Inspector key both run Command::Inspector.
        for _ in 0..2 {
            workbench.update(cx, |app, cx| app.toggle_context_menu(window, cx));
            settle(window, cx);
            assert!(workbench.read(cx).context_menu);
            workbench.update(cx, |app, cx| app.command(Command::Inspector, window, cx));
            settle(window, cx);
            assert!(!workbench.read(cx).inspector_visible);
            assert!(
                !workbench.read(cx).context_menu,
                "the menu does not outlive the panel"
            );
            workbench.update(cx, |app, cx| app.command(Command::Inspector, window, cx));
            settle(window, cx);
            assert!(workbench.read(cx).inspector_visible);
            assert!(!workbench.read(cx).context_menu, "it opens without a menu");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_stored_kind_the_review_lacks_shows_description_and_is_kept_for_the_next_review(
    cx: &mut TestAppContext,
) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(with_sessions(), vec![], cx);
            app.context_kind = ContextKind::Sessions;
            assert_eq!(app.shown_kind(), ContextKind::Sessions);
            app.install(opened("b.rs", "new"), vec![], cx);
            assert_eq!(app.shown_kind(), ContextKind::Description);
            app.install(with_sessions(), vec![], cx);
            assert_eq!(app.shown_kind(), ContextKind::Sessions);
        });
        window.render_frame(cx);
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_menu_lists_the_kinds_and_choosing_one_shows_it_and_closes_the_menu(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(with_sessions(), vec![], cx);
            app.inspector_visible = true;
            app.toggle_context_menu(window, cx);
            assert!(app.context_menu);
        });
        // Drawing twice lets the anchor report where it is, which the menu waits for.
        window.render_frame(cx);
        window.render_frame(cx);
        workbench.update(cx, |app, cx| {
            app.choose_kind(ContextKind::Checks, window, cx);
            assert!(!app.context_menu, "choosing closes the menu");
            for kind in app.available_kinds().to_vec() {
                app.context_kind = kind;
            }
        });
        for kind in ContextKind::ALL {
            workbench.update(cx, |app, _| {
                app.context_kind = kind;
                app.context_menu = true;
            });
            window.render_frame(cx);
            window.render_frame(cx);
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn narrow_lens_navigation_does_not_cover_the_comparison(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.showing_home = false;
            app.show_lenses(window, cx);
            app.navigate_lens("settings", cx);
            let files = if app.files_visible {
                px(app.files_width)
            } else {
                px(0.)
            };
            assert_eq!(
                app.diff_pane_width(window),
                window.viewport_size().width - files
            );
        });
        settle(window, cx);
    });
    assert!(visual.debug_bounds("inspector-overlay").is_none());
    assert!(visual.debug_bounds("lens-body").is_some());
    visual.simulate_resize(size(px(1440.), px(900.)));
    visual.update(settle);
    assert!(visual.debug_bounds("lens-body").is_some());
    assert!(visual.debug_bounds("inspector-overlay").is_none());
}
