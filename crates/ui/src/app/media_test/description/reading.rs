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
fn panel_reading_wheel_hidden_picture_opens_from_memory_on_first_press(cx: &mut TestAppContext) {
    let body = "![Lake](https://example.org/lake)\n\n".repeat(14);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, c| {
        w.press("end", c);
        w.press("left", c);
        w.press("left", c);
        w.click(("evidence-source", 0usize), c);
    });
    settle(v);
    let id = |v: &VisualTestContext| {
        app.read_with(v, |a, _| a.media.picture_preview(0).unwrap().image.id)
    };
    let original = id(v);
    for key in ["enter", "space"] {
        v.update(|w, c| {
            revealed(w, 0);
            w.scroll(
                DESCRIPTION,
                ScrollDelta::Pixels(point(px(0.), px(-1800.))),
                c,
            );
        });
        settle(v);
        let reads = blobs.images.lock().unwrap().len();
        v.update(|w, c| {
            let image = w.find(("description-image", 0usize));
            assert!(!image.visible());
            assert_eq!(image.focused(), Some(true));
            w.press(key, c);
            assert!(app.read(c).media.viewer_focus.is_focused(w));
        });
        settle(v);
        assert_eq!(id(v), original);
        v.update(|w, c| w.press("escape", c));
        settle(v);
        v.update(|w, _| revealed(w, 0));
        assert_eq!(id(v), original);
        assert_eq!(blobs.images.lock().unwrap().len(), reads);
    }
}

#[gpui_kit::test]
fn hidden_evidence_single_opens_once_from_memory_and_escape_reveals_it(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = format!(
        "![Sunset](https://example.org/sky)\n\n{}",
        "![Map](https://images.example.org/map)\n\n".repeat(8)
    );
    let (app, v) = open(cx, &body, blobs.clone());
    let image = ("description-image", 0usize);
    let original = v.update(|w, c| {
        w.press("left", c);
        w.press("left", c);
        for _ in 0..3 {
            w.press("tab", c);
        }
        app.read(c).media.picture_preview(0).unwrap().image.id
    });
    for key in ["enter", "space"] {
        v.update(|w, c| w.press("end", c));
        settle(v);
        v.update(|w, c| {
            assert_eq!(w.find(image).focused(), Some(true));
            assert!(!w.find(image).visible());
            w.press(key, c);
            assert!(app.read(c).media.viewer_focus.is_focused(w));
            assert_eq!(
                app.read(c).media.store.as_ref().unwrap().viewer_pair(),
                None
            );
        });
        settle(v);
        v.update(|w, c| w.press("escape", c));
        settle(v);
        v.update(|w, c| {
            let mat = w.find(image);
            assert_eq!(mat.focused(), Some(true));
            let ring = mat.bounds().dilate(px(3.));
            assert_eq!(w.find(EVIDENCE).bounds().intersect(&ring), ring);
            assert_eq!(
                app.read(c).media.picture_preview(0).unwrap().image.id,
                original
            );
        });
        assert_eq!(blobs.images.lock().unwrap().len(), 1);
        assert!(blobs.reads.lock().unwrap().is_empty());
    }
}

#[gpui_kit::test]
fn wheel_hidden_evidence_pair_still_requires_a_visible_opener(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = format!(
        "![Before](https://example.org/a)\n\n![After](https://example.org/b)\n\n{}",
        "![Map](https://images.example.org/map)\n\n".repeat(8)
    );
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, c| {
        w.press("left", c);
        w.press("left", c);
        for _ in 0..3 {
            w.press("tab", c);
        }
        assert_eq!(app.read(c).media.approved_pair(0), Some([0, 1]));
        w.press("end", c);
    });
    settle(v);
    let reads = blobs.images.lock().unwrap().len();
    v.update(|w, c| {
        let image = w.find(("description-image", 0usize));
        assert_eq!(image.focused(), Some(true));
        assert!(!image.visible());
        w.press("enter", c);
        assert!(app.read(c).media.viewer.is_none());
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), reads);
}

#[gpui_kit::test]
fn a_ready_picture_press_cannot_cross_panels_or_transfer_to_a_new_texture(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = "![Lake](https://example.org/lake)";
    let (app, v) = open(cx, body, blobs.clone());
    let image = ("description-image", 0usize);
    let (at, original) = v.update(|w, c| {
        first_picture(w, c);
        geometry::down(w, c, "enter", false);
        let id = app.read(c).media.picture_preview(0).unwrap().image.id;
        app.update(c, |a, c| {
            a.choose_kind(ContextKind::Evidence, w, c);
            a.choose_kind(ContextKind::Description, w, c);
        });
        first_picture(w, c);
        geometry::up(w, c, "enter");
        assert!(app.read(c).media.viewer.is_none());
        (w.find(image).bounds().center(), id)
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    v.simulate_mouse_down(at, MouseButton::Left, Default::default());
    refresh_pr(v, &app, &blobs, review(body).snapshot);
    settle(v);
    v.simulate_mouse_up(at, MouseButton::Left, Default::default());
    v.update(|w, c| {
        assert_eq!(w.find(image).bounds().center(), at);
        assert!(app.read(c).media.viewer.is_none());
        let next = app.read(c).media.picture_preview(0).unwrap().image.id;
        assert_ne!(original, next);
        w.click(image, c);
        assert!(app.read(c).media.viewer_focus.is_focused(w));
        assert_eq!(app.read(c).media.picture_preview(0).unwrap().image.id, next);
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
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
    v.update(|w, c| {
        w.press("left", c);
        w.press("left", c);
    });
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
fn panel_reading_description_load_survives_pointer_motion(cx: &mut TestAppContext) {
    follow_tab(cx, DESCRIPTION, false, Pointer::Motion);
}

#[gpui_kit::test]
fn panel_reading_evidence_load_survives_pointer_motion(cx: &mut TestAppContext) {
    follow_tab(cx, EVIDENCE, false, Pointer::Motion);
}

#[gpui_kit::test]
fn panel_reading_description_picture_survives_pointer_motion(cx: &mut TestAppContext) {
    follow_tab(cx, DESCRIPTION, true, Pointer::Motion);
}

#[gpui_kit::test]
fn panel_reading_evidence_picture_survives_pointer_motion(cx: &mut TestAppContext) {
    follow_tab(cx, EVIDENCE, true, Pointer::Motion);
}

#[gpui_kit::test]
fn panel_reading_press_or_wheel_stops_following_a_still_visible_picture(cx: &mut TestAppContext) {
    for panel in [DESCRIPTION, EVIDENCE] {
        follow_tab(cx, panel, true, Pointer::Press);
        follow_tab(cx, panel, true, Pointer::Wheel);
    }
}

enum Pointer {
    Motion,
    Press,
    Wheel,
}

fn follow_tab(cx: &mut TestAppContext, panel: &'static str, ready: bool, input: Pointer) {
    let stop = if ready { Stop::Picture } else { Stop::Load };
    follow_growth(cx, panel, stop, input, false);
}

#[gpui_kit::test]
fn resize_follows_video_through_late_growth(cx: &mut TestAppContext) {
    follow_growth(cx, DESCRIPTION, Stop::Video, Pointer::Motion, true);
}

#[gpui_kit::test]
fn resize_follows_load_through_late_growth(cx: &mut TestAppContext) {
    follow_growth(cx, DESCRIPTION, Stop::Load, Pointer::Motion, true);
}

#[gpui_kit::test]
fn resize_follows_picture_through_late_growth(cx: &mut TestAppContext) {
    follow_growth(cx, DESCRIPTION, Stop::Picture, Pointer::Motion, true);
}

#[gpui_kit::test]
fn evidence_resize_follows_keyboard_focus_until_new_input(cx: &mut TestAppContext) {
    for stop in [Stop::Load, Stop::Picture] {
        follow_growth(cx, EVIDENCE, stop, Pointer::Motion, true);
    }
    for input in [Pointer::Wheel, Pointer::Press] {
        follow_growth(cx, EVIDENCE, Stop::Picture, input, true);
    }
}

#[derive(PartialEq)]
enum Stop {
    Video,
    Picture,
    Load,
}

fn follow_growth(
    cx: &mut TestAppContext,
    panel: &'static str,
    stop: Stop,
    input: Pointer,
    resize: bool,
) {
    let ready = stop == Stop::Picture;
    let last = match stop {
        Stop::Video => "https://github.com/user-attachments/assets/demo.mp4",
        Stop::Picture => "![Map](https://example.org/map)",
        Stop::Load => "![Map](https://images.example.org/map)",
    };
    let body = format!(
        "{}{last}\n\n{}",
        "![Lake](https://example.org/lake)\n\n".repeat(18),
        "![Later](https://images.example.org/later)\n\n".repeat(6)
    );
    let target = if stop == Stop::Video {
        ("video-open", body.find(last).unwrap())
    } else {
        ("description-item", 18usize)
    };
    let mut holds = cx.update(crate::media::hold_decode_slots);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &body, blobs.clone());
    if panel == EVIDENCE {
        v.update(|w, c| {
            w.press("left", c);
            w.press("left", c);
        });
        settle(v);
    }
    if ready {
        // Decode only Map before tabbing past the pending pictures above it.
        v.update(|w, c| {
            let delta = w.find(panel).bounds().top() - w.find(target).bounds().top();
            w.scroll(panel, ScrollDelta::Pixels(point(px(0.), delta)), c);
        });
        settle(v);
        drop(holds);
        settle(v);
        holds = v.update(|w, c| {
            assert!(matches!(
                app.read(c).media.image_state(18),
                Some(ImageState::Ready(_))
            ));
            w.press("home", c);
            crate::media::hold_decode_slots(c)
        });
    }
    let check = |w: &Window| {
        let clip = w.find(panel).bounds();
        let ring = w.find(target).bounds().dilate(px(3.));
        assert_eq!(clip.intersect(&ring), ring);
        if stop == Stop::Video {
            let card = w.find(("video-card", target.1)).bounds();
            assert_eq!(clip.intersect(&card), card);
        }
        if stop == Stop::Load {
            for id in ["description-host", "description-action"] {
                let bounds = w.find((id, 18usize)).bounds().dilate(px(3.));
                assert_eq!(clip.intersect(&bounds), bounds);
            }
        }
    };
    let (focus, position) = v.update(|w, c| {
        w.hover(panel, c);
        for _ in 0..24 {
            w.press("tab", c);
            if w.find(target).focused() == Some(true) {
                break;
            }
        }
        assert_eq!(w.find(target).focused(), Some(true));
        check(w);
        assert_eq!(
            w.find(("description-image", 17usize)).bounds().size.height,
            px(88.)
        );
        (
            w.focused(c).unwrap(),
            w.mouse_position() + point(px(2.), px(0.)),
        )
    });
    if resize {
        v.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(4000.))),
            ..Default::default()
        });
        settle(v);
        let above = ("description-image", 17usize);
        v.update(|w, _| {
            assert!(!w.find(target).visible());
            assert!(!w.find(above).visible());
        });
        v.simulate_resize(size(px(1360.), px(900.)));
        settle(v);
        v.update(|w, _| {
            check(w);
            assert!(w.find(above).visible());
            assert_eq!(w.find(above).bounds().size.height, px(88.));
        });
    }
    let center = v.update(|w, _| w.find(target).bounds().center());
    match input {
        Pointer::Motion => v.simulate_mouse_move(position, None, Default::default()),
        Pointer::Press => v.simulate_mouse_down(center, MouseButton::Left, Default::default()),
        Pointer::Wheel => v.simulate_event(ScrollEvent {
            position: center,
            delta: ScrollDelta::Pixels(point(px(0.), px(4.))),
            ..Default::default()
        }),
    }
    settle(v);
    let top = |w: &Window| w.find(("description-image", 0usize)).bounds().top();
    let before = v.update(|w, _| {
        assert_eq!(w.last_input_was_keyboard(), matches!(input, Pointer::Wheel));
        check(w);
        top(w)
    });
    drop(holds);
    settle(v);
    v.update(|w, c| {
        let grown = (12..18usize)
            .filter(|&i| w.find(("description-image", i)).bounds().size.height > px(88.))
            .count();
        assert!(grown >= 2, "{grown} preceding pictures grew");
        assert!(focus.is_focused(w));
        if resize {
            assert!(w.find(("description-image", 17usize)).bounds().size.height > px(88.));
        }
        if stop != Stop::Video {
            let map = app
                .read(c)
                .media
                .description
                .as_ref()
                .unwrap()
                .image(18)
                .unwrap();
            assert_eq!(
                blobs.images.lock().unwrap().contains(&map.picture.source),
                ready
            );
        }
        if matches!(input, Pointer::Motion) {
            check(w);
        } else {
            assert_eq!(top(w), before, "{panel}");
        }
    });
    if matches!(input, Pointer::Press) {
        v.simulate_mouse_up(center, MouseButton::Left, Default::default());
    }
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
