use super::*;
use crate::{app::Panel, commands::Command};

const EXTERNAL: &str = "![Canvas](https://images.example.org/a)\n\n";

#[gpui_kit::test]
fn dialogs_keep_focus_then_return_to_the_selector_when_a_picture_expires(cx: &mut TestAppContext) {
    for (command, panel) in [
        (Command::Palette, Panel::Palette),
        (Command::Open, Panel::Open),
        (Command::Keys, Panel::Keys),
        (Command::Preview, Panel::Preview),
        (Command::Recent, Panel::Recent),
        (Command::Themes, Panel::Themes),
    ] {
        for next in [EXTERNAL, "![Replacement](https://other.example.org/b)"] {
            let blobs = Arc::new(Blobs::default());
            let (app, v) = open(cx, EXTERNAL, blobs.clone());
            v.update(|w, cx| {
                first_picture(w, cx);
                app.update(cx, |a, cx| a.command(command, w, cx));
            });
            settle(v);
            refresh_pr(v, &app, &blobs, review(next).snapshot);
            settle(v);
            v.update(|w, cx| {
                let a = app.read(cx);
                assert_eq!(a.panel, panel);
                assert!(a.panel_focus.contains_focused(w, cx));
                w.press("escape", cx);
                assert!(app.read(cx).context_selector.is_focused(w), "{panel:?}");
                w.press("down", cx);
                w.press("down", cx);
                assert_eq!(w.find("review-summary").focused(), Some(true));
                w.press(
                    if cfg!(target_os = "macos") {
                        "cmd-k"
                    } else {
                        "ctrl-k"
                    },
                    cx,
                );
                assert_eq!(app.read(cx).panel, Panel::Palette);
            });
            assert!(blobs.images.lock().unwrap().is_empty());
        }
    }
}

#[gpui_kit::test]
fn refresh_keeps_a_live_dialog_opener(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, EXTERNAL, blobs.clone());
    v.update(|w, cx| {
        w.press("tab", cx); // Close stays in the header across refresh.
        app.update(cx, |a, cx| a.command(Command::Palette, w, cx));
    });
    settle(v);
    refresh_pr(v, &app, &blobs, review(EXTERNAL).snapshot);
    settle(v);
    v.update(|w, cx| {
        w.press("escape", cx);
        w.press("down", cx);
        assert_eq!(w.find("review-summary").focused(), Some(true));
    });
}

#[gpui_kit::test]
fn an_identical_refresh_interrupts_a_press_at_the_same_position(cx: &mut TestAppContext) {
    use gpui_kit::MouseButton;

    let blobs = Arc::new(Blobs::default());
    let body = EXTERNAL.repeat(9);
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, cx| w.press("end", cx));
    settle(v);
    let button = ("description-action", 8usize);
    let at = v.update(|w, _| w.find(button).bounds().center());
    v.simulate_mouse_down(at, MouseButton::Left, Default::default());
    refresh_pr(v, &app, &blobs, review(&body).snapshot);
    settle(v);
    v.update(|w, _| assert_eq!(w.find(button).bounds().center(), at));
    v.simulate_mouse_up(at, MouseButton::Left, Default::default());
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|w, cx| w.click(button, cx));
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn unchanged_refresh_keeps_the_last_load_in_place_without_reusing_permission(
    cx: &mut TestAppContext,
) {
    let blobs = Arc::new(Blobs::default());
    let body = EXTERNAL.repeat(9);
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("enter", cx);
    });
    settle(v);
    v.update(|w, cx| {
        app.read(cx).context_selector.clone().focus(w, cx);
        w.press("end", cx);
    });
    settle(v);
    let last = v.update(|w, _| {
        assert!(!w.find(("description-image", 0usize)).visible());
        assert!(w.find(("description-image", 8usize)).visible());
        w.find(("description-image", 8usize)).bounds()
    });
    refresh_pr(v, &app, &blobs, review(&body).snapshot);
    settle(v);
    v.update(|w, cx| {
        assert_eq!(last, w.find(("description-image", 8usize)).bounds());
        let a = app.read(cx);
        let first = a.media.description.as_ref().unwrap().image(0).unwrap();
        assert!(!first.consent);
        assert!(first.natural.is_some());
        assert!(
            blobs.images.lock().unwrap()[0]
                .address(&a.active.as_ref().unwrap().snapshot)
                .is_none()
        );
        w.press("home", cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    let changed = body.replace("images.example.org", "other.example.org");
    refresh_pr(v, &app, &blobs, review(&changed).snapshot);
    settle(v);
    v.update(|w, _| {
        assert_eq!(
            w.find(("description-image", 0usize)).bounds().size.height,
            px(88.)
        )
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

fn long_host() -> String {
    format!(
        "{}{}.example.org",
        ("w".repeat(63) + ".").repeat(3),
        "w".repeat(47)
    )
}

#[gpui_kit::test]
fn restoring_wrapped_disclosures_keeps_the_visible_attachments_and_reads(cx: &mut TestAppContext) {
    for declared in [true, false] {
        let host = long_host();
        let banner = if declared {
            format!("<img width='1200' height='100' src='https://{host}/a'>\n\n")
        } else {
            format!("![Canvas](https://{host}/a)\n\n")
        };
        let mut body = banner.repeat(3);
        for i in 4..=9 {
            body.push_str(&format!(
                "<img width='320' height='300' src='https://example.org/{i}'>\n\n"
            ));
        }
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, &body, blobs.clone());
        v.simulate_resize(size(px(900.), px(560.)));
        settle(v);
        v.update(first_picture);
        for i in 0..3usize {
            v.update(|w, cx| {
                if i != 0 {
                    w.press("tab", cx);
                }
                w.press("enter", cx);
            });
            settle(v);
            v.update(|w, cx| {
                revealed(w, i);
                assert!(app.read(cx).media.picture_preview(i).is_some());
            });
        }
        v.update(|w, cx| {
            app.read(cx).context_selector.clone().focus(w, cx);
            w.press("end", cx);
        });
        settle(v);
        let frames = |w: &Window| {
            (0..9usize)
                .map(|i| w.find(("description-image", i)).bounds())
                .collect::<Vec<_>>()
        };
        let before = v.update(|w, cx| {
            let d = app.read(cx).media.description.as_ref().unwrap();
            assert_eq!(d.visible, [7, 8]);
            assert!((0..3).all(|i| d.image(i).unwrap().consent));
            frames(w)
        });
        blobs.images.lock().unwrap().clear();
        refresh_pr(v, &app, &blobs, review(&body).snapshot);
        settle(v);
        v.update(|w, cx| {
            let d = app.read(cx).media.description.as_ref().unwrap();
            assert_eq!(d.visible, [7, 8]);
            assert_eq!(frames(w), before);
            assert!((0..3).all(|i| !d.image(i).unwrap().consent));
            w.press("home", cx);
        });
        settle(v);
        v.update(|w, cx| {
            assert!(w.find(("description-host", 0usize)).visible());
            let d = app.read(cx).media.description.as_ref().unwrap();
            let reads = blobs.images.lock().unwrap();
            assert_eq!(reads.len(), 2);
            for i in [7, 8] {
                assert!(reads.contains(&d.image(i).unwrap().picture.source));
            }
        });
    }
}

#[gpui_kit::test]
fn wrapped_disclosure_is_a_floor_not_a_saved_height(cx: &mut TestAppContext) {
    let body = format!(
        "<img width='400' height='400' src='https://{}/refused' alt='Canvas'>",
        long_host()
    );
    let blobs = Arc::new(Blobs::default());
    let holds = cx.update(crate::media::hold_decode_slots);
    let (app, v) = open(cx, &body, blobs.clone());
    let mat = ("description-image", 0usize);
    let narrow = size(px(255.), px(268.));
    // The docked panel also reserves the workspace margin and its hairline.
    let side = px(375.) - crate::design::SPACE_8 - px(1.);
    let wide = size(side, side);
    v.update(|w, cx| {
        first_picture(w, cx);
        assert_eq!(w.find(mat).bounds().size, narrow);
        w.press("enter", cx);
        assert_eq!(w.find(mat).label(), Some("Loading Canvas"));
        assert_eq!(w.find(mat).bounds().size, narrow);
    });
    v.simulate_resize(size(px(1360.), px(900.)));
    v.update(|_, cx| app.update(cx, |app, _| app.preferred_widths.overview = 400.));
    settle(v);
    v.update(|w, _| assert_eq!(w.find(mat).bounds().size, wide));
    drop(holds);
    settle(v);
    v.update(|w, _| {
        assert_eq!(w.find(mat).label(), Some("Canvas: Image redirect blocked."));
        assert_eq!(w.find(mat).bounds().size, wide);
    });
    v.update(|_, cx| app.update(cx, |app, _| app.preferred_widths.overview = 280.));
    v.simulate_resize(size(px(900.), px(620.)));
    settle(v);
    v.update(|w, _| assert_eq!(w.find(mat).bounds().size, narrow));
    refresh_pr(v, &app, &blobs, review(&body).snapshot);
    settle(v);
    v.update(|w, _| assert_eq!(w.find(mat).bounds().size, narrow));
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn unchanged_refresh_measures_only_the_visible_unsized_attachments(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = "![Canvas](https://example.org/a)\n\n".repeat(12);
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, cx| w.press("end", cx));
    settle(v);
    // The unsized pictures grew as they first came into view. Stop mid-page.
    v.update(|w, cx| w.press("pageup", cx));
    settle(v);
    let frames = |w: &Window| {
        (0..12usize)
            .map(|i| w.find(("description-image", i)).bounds())
            .collect::<Vec<_>>()
    };
    let before = v.update(|w, _| frames(w));
    assert!(before.iter().any(|b| b.size.height == px(88.)));
    assert!(before.iter().any(|b| b.size.height > px(88.)));
    blobs.images.lock().unwrap().clear();
    let holds = v.update(|_, cx| crate::media::hold_decode_slots(cx));
    refresh_pr(v, &app, &blobs, review(&body).snapshot);
    settle(v);
    let expected = v.update(|w, cx| {
        assert_eq!(frames(w), before);
        let clip = w.find("overview-scroll-description").bounds();
        let d = app.read(cx).media.description.as_ref().unwrap();
        let visible: Vec<_> = (0..12).filter(|&i| before[i].intersects(&clip)).collect();
        assert!(!visible.is_empty() && !visible.contains(&0));
        assert_eq!(d.visible, visible);
        visible
            .iter()
            .map(|&i| d.image(i).unwrap().picture.source.clone())
            .collect::<Vec<_>>()
    });
    drop(holds);
    settle(v);
    v.update(|w, _| assert_eq!(frames(w), before));
    let reads = blobs.images.lock().unwrap();
    assert_eq!(reads.len(), expected.len());
    assert!(expected.iter().all(|s| reads.contains(s)));
}
