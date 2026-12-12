use super::*;
use gpui_kit::{MouseButton, ScrollEvent};

const DESCRIPTION: &str = "overview-scroll-description";
const EVIDENCE: &str = "overview-scroll-evidence";

fn clipped_mat<'a>(
    cx: &'a mut TestAppContext,
    panel: &'static str,
    host: &str,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let body = format!("<img width='300' height='660' src='https://{host}/image' alt='Map'>\n\n")
        .repeat(3);
    let (app, v) = open(cx, &body, Arc::new(Blobs::default()));
    v.update(|w, c| {
        if panel == EVIDENCE {
            w.press("left", c);
        }
        w.render_frame(c);
        let top = w.find(panel).bounds().top();
        let mat = w.find(("description-image", 0usize)).bounds();
        w.scroll(
            panel,
            ScrollDelta::Pixels(point(px(0.), top - mat.top() - px(90.))),
            c,
        );
    });
    settle(v);
    (app, v)
}

#[gpui_kit::test]
fn panel_reading_top_edge_click_stays_on_the_picture_until_release(cx: &mut TestAppContext) {
    for panel in [DESCRIPTION, EVIDENCE] {
        let (app, v) = clipped_mat(cx, panel, "example.org");
        let image = ("description-image", 0usize);
        let (at, before) = v.update(|w, _| {
            let clip = w.find(panel).bounds();
            let mat = w.find(image).bounds();
            assert!(mat.top() < clip.top());
            (point(mat.center().x, clip.top() + px(5.)), mat)
        });
        v.simulate_mouse_down(at, MouseButton::Left, Default::default());
        settle(v);
        v.update(|w, _| {
            assert_eq!(w.find(image).focused(), Some(true));
            assert_eq!(w.find(image).bounds(), before, "{panel}");
        });
        v.simulate_mouse_up(at, MouseButton::Left, Default::default());
        settle(v);
        v.update(|w, c| {
            assert!(app.read(c).media.viewer_focus.is_focused(w));
            w.press("escape", c);
            w.render_frame(c);
            assert_eq!(w.find(image).focused(), Some(true));
            assert!(w.find(image).bounds().top() >= w.find(panel).bounds().top());
        });
    }
}

#[gpui_kit::test]
fn panel_reading_mouse_load_keeps_the_disclosed_picture_in_place(cx: &mut TestAppContext) {
    for panel in [EVIDENCE, DESCRIPTION] {
        let (app, v) = clipped_mat(cx, panel, "images.example.org");
        let image = ("description-image", 0usize);
        let before = v.update(|w, c| {
            let before = w.find(image).bounds();
            assert!(before.top() < w.find(panel).bounds().top());
            w.click(("description-action", 0usize), c);
            before
        });
        settle(v);
        v.update(|w, c| {
            assert!(matches!(
                app.read(c).media.image_state(0),
                Some(ImageState::Ready(_))
            ));
            assert_eq!(w.find(image).focused(), Some(true));
            assert_eq!(w.find(image).bounds(), before, "{panel}");
        });
    }
}

#[gpui_kit::test]
fn panel_reading_source_reveals_once_and_wheel_hidden_pictures_are_inert(cx: &mut TestAppContext) {
    let body = "![Lake](https://example.org/lake)\n\n".repeat(14);
    let (app, v) = open(cx, &body, Arc::new(Blobs::default()));
    v.update(|w, c| {
        w.press("end", c);
        w.press("left", c);
        w.click(("evidence-source", 0usize), c);
    });
    settle(v);
    v.update(|w, c| {
        revealed(w, 0);
        w.scroll(
            DESCRIPTION,
            ScrollDelta::Pixels(point(px(0.), px(-1800.))),
            c,
        );
    });
    settle(v);
    v.update(|w, c| {
        let image = ("description-image", 0usize);
        assert!(!w.find(image).visible());
        w.press("enter", c);
        assert!(app.read(c).media.viewer.is_none());
        assert!(!w.find(image).visible());
    });
}

#[gpui_kit::test]
fn panel_reading_follows_a_picture_link_through_reflow(cx: &mut TestAppContext) {
    follow_link(cx, "example.org");
}

#[gpui_kit::test]
fn panel_reading_follows_a_load_link_through_reflow_without_consent(cx: &mut TestAppContext) {
    follow_link(cx, "images.example.org");
}

fn follow_link(cx: &mut TestAppContext, host: &str) {
    let body = format!(
        "{}![Map](https://{host}/map)",
        "![Lake](https://example.org/lake)\n\n".repeat(18)
    );
    let target = ("description-item", 18usize);
    let holds = cx.update(crate::media::hold_decode_slots);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, c| w.press("left", c));
    settle(v);
    v.update(|w, c| {
        w.press("end", c);
        w.click(("evidence-source", 18usize), c);
    });
    settle(v);
    let check = |w: &Window| {
        let item = w.find(target);
        assert_eq!(item.focused(), Some(true));
        let ring = item.bounds().dilate(px(3.));
        assert_eq!(w.find(DESCRIPTION).bounds().intersect(&ring), ring);
    };
    v.update(|w, _| {
        check(w);
        assert!(!w.last_input_was_keyboard());
        assert_eq!(
            w.find(("description-image", 17usize)).bounds().size.height,
            px(88.)
        );
    });
    drop(holds);
    settle(v);
    v.update(|w, c| {
        let grown = (12..18usize)
            .filter(|&i| w.find(("description-image", i)).bounds().size.height > px(88.))
            .count();
        assert!(grown >= 2, "{grown} preceding pictures grew");
        check(w);
        let a = app.read(c);
        if host == "example.org" {
            assert!(matches!(
                a.media.image_state(18),
                Some(ImageState::Ready(_))
            ));
        } else {
            let map = a.media.description.as_ref().unwrap().image(18).unwrap();
            assert!(w.find(("description-action", 18usize)).visible());
            assert!(!blobs.images.lock().unwrap().contains(&map.picture.source));
        }
    });
    let holds = v.update(|w, c| {
        let holds = crate::media::hold_decode_slots(c);
        let delta = w.find(DESCRIPTION).bounds().center().y
            - w.find(("description-image", 7usize)).bounds().center().y;
        w.scroll(DESCRIPTION, ScrollDelta::Pixels(point(px(0.), delta)), c);
        holds
    });
    settle(v);
    let top = |w: &Window| w.find(("description-image", 0usize)).bounds().top();
    let away = v.update(|w, _| {
        assert!(!w.find(target).visible());
        assert_eq!(
            w.find(("description-image", 7usize)).bounds().size.height,
            px(88.)
        );
        top(w)
    });
    drop(holds);
    settle(v);
    v.update(|w, _| {
        assert!(w.find(("description-image", 7usize)).bounds().size.height > px(88.));
        assert_eq!(top(w), away);
        assert!(!w.find(target).visible());
    });
}

#[gpui_kit::test]
fn panel_reading_unsized_pictures_grow_above_wheel_hidden_focus(cx: &mut TestAppContext) {
    for stop in ["video", "load", "picture"] {
        let video = "https://github.com/user-attachments/assets/demo.mp4";
        let last = if stop == "video" {
            video
        } else {
            "![Map](https://images.example.org/map)"
        };
        let body = format!(
            "{}{last}",
            "![Lake](https://example.org/lake)\n\n".repeat(18)
        );
        let target = if stop == "video" {
            ("video-open", body.find(video).unwrap())
        } else {
            ("description-item", 18usize)
        };
        let holds = cx.update(crate::media::hold_decode_slots);
        let (app, v) = open(cx, &body, Arc::new(Blobs::default()));
        v.update(|w, c| {
            w.hover(DESCRIPTION, c);
            for _ in 0..5 {
                w.press("tab", c);
            }
            if stop == "picture" {
                w.press("enter", c);
            }
        });
        drop(holds);
        settle(v);
        let holds = v.update(|_, c| crate::media::hold_decode_slots(c));
        let above = ("description-image", 7usize);
        let (position, delta) = v.update(|w, c| {
            let clip = w.find(DESCRIPTION).bounds();
            assert_eq!(w.find(target).focused(), Some(true), "{stop}");
            assert!(
                w.find(target).visible(),
                "{stop}: {:?} in {clip:?}",
                w.find(target).bounds()
            );
            assert_eq!(w.find(above).bounds().size.height, px(88.));
            if stop == "picture" {
                assert!(matches!(
                    app.read(c).media.image_state(18),
                    Some(ImageState::Ready(_))
                ));
            }
            (
                clip.center(),
                clip.center().y - w.find(above).bounds().center().y,
            )
        });
        // The scroll helper moves the pointer first, unlike a stationary wheel.
        v.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), delta)),
            ..Default::default()
        });
        settle(v);
        let offset = |w: &Window| w.find(("description-image", 0usize)).bounds().top();
        let away = v.update(|w, _| {
            assert!(w.last_input_was_keyboard());
            assert!(w.find(above).visible());
            assert!(!w.find(target).visible());
            offset(w)
        });
        drop(holds);
        settle(v);
        v.update(|w, _| {
            assert!(w.find(above).bounds().size.height > px(88.));
            assert_eq!(offset(w), away, "{stop}");
            assert_eq!(w.find(target).focused(), Some(true));
            assert!(!w.find(target).visible());
        });
        v.simulate_resize(size(px(900.), px(580.)));
        settle(v);
        v.update(|w, _| assert!(w.find(target).visible(), "{stop}"));
    }
}
