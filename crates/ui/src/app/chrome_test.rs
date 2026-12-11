use super::{
    Panel, Workbench,
    rich_ownership_test::{offline_workbench, opened, rooted_workbench},
};
use crate::{chrome::footer_hints, commands::Command};
use gpui_kit::{AppContext, Focusable, TestAppContext};

fn footer_labels(
    app: &Workbench,
    window: &gpui_kit::Window,
    cx: &gpui_kit::App,
) -> Vec<&'static str> {
    footer_hints(app.hint_context(window, cx))
        .iter()
        .map(|h| h.label)
        .collect()
}

#[gpui_kit::test]
fn home_shows_its_own_hints_and_no_message_from_the_review_it_left(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.status = "Loaded a.rs".into();
            assert_eq!(
                footer_labels(app, window, cx),
                ["next hunk", "files", "comment"],
                "an open review offers reading hints"
            );
            app.command(Command::Home, window, cx);
            assert!(app.showing_home);
            assert_eq!(
                footer_labels(app, window, cx),
                ["open source", "recent reviews"]
            );
            assert_eq!(app.status, "");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_welcome_message_stays_when_no_review_was_ever_open(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            let welcome = app.status.clone();
            assert!(!welcome.is_empty());
            app.command(Command::Home, window, cx);
            assert_eq!(app.status, welcome);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_command_that_cannot_run_stays_listed_and_says_why(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.command(Command::Palette, window, cx);
            let hits = app.palette_matches(cx);
            let enabled = app.palette_enabled(&hits);
            assert_eq!(hits.len(), crate::commands::COMMANDS.len());
            assert_eq!(enabled.len(), hits.len());
            let blocked = |app: &Workbench, command| app.command_blocked(command);
            assert_eq!(
                blocked(app, Command::NextFile),
                Some("Open a review first.")
            );
            assert_eq!(blocked(app, Command::Comment), Some("Open a review first."));
            assert_eq!(
                blocked(app, Command::OpenInEntire),
                Some("This review is not an Entire Change.")
            );
            assert_eq!(blocked(app, Command::Home), None);
            assert_eq!(blocked(app, Command::Themes), None);
            assert!(
                enabled.iter().any(|on| !on),
                "some commands are listed but cannot run yet"
            );

            app.install(opened("a.rs", "new"), vec![], cx);
            assert_eq!(blocked(app, Command::NextFile), None);
            assert_eq!(blocked(app, Command::Comment), None);
            assert_eq!(
                blocked(app, Command::Export),
                Some("Select source text first.")
            );
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_palette_opens_empty_every_time(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.command(Command::Palette, window, cx);
            assert!(app.panel == Panel::Palette);
            app.palette_input
                .update(cx, |input, cx| input.set_value("theme", window, cx));
            app.palette_index = 2;
            assert!(!app.palette_matches(cx).is_empty());
            app.set_panel(Panel::None);

            app.command(Command::Palette, window, cx);
            assert!(app.panel == Panel::Palette);
            assert_eq!(app.palette_input.read(cx).value().as_ref(), "");
            assert_eq!(app.palette_index, 0);
            assert_eq!(
                app.palette_matches(cx).len(),
                crate::commands::COMMANDS.len(),
                "every command is listed"
            );
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn tab_leaves_the_review_summary_instead_of_indenting_it(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.command(Command::Preview, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("a tab b shift-tab c");
    cx.update(|window, cx| {
        let app = app.read(cx);
        let summary = app.summary_input.read(cx);
        assert_eq!(summary.value().as_ref(), "ac");
        assert!(summary.focus_handle(cx).is_focused(window));
    });
}
