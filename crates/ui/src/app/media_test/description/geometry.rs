use super::*;
use gpui_kit::{App, Bounds, InputEvent, KeyDownEvent, KeyUpEvent, Keystroke, Pixels};

const PANEL: &str = "overview-scroll-description";

fn prompt(w: &Window, index: usize, host: &str) -> Bounds<Pixels> {
    let name = format!("{}. Canvas", index + 1);
    assert_eq!(
        w.find(("description-identity", index)).label(),
        Some(format!("Image {}", index + 1).as_str())
    );
    named_prompt(w, index, host, &name)
}

fn named_prompt(w: &Window, index: usize, host: &str, name: &str) -> Bounds<Pixels> {
    let viewport = w.find(PANEL).bounds();
    let mat = w.find(("description-image", index));
    assert_eq!(mat.label(), Some(format!("{name} from {host}").as_str()));
    assert_eq!(
        w.find(("description-load", index)).label(),
        Some(format!("Load {name} from {host}").as_str())
    );
    let label = w.find(("description-host", index)).bounds();
    let ring = w
        .find(("description-action", index))
        .bounds()
        .dilate(px(3.));
    assert!(label.bottom() <= ring.top());
    for bounds in [label, ring] {
        assert_eq!(mat.bounds().intersect(&bounds), bounds);
        assert_eq!(viewport.intersect(&bounds), bounds);
    }
    mat.bounds()
}

#[gpui_kit::test]
fn extreme_declared_and_decoded_ratios_fit_the_panel(cx: &mut TestAppContext) {
    for (name, width, height, expected) in [
        ("wide", 8192, 32, size(px(255.), px(88.))),
        ("tall", 32, 8192, size(px(216.), px(440.))),
    ] {
        for declared in [true, false] {
            let blobs = Arc::new(Blobs::default());
            let src = format!("https://images.example.org/{name}");
            let body = if declared {
                format!("<img width='{width}' height='{height}' src='{src}' alt='Canvas'>")
            } else {
                format!("![Canvas]({src})")
            };
            let holds = cx.update(crate::media::hold_decode_slots);
            let (_, v) = open(cx, &body, blobs.clone());
            v.update(|w, cx| {
                first_picture(w, cx);
                let frame = named_prompt(w, 0, "images.example.org", "Canvas");
                if declared {
                    assert_eq!(frame.size, expected);
                }
                assert!(blobs.images.lock().unwrap().is_empty());
                w.press("enter", cx);
                let pending = w.find(("description-image", 0usize));
                assert_eq!(pending.label(), Some("Loading Canvas"));
                assert_eq!(pending.bounds().size, frame.size);
            });
            drop(holds);
            settle(v);
            assert_eq!(blobs.images.lock().unwrap().len(), 1);
            v.update(|w, _| {
                revealed(w, 0);
                assert_eq!(
                    w.find(("description-image", 0usize)).bounds().size,
                    expected
                );
            });
        }
    }
}

const FIRST: &str = "images.example.org";
fn mixed() -> String {
    format!(
        "![Canvas](https://{FIRST}/a)\n\n{}",
        "![Canvas](https://other.example.org/b)\n\n".repeat(9)
    )
}

#[gpui_kit::test]
fn end_then_enter_only_reveals_the_original_host(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &mixed(), blobs.clone());
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("pagedown", cx);
        w.render_frame(cx);
        assert!(!w.find(("description-host", 0usize)).visible());
        w.press("end", cx);
        assert!(!w.find(("description-host", 0usize)).visible());
        prompt(w, 9, "other.example.org");
        w.press("enter", cx);
    });
    settle(v);
    v.update(|w, cx| {
        prompt(w, 0, FIRST);
        w.press("home", cx);
    });
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|w, cx| w.press("enter", cx));
    settle(v);
    v.update(|_, cx| {
        let first = app
            .read(cx)
            .media
            .description
            .as_ref()
            .unwrap()
            .image(0)
            .unwrap();
        assert_eq!(
            blobs.images.lock().unwrap().as_slice(),
            std::slice::from_ref(&first.picture.source)
        );
    });
}

pub(super) fn down(w: &mut Window, cx: &mut App, key: &'static str, is_held: bool) -> bool {
    let result = w.dispatch_event(
        KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held,
            prefer_character_input: false,
        }
        .to_platform_input(),
        cx,
    );
    w.render_frame(cx);
    !result.propagate
}

pub(super) fn up(w: &mut Window, cx: &mut App, key: &'static str) {
    w.dispatch_event(
        KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        }
        .to_platform_input(),
        cx,
    );
    w.render_frame(cx);
}

#[gpui_kit::test]
fn inspector_toggles_once_per_press_even_after_focus_transfer(cx: &mut TestAppContext) {
    let key = if cfg!(target_os = "macos") {
        "cmd-i"
    } else {
        "ctrl-i"
    };
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, "![Canvas](https://example.org/a)", blobs.clone());
    let reads = blobs.images.lock().unwrap().len();
    v.update(|w, cx| {
        // Native menus look up the action in the whole keymap. The window
        // must leave the actual keystroke to the repeat-aware listener.
        let action = crate::commands::Inspector;
        let bindings = cx.key_bindings();
        let map = bindings.borrow();
        let mut menu = map.bindings_for_action(&action);
        assert_eq!(
            menu.next()
                .unwrap()
                .match_keystrokes(&[Keystroke::parse(key).unwrap()]),
            Some(false)
        );
        assert!(menu.next().is_none());
        assert!(w.bindings_for_action(&action).is_empty());
        down(w, cx, key, false);
        assert!(!app.read(cx).inspector_visible);
        up(w, cx, key);
        w.activate_window();
    });
    v.deactivate_window();
    v.update(|w, _| w.activate_window());
    for _ in 0..3 {
        v.update(|w, cx| assert!(down(w, cx, key, true)));
        settle(v);
        v.update(|_, cx| assert!(!app.read(cx).inspector_visible));
    }
    assert_eq!(blobs.images.lock().unwrap().len(), reads);
    v.update(|w, cx| {
        up(w, cx, key);
        for visible in [true, false, true] {
            down(w, cx, key, false);
            assert_eq!(app.read(cx).inspector_visible, visible);
            down(w, cx, key, true);
            assert_eq!(app.read(cx).inspector_visible, visible);
            up(w, cx, key);
        }
    });
}

#[gpui_kit::test]
fn held_navigation_and_editing_still_reach_their_controls(cx: &mut TestAppContext) {
    let (app, v) = open(cx, &mixed(), Arc::new(Blobs::default()));
    v.update(|w, cx| {
        first_picture(w, cx);
        prompt(w, 0, FIRST);
        down(w, cx, "pagedown", true);
        assert!(!w.find(("description-host", 0usize)).visible());
        up(w, cx, "pagedown");
        w.press(
            if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            },
            cx,
        );
        let input = app.read(cx).find_input.clone();
        input.update(cx, |input, cx| input.set_value("iii", w, cx));
        down(w, cx, "backspace", false);
        down(w, cx, "backspace", true);
        up(w, cx, "backspace");
        assert_eq!(input.read(cx).value().as_ref(), "i");
    });
}

#[gpui_kit::test]
fn a_held_key_cannot_load_or_open_the_picture_it_revealed(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, &mixed(), blobs.clone());
        v.update(|w, cx| {
            first_picture(w, cx);
            w.press("end", cx);
            assert!(!w.find(("description-host", 0usize)).visible());
            down(w, cx, key, false);
            prompt(w, 0, FIRST);
            // Repeated downs, then synthetic repeat pairs after release.
            for held in [false, true, true] {
                down(w, cx, key, held);
            }
            up(w, cx, key);
            for _ in 0..3 {
                down(w, cx, key, true);
                up(w, cx, key);
            }
        });
        settle(v);
        assert!(blobs.images.lock().unwrap().is_empty());
        v.update(|w, cx| {
            prompt(w, 0, FIRST);
            w.press(key, cx);
        });
        settle(v);
        assert_eq!(blobs.images.lock().unwrap().len(), 1);
        v.update(|w, cx| {
            revealed(w, 0);
            down(w, cx, key, true);
            up(w, cx, key);
            assert!(app.read(cx).media.viewer.is_none());
            w.press(key, cx);
            assert!(app.read(cx).media.viewer_focus.is_focused(w));
            w.press("escape", cx);
            revealed(w, 0);
        });
    }
}

#[gpui_kit::test]
fn disclosure_must_be_visible_on_both_down_and_release(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (_, v) = open(cx, &mixed(), blobs.clone());
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("end", cx);
        down(w, cx, "enter", false);
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(900.))), cx);
        w.render_frame(cx);
        prompt(w, 0, FIRST);
        up(w, cx, "enter");
        prompt(w, 0, FIRST);
        down(w, cx, "space", false);
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-900.))), cx);
        assert!(!w.find(("description-host", 0usize)).visible());
        up(w, cx, "space");
        prompt(w, 0, FIRST);
    });
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn key_release_elsewhere_does_not_arm_or_disable_a_prompt(cx: &mut TestAppContext) {
    for key in ["enter", "space"] {
        let blobs = Arc::new(Blobs::default());
        let (_, v) = open(cx, &mixed(), blobs.clone());
        v.update(|w, cx| {
            first_picture(w, cx);
            w.press("end", cx);
            down(w, cx, key, false);
            w.press("tab", cx);
            down(w, cx, key, false);
            up(w, cx, key);
            prompt(w, 1, "other.example.org");
            w.press("shift-tab", cx);
            prompt(w, 0, FIRST);
            down(w, cx, key, false);
            w.press("tab", cx);
            up(w, cx, key);
            w.press("shift-tab", cx);
            prompt(w, 0, FIRST);
            assert!(blobs.images.lock().unwrap().is_empty());
            w.press(key, cx);
        });
        settle(v);
        assert_eq!(blobs.images.lock().unwrap().len(), 1);
    }
}

#[gpui_kit::test]
fn a_clipped_press_cannot_complete_an_earlier_key_down(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (_, v) = open(cx, &mixed(), blobs.clone());
    v.update(|w, cx| {
        first_picture(w, cx);
        down(w, cx, "enter", false);
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-900.))), cx);
        assert!(!w.find(("description-host", 0usize)).visible());
        down(w, cx, "space", false);
        prompt(w, 0, FIRST);
        up(w, cx, "space");
        up(w, cx, "enter");
        prompt(w, 0, FIRST);
    });
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn a_keyboard_reveal_does_not_swallow_a_separate_click(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &mixed(), blobs.clone());
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("end", cx);
        down(w, cx, "space", false);
        prompt(w, 0, FIRST);
        // AccessKit's default Click also dispatches a pointer down/up at the center.
        w.click(("description-action", 0usize), cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    v.update(|w, cx| {
        down(w, cx, "space", true);
        up(w, cx, "space");
        assert!(app.read(cx).media.viewer.is_none());
        w.click(("description-image", 0usize), cx);
        assert!(app.read(cx).media.viewer_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn clicking_below_a_clipped_host_only_focuses_and_reveals_it(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &mixed(), blobs.clone());
    v.simulate_resize(size(px(1360.), px(900.)));
    v.simulate_resize(size(px(900.), px(620.)));
    settle(v);
    v.update(|w, cx| {
        let top = w.find(PANEL).bounds().top();
        let bottom = w.find(("description-host", 0usize)).bounds().bottom();
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), top - bottom)), cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(
            w.find(("description-host", 0usize)).bounds().bottom() <= w.find(PANEL).bounds().top()
        );
        w.click(("description-action", 0usize), cx);
    });
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|w, cx| {
        prompt(w, 0, FIRST);
        let first = app
            .read(cx)
            .media
            .description
            .as_ref()
            .unwrap()
            .image(0)
            .unwrap();
        assert!(first.focus.is_focused(w));
        assert!(!first.consent);
        w.click(("description-action", 0usize), cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn long_disclosure_cannot_authorize_until_the_prompt_fits(cx: &mut TestAppContext) {
    let host = format!("{}{}", ("w".repeat(63) + ".").repeat(3), "w".repeat(61));
    let blobs = Arc::new(Blobs::default());
    let (_, v) = open(cx, &format!("![Canvas](https://{host}/a)"), blobs.clone());
    v.simulate_resize(size(px(900.), px(330.)));
    v.update(|w, cx| {
        first_picture(w, cx);
        for _ in 0..2 {
            w.press("enter", cx);
        }
    });
    settle(v);
    v.update(|w, cx| {
        let button = w.find(("description-action", 0usize)).bounds();
        let delta = w.find(PANEL).bounds().bottom() - button.bottom() - px(10.);
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), delta)), cx);
        assert!(w.find(("description-host", 0usize)).bounds().top() < w.find(PANEL).bounds().top());
        w.click(("description-action", 0usize), cx);
    });
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.simulate_resize(size(px(900.), px(620.)));
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|w, cx| {
        named_prompt(w, 0, &host, "Canvas");
        assert!(w.find(("description-host", 0usize)).bounds().size.height >= px(240.));
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn resize_reveals_keyboard_focus_without_undoing_manual_scroll(cx: &mut TestAppContext) {
    for load in [false, true] {
        let host = if load { FIRST } else { "example.org" };
        let body =
            format!("<img width='320' height='200' src='https://{host}/a' alt='Canvas'>\n\n")
                .repeat(7);
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, &body, blobs.clone());
        v.simulate_resize(size(px(1360.), px(900.)));
        v.update(|_, cx| app.update(cx, |app, _| app.preferred_widths.overview = 400.));
        settle(v);
        v.update(|w, cx| {
            first_picture(w, cx);
            for _ in 0..2 {
                w.press("tab", cx);
            }
            if load {
                prompt(w, 2, host);
                w.hover(PANEL, cx);
            } else {
                revealed(w, 2);
            }
        });
        v.simulate_resize(size(px(900.), px(620.)));
        settle(v);
        v.update(|w, cx| {
            if load {
                prompt(w, 2, host);
                assert!(
                    app.read(cx)
                        .media
                        .description
                        .as_ref()
                        .unwrap()
                        .image(2)
                        .unwrap()
                        .focus
                        .is_focused(w)
                );
                assert!(blobs.images.lock().unwrap().is_empty());
            } else {
                revealed(w, 2);
            }
            w.press("enter", cx);
        });
        settle(v);
        v.update(|w, cx| {
            if load {
                assert_eq!(blobs.images.lock().unwrap().len(), 1);
            } else {
                assert!(app.read(cx).media.viewer_focus.is_focused(w));
                w.press("escape", cx);
            }
            revealed(w, 2);
            w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-1600.))), cx);
        });
        settle(v);
        v.update(|w, cx| {
            assert!(!w.find(("description-image", 2usize)).visible());
            assert!(w.find(("description-image", 6usize)).visible());
            w.press("shift-tab", cx);
            if load {
                prompt(w, 1, host);
            } else {
                revealed(w, 1);
            }
        });
    }
}
