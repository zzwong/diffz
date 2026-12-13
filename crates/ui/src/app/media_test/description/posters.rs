mod demand;
mod player;
use super::*;
use crate::{
    commands::Command,
    media::{OpenedReviews, RETAINED_BYTES},
};
use geometry::{down, up};
use gpui_kit::{InputEvent, MouseButton, Role, ScrollEvent, test::TestQueryExt};

const URL: &str = "https://github.com/user-attachments/assets/clip.mp4";
const PANEL: &str = "overview-scroll-description";
const LOAD: (&str, usize) = ("video-load", 0);
const OPEN: (&str, usize) = ("video-open", 0);

fn decoder() -> Arc<Blobs> {
    Arc::new(Blobs {
        with_decoder: true,
        ..Default::default()
    })
}

fn prompt(w: &Window, at: usize) {
    let host = w.find(("video-host", at));
    let label = host.label().unwrap();
    for name in [
        "github.com",
        "user-images.githubusercontent.com",
        "private-user-images.githubusercontent.com",
    ] {
        assert!(label.contains(name));
    }
    let viewport = w.find(PANEL).bounds();
    let card = w.find(("video-card", at)).bounds();
    assert_eq!(viewport.intersect(&card), card);
    assert_eq!(card.intersect(&host.bounds()), host.bounds());
    for id in ["video-load", "video-open"] {
        let button = w.find((id, at));
        assert_eq!(button.role(), Some(Role::Button));
        let ring = button.bounds().dilate(px(3.));
        assert_eq!(card.intersect(&ring), ring);
    }
}

fn first_load(w: &mut Window, cx: &mut gpui_kit::App) {
    cx.set_global(OpenedReviews::default());
    for _ in 0..5 {
        w.press("tab", cx);
    }
    assert_eq!(w.find(LOAD).focused(), Some(true));
    prompt(w, 0);
}

#[gpui_kit::test]
fn quit_stops_queued_poster_discovery_on_open_and_identical_refresh(cx: &mut TestAppContext) {
    use smol::{block_on, future::poll_once};

    let held = cx.update(crate::media::hold_decode_slots);
    let blobs = decoder();
    let (app, v) = open(cx, URL, blobs.clone());
    refresh_pr(v, &app, &blobs, review(URL).snapshot);
    assert_eq!(*blobs.projected_videos.lock().unwrap(), [0, 0]);
    assert_eq!(*blobs.discoveries.lock().unwrap(), 0);
    assert!(v.update(|_, cx| app.read(cx).loading));

    // Neither projection may start a probe as shutdown frees the slots.
    let mut drain = Box::pin(v.update(|_, cx| crate::media::MediaView::drain(cx)));
    assert!(block_on(poll_once(&mut drain)).is_none());
    drop(held);
    v.run_until_parked();
    assert_eq!(block_on(poll_once(&mut drain)), Some(()));
    v.run_until_parked();
    assert!(!v.update(|_, cx| app.read(cx).loading));
    assert_eq!(*blobs.discoveries.lock().unwrap(), 0);
    assert!(blobs.videos.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn posters_require_fresh_approval_and_retire_on_identical_refresh(cx: &mut TestAppContext) {
    let blobs = decoder();
    let body = format!("{URL}\n\n{URL}");
    let second = URL.len() + 2;
    let (app, v) = open(cx, &body, blobs.clone());
    assert_eq!(*blobs.projected_videos.lock().unwrap(), [0, second]);
    v.update(|w, cx| {
        first_load(w, cx);
        w.press("tab", cx);
        assert_eq!(w.find(OPEN).focused(), Some(true));
        w.press("shift-tab", cx);
        for held in [false, true, true] {
            down(w, cx, "space", held);
        }
        assert!(blobs.videos.lock().unwrap().is_empty());
        up(w, cx, "space");
    });
    settle(v);
    let image = v.update(|w, cx| {
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
        assert_eq!(w.find(OPEN).focused(), Some(true));
        assert_eq!(w.find(("video-duration", 0usize)).label(), Some("0.25 s"));
        assert!(w.find(("video-poster", 0usize)).visible());
        let media = &app.read(cx).media;
        let key = ImageKey::Video(media.description_epoch, 0);
        let Some(ImageState::Poster(p)) = media.store.as_ref().unwrap().state(&key) else {
            panic!()
        };
        let image = p.image.clone();
        assert!(w.has_image_atlas_entry(&image));
        down(w, cx, "space", true);
        up(w, cx, "space");
        assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
        w.press("tab", cx);
        prompt(w, second);
        w.click(("video-load", second), cx);
        image
    });
    settle(v);
    v.update(|w, cx| {
        assert_eq!(*blobs.videos.lock().unwrap(), [0, second]);
        assert!(w.find(("video-poster", second)).visible());
        assert!(w.try_find(("video-duration", second)).is_none());
        assert!(w.try_find(("video-view", second)).is_none());
        assert!(w.try_find_by_label("Play").is_none());
        assert_eq!(w.find(("video-open", second)).focused(), Some(true));
        let media = &app.read(cx).media;
        let d = media.description.as_ref().unwrap();
        assert!(d.pictures.as_ref().unwrap().is_empty());
        let mat = media
            .store
            .as_ref()
            .unwrap()
            .poster(media.description_epoch, &d.posters().last().unwrap().prompt);
        assert!(matches!(
            mat,
            crate::design::PosterMat::Ready { duration: None, .. }
        ));
    });
    // Repaint and dispatch must not enter the discovery path again.
    assert_eq!(*blobs.projected_videos.lock().unwrap(), [0, second]);
    refresh_pr(v, &app, &blobs, review(&body).snapshot);
    settle(v);
    assert_eq!(
        *blobs.projected_videos.lock().unwrap(),
        [0, second, 0, second]
    );
    assert_eq!(*blobs.discoveries.lock().unwrap(), 1);
    v.update(|w, cx| {
        assert!(!w.has_image_atlas_entry(&image));
        assert!(app.read(cx).context_selector.is_focused(w));
        first_load(w, cx);
        assert_eq!(*blobs.videos.lock().unwrap(), [0, second]);
    });
}

#[gpui_kit::test]
fn posters_never_retry_or_change_the_browser_target_on_failure(cx: &mut TestAppContext) {
    for (limit, expected, reads) in [(RETAINED_BYTES, "supported", 1), (1024, "memory", 0)] {
        let blobs = decoder();
        let (_, v) = open_review(
            cx,
            review(&URL.replace("clip", "unsupported")),
            blobs.clone(),
            limit,
        );
        v.update(|w, cx| {
            first_load(w, cx);
            w.click(LOAD, cx);
        });
        settle(v);
        v.update(|w, cx| {
            assert!(
                w.find(("video-error", 0usize))
                    .label()
                    .unwrap()
                    .contains(expected)
            );
            w.click(OPEN, cx);
            assert_eq!(
                *cx.global::<OpenedReviews>().0.borrow(),
                ["https://github.com/owner/repo/pull/1"]
            );
        });
        settle(v);
        assert_eq!(blobs.videos.lock().unwrap().len(), reads);
    }
}

fn scroll_during_press(cx: &mut TestAppContext, button: (&'static str, usize), pointer: bool) {
    let blobs = decoder();
    let (_, v) = open(
        cx,
        &format!("{URL}\n\n{}", "More.\n\n".repeat(50)),
        blobs.clone(),
    );
    let at = v.update(|w, cx| {
        first_load(w, cx);
        if button == OPEN {
            w.press("tab", cx);
        }
        w.find(button).bounds().center()
    });
    let press = |v: &mut VisualTestContext| {
        if pointer {
            v.simulate_mouse_down(at, MouseButton::Left, Default::default());
        } else {
            v.update(|w, cx| down(w, cx, "enter", false));
        }
    };
    let release = |v: &mut VisualTestContext| {
        if pointer {
            v.simulate_mouse_up(at, MouseButton::Left, Default::default());
        } else {
            v.update(|w, cx| {
                down(w, cx, "enter", true);
                up(w, cx, "enter");
            });
        }
        settle(v);
    };
    // Also cover a wheel tick and a page key clamped at the top.
    for (ticks, paint) in [
        (&[-700., 700.][..], false),
        (&[-700., 700.], true),
        (&[700.], true),
        (&[], false),
    ] {
        press(v);
        v.update(|w, cx| {
            if ticks.is_empty() {
                w.press("home", cx);
            }
            for &dy in ticks {
                // Dispatch directly: the test scroll helper paints between ticks.
                w.dispatch_event(
                    ScrollEvent {
                        position: at,
                        delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                        ..Default::default()
                    }
                    .to_platform_input(),
                    cx,
                );
                if paint {
                    w.render_frame(cx);
                    assert_eq!(w.find(button).visible(), dy > 0.);
                }
            }
        });
        settle(v);
        v.update(|w, _| assert_eq!(w.find(button).bounds().center(), at));
        release(v);
        assert!(blobs.videos.lock().unwrap().is_empty());
        v.update(|_, cx| assert!(cx.global::<OpenedReviews>().0.borrow().is_empty()));
    }
    press(v);
    release(v);
    assert_eq!(
        blobs.videos.lock().unwrap().len(),
        usize::from(button == LOAD)
    );
    v.update(|_, cx| {
        assert_eq!(
            cx.global::<OpenedReviews>().0.borrow().len(),
            usize::from(button == OPEN)
        );
    });
}

#[gpui_kit::test]
fn scroll_cancels_poster_load_key(cx: &mut TestAppContext) {
    scroll_during_press(cx, LOAD, false);
}

#[gpui_kit::test]
fn scroll_cancels_poster_load_click(cx: &mut TestAppContext) {
    scroll_during_press(cx, LOAD, true);
}

#[gpui_kit::test]
fn scroll_cancels_poster_open_key(cx: &mut TestAppContext) {
    scroll_during_press(cx, OPEN, false);
}

#[gpui_kit::test]
fn scroll_cancels_poster_open_click(cx: &mut TestAppContext) {
    scroll_during_press(cx, OPEN, true);
}

#[gpui_kit::test]
fn poster_presses_do_not_survive_scroll_resize_deactivation_or_dialog(cx: &mut TestAppContext) {
    let blobs = decoder();
    let (app, v) = open(
        cx,
        &format!("{URL}\n\n{}", "More.\n\n".repeat(40)),
        blobs.clone(),
    );
    v.update(first_load);
    v.update(|w, cx| {
        for (a, b) in [("enter", "space"), ("space", "enter")] {
            down(w, cx, a, false);
            down(w, cx, b, false);
            up(w, cx, b);
            up(w, cx, a);
            assert_eq!(w.find(LOAD).focused(), Some(true));
        }
    });
    for button in [LOAD, OPEN] {
        for change in 0..5 {
            let center = v.update(|w, cx| {
                assert_eq!(w.find(button).focused(), Some(true));
                down(w, cx, "enter", false);
                w.find(button).bounds().center()
            });
            v.simulate_mouse_down(center, MouseButton::Left, Default::default());
            match change {
                0 => {
                    for dy in [-12., 12.] {
                        v.update(|w, cx| {
                            w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(dy))), cx)
                        });
                        settle(v);
                    }
                }
                1 => {
                    for width in [940., 900.] {
                        v.simulate_resize(size(px(width), px(620.)));
                        settle(v);
                    }
                }
                2 => {
                    v.deactivate_window();
                    settle(v);
                    v.update(|w, _| w.activate_window());
                }
                3 => {
                    v.simulate_visibility_change(gpui_kit::WindowVisibility::Hidden);
                    v.simulate_visibility_change(gpui_kit::WindowVisibility::Visible);
                }
                _ => v.update(|w, cx| {
                    app.update(cx, |a, cx| a.command(Command::Palette, w, cx));
                    w.render_frame(cx);
                    w.press("escape", cx);
                }),
            }
            settle(v);
            v.simulate_mouse_up(center, MouseButton::Left, Default::default());
            v.update(|w, cx| {
                down(w, cx, "enter", true);
                up(w, cx, "enter");
                assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
                assert!(blobs.videos.lock().unwrap().is_empty());
            });
        }
        v.update(|w, cx| w.press("tab", cx));
    }
    v.update(|w, cx| {
        w.press("shift-tab", cx);
        w.press("shift-tab", cx);
        assert_eq!(w.find(LOAD).focused(), Some(true));
        w.press("end", cx);
        assert!(!w.find(LOAD).visible());
        w.press("enter", cx);
        prompt(w, 0);
        assert!(blobs.videos.lock().unwrap().is_empty());
        assert_eq!(w.find(LOAD).focused(), Some(true));
        assert_eq!(
            app.read(cx)
                .media
                .description
                .as_ref()
                .unwrap()
                .visible_videos
                .len(),
            1
        );
        w.press("enter", cx);
        assert_eq!(w.find(OPEN).focused(), Some(true));
    });
    settle(v);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn evicted_video_needs_a_new_load_after_memory_returns_and_the_card_reappears(
    cx: &mut TestAppContext,
) {
    let blobs = decoder();
    let (app, v) = open(
        cx,
        &format!("{URL}\n\n{}", "More.\n\n".repeat(40)),
        blobs.clone(),
    );
    v.update(|w, cx| {
        first_load(w, cx);
        w.press("enter", cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(w.find(("video-poster", 0usize)).visible());
        app.update(cx, |app, cx| {
            let store = app.media.store.as_mut().unwrap();
            // Reclaim the clip. The renderer still owns the bordered texture.
            assert!(
                store.reserve_playback(RETAINED_BYTES - crate::design::texture_bytes(640, 360))
            );
            assert_eq!(store.live(), 0);
            cx.notify();
        });
    });
    settle(v);
    v.update(|w, cx| {
        prompt(w, 0);
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-4000.))), cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(!w.find(LOAD).visible());
        app.update(cx, |app, cx| {
            assert!(app.media.store.as_mut().unwrap().reserve_playback(0));
            cx.notify();
        });
    });
    settle(v);
    v.update(|w, cx| w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(4000.))), cx));
    settle(v);
    v.update(|w, cx| {
        prompt(w, 0);
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
        w.click(LOAD, cx);
    });
    settle(v);
    v.update(|w, _| assert!(w.find(("video-poster", 0usize)).visible()));
    assert_eq!(*blobs.videos.lock().unwrap(), [0, 0]);
}

#[gpui_kit::test]
fn device_refusal_is_local_to_one_poster_and_never_retries(cx: &mut TestAppContext) {
    let blobs = decoder();
    let (app, v) = open(cx, &format!("{URL}\n\n{URL}"), blobs.clone());
    v.update(|w, cx| {
        first_load(w, cx);
        cx.set_global(crate::design::RejectPaint(Default::default()));
        w.press("enter", cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(
            w.find(("video-error", 0usize))
                .label()
                .unwrap()
                .contains("device")
        );
        assert_eq!(app.read(cx).media.live(), 0);
        assert_eq!(
            cx.global::<crate::design::RejectPaint>().0.borrow().len(),
            1
        );
        cx.remove_global::<crate::design::RejectPaint>();
        w.press("tab", cx);
        w.press("enter", cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(w.find(("video-poster", URL.len() + 2)).visible());
        assert_eq!(app.read(cx).media.live(), 1);
        assert_eq!(*blobs.videos.lock().unwrap(), [0, URL.len() + 2]);
    });
}

#[gpui_kit::test]
fn a_poster_waiting_for_a_shared_permit_finishes_in_another_panel(cx: &mut TestAppContext) {
    let blobs = decoder();
    let (app, v) = open(cx, URL, blobs.clone());
    let permits = v.update(|w, cx| {
        first_load(w, cx);
        let permits = crate::media::hold_decode_slots(cx);
        w.press("enter", cx);
        permits
    });
    settle(v);
    v.update(|w, cx| {
        assert_eq!(app.read(cx).media.store.as_ref().unwrap().in_flight(), 1);
        app.update(cx, |a, cx| a.choose_kind(ContextKind::Checks, w, cx));
    });
    drop(permits);
    settle(v);
    v.update(|w, cx| app.update(cx, |a, cx| a.choose_kind(ContextKind::Description, w, cx)));
    settle(v);
    v.update(|w, _| assert!(w.find(("video-poster", 0usize)).visible()));
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}
