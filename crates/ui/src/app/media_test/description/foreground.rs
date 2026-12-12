use super::*;
use crate::{
    app::Panel,
    commands::{self, Command},
};
use gpui_kit::{App, FocusHandle, MouseButton};

const BODY: &str = "![Canvas](https://images.example.org/a)";

fn load(app: &Entity<Workbench>, cx: &App) -> FocusHandle {
    app.read(cx)
        .media
        .description
        .as_ref()
        .unwrap()
        .image(0)
        .unwrap()
        .focus
        .clone()
}

fn no_consent(app: &Entity<Workbench>, v: &mut VisualTestContext, blobs: &Blobs) {
    settle(v);
    v.update(|_, cx| {
        assert!(
            !app.read(cx)
                .media
                .description
                .as_ref()
                .unwrap()
                .image(0)
                .unwrap()
                .consent
        )
    });
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn shortcuts_and_menu_actions_leave_focus_inside_the_dialog(cx: &mut TestAppContext) {
    let inspector = if cfg!(target_os = "macos") {
        "cmd-i"
    } else {
        "ctrl-i"
    };
    for (command, panel) in [
        (Command::Palette, Panel::Palette),
        (Command::Open, Panel::Open),
        (Command::Keys, Panel::Keys),
        (Command::Preview, Panel::Preview),
        (Command::Recent, Panel::Recent),
        (Command::Themes, Panel::Themes),
    ] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, BODY, blobs.clone());
        v.simulate_resize(size(px(780.), px(520.)));
        v.update(|w, cx| {
            w.press(inspector, cx);
            assert!(!app.read(cx).inspector_visible);
            app.update(cx, |app, cx| app.command(command, w, cx));
        });
        settle(v);
        v.dispatch_action(commands::Inspector);
        v.dispatch_action(commands::Find);
        v.dispatch_action(commands::Files);
        v.update(|w, cx| {
            assert!(!app.read(cx).inspector_visible);
            w.press(inspector, cx);
            for _ in 0..3 {
                w.press("down", cx);
            }
            let a = app.read(cx);
            assert_eq!(a.panel, panel);
            assert!(a.panel_focus.contains_focused(w, cx), "{panel:?}");
            assert!(!a.inspector_visible);
            w.press("escape", cx);
            assert_eq!(app.read(cx).panel, Panel::None);
            w.press(inspector, cx);
        });
        no_consent(&app, v, &blobs);
        v.update(|w, cx| {
            for _ in 0..3 {
                w.press("down", cx);
            }
            assert!(load(&app, cx).is_focused(w));
            w.press("enter", cx);
        });
        settle(v);
        assert_eq!(blobs.images.lock().unwrap().len(), 1);
    }
}

#[gpui_kit::test]
fn selecting_overview_in_commands_opens_it_after_dismissal(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, BODY, blobs.clone());
    v.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.command(Command::Inspector, w, cx);
            a.command(Command::Palette, w, cx);
            a.palette_input
                .update(cx, |input, cx| input.set_value("overview", w, cx));
        });
        w.render_frame(cx);
        w.press("enter", cx);
        let a = app.read(cx);
        assert_eq!(a.panel, Panel::None);
        assert!(a.inspector_visible && a.overview_focus.is_focused(w));
    });
    no_consent(&app, v, &blobs);
}

#[gpui_kit::test]
fn even_leaked_focus_cannot_approve_a_covered_prompt(cx: &mut TestAppContext) {
    for panel in [Panel::Palette, Panel::Open, Panel::Outbox, Panel::None] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, BODY, blobs.clone());
        v.update(|w, cx| {
            app.update(cx, |a, cx| {
                a.overview_hovered = true;
                if panel == Panel::None {
                    a.toggle_context_menu(w, cx);
                } else {
                    a.set_panel(panel);
                }
            });
            load(&app, cx).focus(w, cx);
            w.render_frame(cx);
            assert!(load(&app, cx).is_focused(w));
            w.press("enter", cx);
            geometry::down(w, cx, "space", false);
            w.press("escape", cx);
            assert_eq!(app.read(cx).panel, Panel::None);
            assert!(!app.read(cx).context_menu);
            load(&app, cx).focus(w, cx);
            w.render_frame(cx);
            geometry::down(w, cx, "space", true);
            geometry::up(w, cx, "space");
        });
        no_consent(&app, v, &blobs);
        v.update(|w, cx| w.press("space", cx));
        settle(v);
        assert_eq!(blobs.images.lock().unwrap().len(), 1);
    }
}

#[gpui_kit::test]
fn pointer_press_must_belong_to_this_uninterrupted_exposure(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    // The button sits below the kind menu, so it can dismiss it.
    let tall = "<img width='260' height='380' src='https://images.example.org/a'>";
    let (app, v) = open(cx, tall, blobs.clone());
    let button = ("description-action", 0usize);
    enum Interrupt {
        Dialog,
        Kind,
        Review,
    }
    for change in [Interrupt::Dialog, Interrupt::Kind, Interrupt::Review] {
        let at = v.update(|w, _| w.find(button).bounds().center());
        v.simulate_mouse_down(at, MouseButton::Left, Default::default());
        v.update(|w, cx| {
            app.update(cx, |a, cx| match change {
                Interrupt::Review => a.install(review(&tall.replace("images", "new")), vec![], cx),
                Interrupt::Kind => {
                    a.choose_kind(ContextKind::Checks, w, cx);
                    a.choose_kind(ContextKind::Description, w, cx);
                }
                Interrupt::Dialog => {
                    a.command(Command::Keys, w, cx);
                    a.command(Command::Cancel, w, cx);
                }
            });
        });
        settle(v);
        v.simulate_mouse_up(at, MouseButton::Left, Default::default());
        no_consent(&app, v, &blobs);
    }
    // An outside click dismisses the kind menu. It is not also a Load.
    v.update(|w, cx| {
        app.update(cx, |a, cx| a.toggle_context_menu(w, cx));
        w.render_frame(cx);
        w.click(button, cx);
    });
    no_consent(&app, v, &blobs);
    v.update(|w, cx| {
        assert!(!app.read(cx).context_menu);
        w.click(button, cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn a_tooltip_over_the_host_only_reveals_the_prompt(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &format!("{BODY}\n\n").repeat(10), blobs.clone());
    let close = v.update(|w, cx| {
        w.press("tab", cx);
        w.press("tab", cx);
        let panel = "overview-scroll-description";
        let top = w.find(panel).bounds().top();
        let label = w.find(("description-host", 0usize)).bounds();
        w.scroll(
            panel,
            ScrollDelta::Pixels(point(px(0.), top - label.top() + px(2.))),
            cx,
        );
        point(px(880.), top - px(18.))
    });
    settle(v);
    v.simulate_mouse_move(close, None, Default::default());
    v.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    settle(v);
    v.update(|w, cx| {
        let label = w.find(("description-host", 0usize)).bounds();
        assert!(label.top() >= w.find("overview-scroll-description").bounds().top());
        w.press("enter", cx);
    });
    no_consent(&app, v, &blobs);
    v.update(|w, cx| w.press("enter", cx));
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn window_deactivation_and_overlapping_files_interrupt_a_press(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, BODY, blobs.clone());
    v.update(|w, cx| {
        load(&app, cx).focus(w, cx);
        w.render_frame(cx);
        geometry::down(w, cx, "enter", false);
    });
    v.deactivate_window();
    settle(v);
    v.update(|w, cx| {
        assert!(!w.is_window_active());
        geometry::up(w, cx, "enter");
        w.press("enter", cx);
        w.activate_window();
    });
    no_consent(&app, v, &blobs);
    v.simulate_resize(size(px(360.), px(620.)));
    v.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.files_visible = false;
            a.files_peek.open = true;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(app.read(cx).files_cover_overview(w));
        assert!(load(&app, cx).is_focused(w));
        w.press("enter", cx);
        app.update(cx, |a, cx| {
            a.files_peek.open = false;
            cx.notify();
        });
    });
    no_consent(&app, v, &blobs);
    v.update(|w, cx| w.press("enter", cx));
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn covering_a_reader_withdraws_deferred_and_queued_demand(cx: &mut TestAppContext) {
    for command in [
        Command::Palette,
        Command::Open,
        Command::Keys,
        Command::Home,
    ] {
        let holds = cx.update(crate::media::hold_decode_slots);
        let blobs = Arc::new(Blobs::default());
        let body = "![Canvas](https://example.org/a)\n\n".repeat(10);
        let (app, v) = open(cx, &body, blobs.clone());
        v.update(|w, cx| {
            w.scroll(
                "overview-scroll-description",
                ScrollDelta::Pixels(point(px(0.), px(-1800.))),
                cx,
            );
            w.render_frame(cx);
            app.update(cx, |a, cx| {
                assert_eq!(a.media.store.as_ref().unwrap().in_flight(), 2);
                a.command(command, w, cx);
                assert!(a.media.description.as_ref().unwrap().visible.is_empty());
            });
        });
        drop(holds);
        v.simulate_resize(size(px(1360.), px(900.)));
        settle(v);
        assert!(blobs.images.lock().unwrap().is_empty());
        v.update(|w, cx| w.press("escape", cx));
        settle(v);
        let reads = blobs.images.lock().unwrap().len();
        assert!(reads > 0);
        for _ in 0..3 {
            v.update(|w, cx| {
                w.press("f1", cx);
                w.press("escape", cx);
            });
            settle(v);
        }
        assert_eq!(blobs.images.lock().unwrap().len(), reads);
    }
}

#[gpui_kit::test]
fn a_disclosed_long_press_completes_once_but_not_across_a_modal(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, BODY, blobs.clone());
        v.update(|w, cx| {
            w.press("tab", cx);
            w.press("tab", cx);
            geometry::down(w, cx, key, false);
            app.update(cx, |a, cx| a.command(Command::Palette, w, cx));
            w.render_frame(cx);
            w.press("escape", cx);
            geometry::down(w, cx, key, true);
            geometry::up(w, cx, key);
        });
        no_consent(&app, v, &blobs);
        for viewer in [false, true] {
            v.update(|w, cx| {
                assert!(load(&app, cx).is_focused(w));
                for held in [false, true, true] {
                    geometry::down(w, cx, key, held);
                }
                assert!(app.read(cx).media.viewer.is_none());
                geometry::up(w, cx, key);
            });
            settle(v);
            assert_eq!(blobs.images.lock().unwrap().len(), 1);
            v.update(|w, cx| assert_eq!(app.read(cx).media.viewer_focus.is_focused(w), viewer));
        }
    }
}
