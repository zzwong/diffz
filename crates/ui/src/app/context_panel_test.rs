//! The context panel's kinds: which a review has, what the header says and what the menu does.
use super::{
    Workbench,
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
    for (review, count) in [(opened("a.rs", "new"), 4), (with_sessions(), 5)] {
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

#[gpui_kit::test]
fn scrolled_threads_open_by_keyboard_and_return_to_the_visible_opener(cx: &mut TestAppContext) {
    use diffz_core::domain::{Side, ThreadComment};
    cx.update(crate::commands::bind);
    let (workbench, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        let mut review = opened("a.rs", &"long_name".repeat(150));
        review.snapshot.comments = (1..=12)
            .map(|id| ThreadComment {
                id,
                root_id: id,
                path: "a.rs".into(),
                side: Some(Side::Right),
                line: Some(1),
                start_line: None,
                file_level: None,
                body: "Resolved.".into(),
                author: "Bo".into(),
                commit_id: String::new(),
                created_at: None,
            })
            .collect();
        workbench.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.inspector_visible = true;
            app.overview_width = 280.;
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

fn narrow_checks(
    review: Opened,
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (workbench, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.overview_width = 280.;
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Checks, window, cx);
        });
        settle(window, cx);
        assert_eq!(window.find("review-overview").bounds().size.width, px(280.));
    });
    (workbench, visual)
}

fn refresh(workbench: &Entity<Workbench>, mut review: Opened, visual: &mut VisualTestContext) {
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
