//! The context panel's kinds: which a review has, what the header says and what the menu does.
use super::{
    Workbench,
    rich_ownership_test::{offline_workbench, opened},
};
use crate::commands::Command;
use crate::review_panels::{CheckGroup, ContextKind};
use diffz_core::{
    provider::Opened,
    review_details::{AgentSessions, Check, SessionCoverage},
};
use gpui_kit::{
    AppContext, Element, TestAppContext, VisualTestContext, Window, accesskit, px, size,
    test::TestWindowExt,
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

#[gpui_kit::test]
fn check_disclosures_keep_panel_navigation_and_reset_with_the_review(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    let review = |path| {
        let mut review = opened(path, "new");
        review.snapshot.overview.checks = ["success", "neutral"]
            .map(|result| Check {
                kind: "Check".into(),
                name: result.into(),
                status: "completed".into(),
                conclusion: Some(result.into()),
                url: None,
            })
            .into();
        review
    };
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
