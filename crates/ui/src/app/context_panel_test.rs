//! The context panel's kinds: which a review has, what the header says and what the menu does.
use super::{
    Workbench,
    rich_ownership_test::{offline_workbench, opened},
};
use crate::review_panels::ContextKind;
use diffz_core::{
    provider::Opened,
    review_details::{AgentSessions, SessionCoverage},
};
use gpui_kit::{AppContext, Element, TestAppContext, accesskit, test::TestWindowExt};

fn with_sessions() -> Opened {
    let mut review = opened("a.rs", "new");
    review.snapshot.overview.sessions = Some(AgentSessions {
        coverage: SessionCoverage::Complete,
        rows: vec![],
        url: None,
    });
    review
}

/// What assistive technology reads as the header's name.
fn header_name(app: &Workbench, cx: &mut gpui_kit::Context<Workbench>) -> String {
    let header = app.context_header(app.shown_kind(), cx);
    let heading = header.heading();
    let mut node = accesskit::Node::new(heading.a11y_role().expect("the header is a heading"));
    heading.write_a11y_info(&mut node);
    node.label().expect("the header has a name").to_string()
}

#[gpui_kit::test]
fn the_header_names_each_kind_the_review_has_at_rest_and_under_the_pointer(
    cx: &mut TestAppContext,
) {
    for (review, count) in [(opened("a.rs", "new"), 4), (with_sessions(), 5)] {
        let (window, workbench) = offline_workbench(cx);
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.install(review, vec![], cx);
                app.inspector_visible = true;
                let kinds = app.available_kinds();
                assert_eq!(kinds.len(), count);
                for &kind in kinds {
                    app.context_kind = kind;
                    for hovered in [true, false] {
                        app.overview_hovered = hovered;
                        assert_eq!(app.shown_kind(), kind);
                        assert_eq!(header_name(app, cx), kind.label());
                    }
                }
            });
            window.render_frame(cx);
        })
        .unwrap();
    }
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
            assert_eq!(header_name(app, cx), "Sessions");
            app.install(opened("b.rs", "new"), vec![], cx);
            assert_eq!(app.shown_kind(), ContextKind::Description);
            assert_eq!(header_name(app, cx), "Description");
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
            assert_eq!(header_name(app, cx), "Checks");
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
