use super::*;
use gpui_kit::WindowVisibility;
use std::sync::mpsc;

#[derive(Clone, Copy)]
enum Away {
    Inactive,
    Hidden,
    Menu,
    Dialog,
    Scroll,
    Panel,
}
use Away::*;
const CHANGES: [Away; 6] = [Inactive, Hidden, Menu, Dialog, Scroll, Panel];

fn leave(change: Away, app: &Entity<Workbench>, v: &mut VisualTestContext) {
    match change {
        Inactive => v.deactivate_window(),
        Hidden => v.simulate_visibility_change(WindowVisibility::Hidden),
        Menu => v.update(|w, cx| app.update(cx, |a, cx| a.toggle_context_menu(w, cx))),
        Dialog => v.update(|w, cx| app.update(cx, |a, cx| a.command(Command::Palette, w, cx))),
        Scroll => {
            v.update(|w, cx| w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-4000.))), cx))
        }
        Panel => {
            v.update(|w, cx| app.update(cx, |a, cx| a.choose_kind(ContextKind::Checks, w, cx)))
        }
    }
    settle(v);
    v.update(|_, cx| {
        assert_eq!(
            app.read(cx)
                .media
                .store
                .as_ref()
                .unwrap()
                .has_suspended_media(),
            matches!(change, Inactive | Hidden | Menu | Dialog)
        );
        assert!(
            app.read(cx)
                .media
                .description
                .as_ref()
                .unwrap()
                .visible_videos
                .is_empty()
        )
    });
}

fn return_to_poster(
    change: Away,
    app: &Entity<Workbench>,
    v: &mut VisualTestContext,
    blobs: &Blobs,
) {
    v.update(|_, cx| {
        let media = &app.read(cx).media;
        let store = media.store.as_ref().unwrap();
        assert_eq!(store.in_flight(), 0);
        assert!(matches!(
            store.state(&ImageKey::Video(media.description_epoch, 0)),
            Some(ImageState::Poster(_))
        ));
    });
    match change {
        Inactive => v.update(|w, _| w.activate_window()),
        Hidden => v.simulate_visibility_change(WindowVisibility::Visible),
        Menu | Dialog => v.update(|w, cx| w.press("escape", cx)),
        Scroll => {
            v.update(|w, cx| w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(4000.))), cx))
        }
        Panel => {
            v.update(|w, cx| app.update(cx, |a, cx| a.choose_kind(ContextKind::Description, w, cx)))
        }
    }
    settle(v);
    v.update(|w, cx| {
        assert!(w.find(("video-poster", 0usize)).visible());
        assert!(
            !app.read(cx)
                .media
                .store
                .as_ref()
                .unwrap()
                .has_suspended_media()
        );
    });
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

fn body() -> String {
    format!("{URL}\n\n{}", "More.\n\n".repeat(40))
}

#[gpui_kit::test]
fn queued_approval_finishes_once_away_from_the_card(cx: &mut TestAppContext) {
    for change in CHANGES {
        let blobs = decoder();
        let (app, v) = open(cx, &body(), blobs.clone());
        let holds = v.update(|_, cx| crate::media::hold_decode_slots(cx));
        click_load(v);
        v.update(|w, cx| {
            assert_eq!(app.read(cx).media.store.as_ref().unwrap().in_flight(), 2);
            prompt(w, 0);
            w.click(LOAD, cx);
        });
        settle(v);
        leave(change, &app, v);
        assert!(blobs.videos.lock().unwrap().is_empty());
        drop(holds);
        v.run_until_parked();
        return_to_poster(change, &app, v, &blobs);
    }
}

// A synchronous reader cannot block the deterministic GPUI executor. Run the
// approved job on a separate thread and stop inside the service, before decode.
fn stalled(
    app: &Entity<Workbench>,
    v: &mut VisualTestContext,
    blobs: Arc<Blobs>,
) -> (
    Cancellation,
    impl FnOnce() -> (crate::media::Job, crate::media::Outcome) + use<>,
) {
    let (started, entered) = mpsc::channel();
    let (resume, release) = mpsc::channel();
    *blobs.video_gate.lock().unwrap() = Some(VideoGate { started, release });
    let (snapshot, job, load) = v.update(|w, cx| {
        prompt(w, 0);
        app.update(cx, |a, cx| {
            let media = &mut a.media;
            let prompt = media
                .description
                .as_ref()
                .unwrap()
                .posters()
                .next()
                .unwrap()
                .prompt
                .clone();
            let store = media.store.as_mut().unwrap();
            let job = store
                .approve_video(media.description_epoch, &prompt.source, prompt.clone())
                .pop()
                .unwrap();
            cx.notify();
            (
                a.active.as_ref().unwrap().snapshot.clone(),
                job.clone(),
                store.take_video(&job.key).unwrap(),
            )
        })
    });
    let worker = std::thread::spawn(move || {
        let result = load.run(&*blobs, &snapshot, &job);
        (job, result)
    });
    let token = entered
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    settle(v);
    (token, move || {
        resume.send(()).unwrap();
        worker.join().unwrap()
    })
}

fn publish(
    app: &Entity<Workbench>,
    v: &mut VisualTestContext,
    (job, outcome): (crate::media::Job, crate::media::Outcome),
) {
    v.update(|_, cx| {
        app.update(cx, |a, cx| {
            if let Some(store) = &mut a.media.store {
                assert!(store.finish(job.generation, &job.key, outcome).is_empty());
            }
            cx.notify();
        })
    });
}

#[gpui_kit::test]
fn running_approval_finishes_once_away_from_the_card(cx: &mut TestAppContext) {
    for change in CHANGES {
        let blobs = decoder();
        let (app, v) = open(cx, &body(), blobs.clone());
        let (cancel, finish) = stalled(&app, v, blobs.clone());
        leave(change, &app, v);
        publish(&app, v, finish());
        assert!(!cancel.cancelled());
        return_to_poster(change, &app, v, &blobs);
    }
}

#[gpui_kit::test]
fn refresh_replacement_and_close_cancel_running_posters(cx: &mut TestAppContext) {
    for action in ["refresh", "replace", "close"] {
        let blobs = decoder();
        let (app, v) = open(cx, URL, blobs.clone());
        let (cancel, finish) = stalled(&app, v, blobs.clone());
        match action {
            "refresh" => refresh_pr(v, &app, &blobs, review(URL).snapshot),
            "replace" => {
                v.update(|_, cx| app.update(cx, |a, cx| a.install(review(URL), vec![], cx)))
            }
            _ => assert!(v.simulate_close()),
        }
        assert!(cancel.cancelled(), "{action}");
        publish(&app, v, finish());
        if action != "close" {
            settle(v);
            v.update(|_, cx| assert_eq!(app.read(cx).media.live(), 0));
        }
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
    }
}

#[gpui_kit::test]
fn quit_cancels_a_running_poster_and_waits_for_both_slots(cx: &mut TestAppContext) {
    use smol::{block_on, future::poll_once};
    let blobs = decoder();
    let (app, v) = open(cx, URL, blobs.clone());
    let (cancel, finish) = stalled(&app, v, blobs.clone());
    let [a, b] = v.update(|_, cx| crate::media::hold_decode_slots(cx));
    let mut drain = Box::pin(v.update(|_, cx| crate::media::MediaView::drain(cx)));
    cx.quit();
    assert!(cancel.cancelled());
    assert!(block_on(poll_once(&mut drain)).is_none());
    drop(a);
    assert!(block_on(poll_once(&mut drain)).is_none());
    assert!(matches!(finish().1, crate::media::Outcome::Cancelled));
    drop(b);
    assert_eq!(block_on(poll_once(&mut drain)), Some(()));
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn identical_refresh_discards_an_approval_queued_behind_the_pair(cx: &mut TestAppContext) {
    let blobs = decoder();
    let (app, v) = open(cx, URL, blobs.clone());
    let holds = v.update(|_, cx| crate::media::hold_decode_slots(cx));
    click_load(v);
    v.update(|w, cx| w.click(LOAD, cx));
    settle(v);
    refresh_pr(v, &app, &blobs, review(URL).snapshot);
    settle(v);
    v.update(|w, _| prompt(w, 0));
    drop(holds);
    settle(v);
    assert!(blobs.videos.lock().unwrap().is_empty());
    v.update(|w, cx| w.click(LOAD, cx));
    settle(v);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn pressure_restores_load_without_a_read(cx: &mut TestAppContext) {
    let blobs = decoder();
    let (app, v) = open(cx, &body(), blobs.clone());
    let reserve = |v: &mut VisualTestContext, bytes| {
        v.update(|_, cx| {
            app.update(cx, |a, cx| {
                assert!(a.media.store.as_mut().unwrap().reserve_playback(bytes));
                cx.notify();
            })
        });
        settle(v);
    };
    reserve(v, RETAINED_BYTES);
    for scroll in [true, false] {
        v.update(|w, cx| {
            prompt(w, 0);
            w.click(LOAD, cx);
        });
        settle(v);
        v.update(|w, _| {
            assert!(
                w.find(("video-error", 0usize))
                    .label()
                    .unwrap()
                    .contains("memory")
            )
        });
        if scroll {
            for dy in [-4000., 4000.] {
                v.update(|w, cx| w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(dy))), cx));
                settle(v);
            }
        } else {
            reserve(v, 0);
        }
        v.update(|w, _| prompt(w, 0));
        assert!(blobs.videos.lock().unwrap().is_empty());
    }
    v.update(|w, cx| w.click(LOAD, cx));
    settle(v);
    assert_eq!(*blobs.videos.lock().unwrap(), [0]);
}

#[gpui_kit::test]
fn only_one_refused_card_returns_to_load_when_one_transfer_fits(cx: &mut TestAppContext) {
    let blobs = decoder();
    let (app, v) = open(cx, &format!("{URL}\n\n{URL}"), blobs.clone());
    let second = URL.len() + 2;
    let reserve = |v: &mut VisualTestContext, bytes| {
        v.update(|_, cx| {
            app.update(cx, |a, cx| {
                assert!(a.media.store.as_mut().unwrap().reserve_playback(bytes));
                cx.notify();
            })
        });
        settle(v);
    };
    reserve(v, RETAINED_BYTES);
    for offset in [0, second] {
        v.update(|w, c| {
            prompt(w, offset);
            w.click(("video-load", offset), c);
        });
        settle(v);
        v.update(|w, _| assert!(w.find(("video-error", offset)).visible()));
    }
    reserve(v, RETAINED_BYTES - (26 << 20));
    v.deactivate_window();
    settle(v);
    v.update(|w, _| w.activate_window());
    settle(v);
    v.update(|w, c| {
        prompt(w, 0);
        assert!(w.find(("video-error", second)).visible());
        assert!(w.try_find(("video-load", second)).is_none());
        assert!(blobs.videos.lock().unwrap().is_empty());
        w.click(LOAD, c);
    });
    settle(v);
    v.update(|w, _| assert!(w.find(("video-error", second)).visible()));
    reserve(v, 0);
    v.update(|w, c| {
        w.press("tab", c);
        prompt(w, second);
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
        w.click(("video-load", second), c);
    });
    settle(v);
    assert_eq!(*blobs.videos.lock().unwrap(), [0, second]);
}

#[gpui_kit::test]
fn poster_waits_for_atlas_retirement_but_never_retries_a_refusal(cx: &mut TestAppContext) {
    for prolonged in [false, true] {
        let blobs = decoder();
        let body = format!("{}![Sky](https://example.org/sky)", body());
        let (app, v) = open_review(cx, review(&body), blobs.clone(), 26 << 20);
        v.update(|w, cx| w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-4000.))), cx));
        settle(v);
        let old = v.update(|w, cx| {
            let media = &app.read(cx).media;
            let i = media
                .description
                .as_ref()
                .unwrap()
                .pictures
                .as_ref()
                .unwrap()[0];
            let image = media
                .store
                .as_ref()
                .unwrap()
                .ready(&ImageKey::Description(i))
                .unwrap()
                .image
                .clone();
            assert!(w.has_image_atlas_entry(&image));
            w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(4000.))), cx);
            image
        });
        settle(v);
        v.update(|w, cx| w.click(LOAD, cx));
        settle(v);
        let advance = |v: &mut VisualTestContext| {
            v.executor()
                .advance_clock(std::time::Duration::from_millis(30));
            settle(v);
        };
        advance(v);
        v.update(|w, _| assert!(!w.has_image_atlas_entry(&old)));
        if prolonged {
            for _ in 0..6 {
                advance(v);
            }
            v.update(|w, _| {
                assert!(
                    w.find(("video-error", 0usize))
                        .label()
                        .unwrap()
                        .contains("memory")
                )
            });
        } else {
            v.simulate_visibility_change(WindowVisibility::Hidden);
        }
        assert!(blobs.videos.lock().unwrap().is_empty());
        drop(old);
        advance(v);
        if prolonged {
            v.update(|w, cx| {
                prompt(w, 0);
                assert!(blobs.videos.lock().unwrap().is_empty());
                w.click(LOAD, cx);
            });
        } else {
            assert_eq!(*blobs.videos.lock().unwrap(), [0]);
            v.simulate_visibility_change(WindowVisibility::Visible);
        }
        settle(v);
        v.update(|w, _| assert!(w.find(("video-poster", 0usize)).visible()));
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
    }
}

#[gpui_kit::test]
fn malformed_posters_report_decode_failure_not_pressure(cx: &mut TestAppContext) {
    for name in ["pixels", "capacity", "short", "long"] {
        let blobs = decoder();
        let (_, v) = open(cx, &URL.replace("clip", name), blobs.clone());
        v.update(|w, cx| w.click(LOAD, cx));
        settle(v);
        v.update(|w, _| {
            assert_eq!(
                w.find(("video-error", 0usize)).label(),
                Some("Couldn’t decode this video preview.")
            )
        });
        assert_eq!(*blobs.videos.lock().unwrap(), [0]);
    }
}
