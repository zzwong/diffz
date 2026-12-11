use super::{
    Panel, Workbench,
    rich_ownership_test::{offline_workbench, opened},
};
use crate::{chrome::footer_hints, commands::Command};
use gpui_kit::{AppContext, TestAppContext};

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
