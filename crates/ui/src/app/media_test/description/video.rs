use super::*;
use crate::commands::Command;
use crate::media::OpenedReviews;
use geometry::{down, up};
use gpui_kit::{MouseButton, Role};

const VIDEO: &str = "https://user-images.githubusercontent.com/42/été.mp4";
const PAGE: &str = "https://github.com/owner/repo/pull/1";
const STILL: &str = "![Canvas](https://images.example.org/same.png)";
const PANEL: &str = "overview-scroll-description";

fn video_visible(w: &Window, at: usize) {
    let viewport = w.find(PANEL).bounds();
    let card = w.find(("video-card", at));
    let action = w.find(("video-open", at));
    assert_eq!(card.role(), Some(Role::Group));
    assert_eq!(card.label(), Some("Video: été.mp4"));
    assert_eq!(w.find(("video-chip", at)).label(), Some("Video"));
    assert_eq!(action.role(), Some(Role::Button));
    assert_eq!(
        action.label(),
        Some("Open in Browser: pull request for été.mp4")
    );
    assert_eq!(action.focused(), Some(true));
    assert!(action.visible());
    let ring = action.bounds().dilate(px(3.));
    assert_eq!(card.bounds().intersect(&ring), ring);
    assert_eq!(viewport.intersect(&card.bounds()), card.bounds());
}

#[gpui_kit::test]
fn video_tab_after_scroll_and_activation_only_open_the_saved_review(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let prose = "See the notes.\n\n".repeat(30);
    let body = format!("{STILL}\n\n{prose}{VIDEO}\n\n{prose}{STILL}");
    let at = body.find(VIDEO).unwrap();
    let (_, v) = open(cx, &body, blobs.clone());
    v.update(|w, cx| {
        cx.set_global(OpenedReviews::default());
        first_picture(w, cx);
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-4000.))), cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(!w.find(("video-open", at)).visible());
        w.press("tab", cx);
        video_visible(w, at);
        for key in ["enter", "space"] {
            w.press(key, cx);
            video_visible(w, at);
        }
        assert_eq!(*cx.global::<OpenedReviews>().0.borrow(), [PAGE, PAGE]);
    });
    v.deactivate_window();
    settle(v);
    v.update(|w, _| w.activate_window());
    settle(v);
    v.update(|w, cx| {
        video_visible(w, at);
        w.press("tab", cx);
        assert_eq!(w.find(("description-item", 2usize)).focused(), Some(true));
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(4000.))), cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(!w.find(("video-open", at)).visible());
        w.press("shift-tab", cx);
        video_visible(w, at);
        w.click(("video-open", at), cx);
        video_visible(w, at);
        assert_eq!(*cx.global::<OpenedReviews>().0.borrow(), [PAGE, PAGE, PAGE]);
    });
    assert!(blobs.images.lock().unwrap().is_empty());
    assert!(blobs.reads.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn video_reveal_does_not_arm_repeats_or_a_release_after_scroll(cx: &mut TestAppContext) {
    let body = format!("{STILL}\n\n{VIDEO}\n\n{}", "Details.\n\n".repeat(40));
    let at = body.find(VIDEO).unwrap();
    for key in ["enter", "space"] {
        let (_, v) = open(cx, &body, Arc::new(Blobs::default()));
        v.update(|w, cx| {
            cx.set_global(OpenedReviews::default());
            first_picture(w, cx);
            w.press("tab", cx);
            video_visible(w, at);
            w.press("end", cx);
            assert!(!w.find(("video-open", at)).visible());
            for held in [false, false, true, true] {
                down(w, cx, key, held);
                video_visible(w, at);
            }
            up(w, cx, key);
            down(w, cx, key, true);
            up(w, cx, key);
            down(w, cx, key, false);
            w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-4000.))), cx);
            assert!(!w.find(("video-open", at)).visible());
            up(w, cx, key);
            video_visible(w, at);
            assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
            for held in [false, true, true] {
                down(w, cx, key, held);
            }
            assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
            up(w, cx, key);
            assert_eq!(*cx.global::<OpenedReviews>().0.borrow(), [PAGE]);
        });
    }
}

#[gpui_kit::test]
fn scrolling_away_and_back_interrupts_video_and_load_presses(cx: &mut TestAppContext) {
    let body = format!("{STILL}\n\n{VIDEO}\n\n{}", "Details.\n\n".repeat(60));
    let at = body.find(VIDEO).unwrap();
    let video = ("video-open", at);
    for action in [video, ("description-action", 0)] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, &body, blobs.clone());
        let center = v.update(|w, cx| {
            cx.set_global(OpenedReviews::default());
            first_picture(w, cx);
            if action == video {
                w.press("tab", cx);
                video_visible(w, at);
            }
            w.find(action).bounds().center()
        });
        for key in [None, Some("space"), Some("enter")] {
            if let Some(key) = key {
                v.update(|w, cx| down(w, cx, key, false));
            } else {
                v.simulate_mouse_down(center, MouseButton::Left, Default::default());
            }
            for dy in [-600., 600.] {
                v.update(|w, cx| w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(dy))), cx));
                settle(v);
                v.update(|w, _| assert_eq!(w.find(action).visible(), dy > 0.));
            }
            v.update(|w, _| assert_eq!(w.find(action).bounds().center(), center));
            if let Some(key) = key {
                v.update(|w, cx| up(w, cx, key));
            } else {
                v.simulate_mouse_up(center, MouseButton::Left, Default::default());
            }
            settle(v);
            v.update(|_, cx| {
                assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
                let d = app.read(cx).media.description.as_ref().unwrap();
                assert!(!d.image(0).unwrap().consent);
            });
            assert!(blobs.images.lock().unwrap().is_empty());
        }
        v.update(|w, cx| {
            w.press("space", cx);
            if action == video {
                assert_eq!(*cx.global::<OpenedReviews>().0.borrow(), [PAGE]);
            } else {
                let d = app.read(cx).media.description.as_ref().unwrap();
                assert!(d.image(0).unwrap().consent);
            }
        });
    }
}

#[gpui_kit::test]
fn only_the_last_video_key_can_activate_on_the_first_release(cx: &mut TestAppContext) {
    let body = format!("{STILL}\n\n{VIDEO}");
    let at = body.find(VIDEO).unwrap();
    let (_, v) = open(cx, &body, Arc::new(Blobs::default()));
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("tab", cx);
        for (first, last) in [("enter", "space"), ("space", "enter")] {
            for (a, b) in [(first, last), (last, first)] {
                cx.set_global(OpenedReviews::default());
                down(w, cx, first, false);
                down(w, cx, last, false);
                assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
                up(w, cx, a);
                up(w, cx, b);
                video_visible(w, at);
                assert_eq!(
                    *cx.global::<OpenedReviews>().0.borrow(),
                    vec![PAGE; usize::from(a == last)]
                );
            }
        }
    });
}

#[gpui_kit::test]
fn excess_videos_do_not_allocate_controls_or_intercept_tab(cx: &mut TestAppContext) {
    use crate::media::{Part, Section};
    let blobs = Arc::new(Blobs::default());
    let body = format!(
        "{STILL}\n\n{}{STILL}",
        format!("{VIDEO}\nA **note**.\n\n").repeat(1000)
    );
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, cx| {
        let d = app.read(cx).media.description.as_ref().unwrap();
        let [Part::Image(_), Part::Prose(p), Part::Image(_)] = &d.parts[..] else {
            panic!()
        };
        assert_eq!(p.len(), 64);
        assert_eq!(
            p.iter()
                .filter(|s| matches!(s, Section::Video { .. }))
                .count(),
            32
        );
        first_picture(w, cx);
        for _ in 0..33 {
            w.press("tab", cx);
        }
        assert_eq!(w.find(("description-item", 2usize)).focused(), Some(true));
        w.press("shift-tab", cx);
        video_visible(w, body.match_indices(VIDEO).nth(31).unwrap().0);
    });
    assert!(blobs.images.lock().unwrap().is_empty());
    assert!(blobs.reads.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn covered_video_name_only_reveals_the_action(cx: &mut TestAppContext) {
    let body = format!("{STILL}\n\n{VIDEO}\n\n{}", "Details.\n\n".repeat(40));
    let at = body.find(VIDEO).unwrap();
    let action = ("video-open", at);
    let (app, v) = open(cx, &body, Arc::new(Blobs::default()));
    let close = v.update(|w, cx| {
        cx.set_global(OpenedReviews::default());
        first_picture(w, cx);
        w.press("tab", cx);
        let top = w.find(PANEL).bounds().top();
        let card = w.find(("video-card", at)).bounds();
        w.scroll(
            PANEL,
            ScrollDelta::Pixels(point(px(0.), top - card.top() + px(2.))),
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
        video_visible(w, at);
        w.press("enter", cx);
        video_visible(w, at);
        assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
        let top = w.find(PANEL).bounds().top();
        let button = w.find(action).bounds();
        w.scroll(
            PANEL,
            ScrollDelta::Pixels(point(px(0.), top - button.top() + px(6.))),
            cx,
        );
        assert!(w.find(("video-card", at)).bounds().top() < top);
        w.click(action, cx);
        w.render_frame(cx);
        video_visible(w, at);
        app.update(cx, |a, cx| a.toggle_context_menu(w, cx));
        w.render_frame(cx);
        w.click(action, cx);
        assert!(!app.read(cx).context_menu);
        assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
        w.click(action, cx);
        assert_eq!(*cx.global::<OpenedReviews>().0.borrow(), [PAGE]);
    });
}

#[gpui_kit::test]
fn video_presses_do_not_survive_interrupted_exposure_or_a_reused_id(cx: &mut TestAppContext) {
    enum Change {
        Window,
        Commands,
        Kind,
        Refresh,
        Selection,
    }
    let blobs = Arc::new(Blobs::default());
    let body = format!("{STILL}\n\n{VIDEO}");
    let at = body.find(VIDEO).unwrap();
    let action = ("video-open", at);
    let two_files = || {
        let mut opened = review(&body);
        opened.snapshot = crate::media::tests::hosted(&["one.png", "two.png"]);
        opened.snapshot.overview.description = Some(body.clone());
        opened
    };
    let (app, v) = open_review(cx, two_files(), blobs.clone(), crate::media::RETAINED_BYTES);
    v.update(|w, cx| {
        cx.set_global(OpenedReviews::default());
        first_picture(w, cx);
        w.press("tab", cx);
        video_visible(w, at);
    });
    for change in [
        Change::Window,
        Change::Commands,
        Change::Selection,
        Change::Refresh,
        Change::Kind,
    ] {
        let point = v.update(|w, cx| {
            down(w, cx, "space", false);
            w.find(action).bounds().center()
        });
        v.simulate_mouse_down(point, MouseButton::Left, Default::default());
        match change {
            Change::Window => {
                v.deactivate_window();
                settle(v);
                v.update(|w, _| w.activate_window());
            }
            Change::Refresh => refresh_pr(v, &app, &blobs, two_files().snapshot),
            Change::Commands => v.update(|w, cx| {
                app.update(cx, |a, cx| a.command(Command::Palette, w, cx));
                w.render_frame(cx);
                assert!(app.read(cx).panel_focus.contains_focused(w, cx));
                w.press("escape", cx);
            }),
            Change::Kind => v.update(|w, cx| {
                app.update(cx, |a, cx| {
                    a.choose_kind(ContextKind::Checks, w, cx);
                    a.choose_kind(ContextKind::Description, w, cx);
                })
            }),
            Change::Selection => v.update(|_, cx| {
                app.update(cx, |a, cx| {
                    let files = &a.active.as_ref().unwrap().snapshot.patch.files;
                    let ids = [files[1].id.clone(), files[0].id.clone()];
                    for id in ids {
                        a.select_file(id, cx);
                    }
                })
            }),
        }
        settle(v);
        v.simulate_mouse_up(point, MouseButton::Left, Default::default());
        v.update(|w, cx| {
            assert_eq!(w.find(action).bounds().center(), point);
            if matches!(change, Change::Refresh | Change::Kind) {
                assert!(app.read(cx).context_selector.is_focused(w));
                first_picture(w, cx);
                w.press("tab", cx);
            }
            video_visible(w, at);
            down(w, cx, "space", true);
            up(w, cx, "space");
            assert!(cx.global::<OpenedReviews>().0.borrow().is_empty());
        });
    }
    v.update(|w, cx| {
        w.click(action, cx);
        video_visible(w, at);
        assert_eq!(*cx.global::<OpenedReviews>().0.borrow(), [PAGE]);
    });
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn repeated_images_around_video_keep_their_source_consent_and_accessible_opener(
    cx: &mut TestAppContext,
) {
    let blobs = Arc::new(Blobs::default());
    let body = format!("{STILL}\n\nBefore\n\n{VIDEO}\n\nAfter\n\n{STILL}");
    let at = body.find(VIDEO).unwrap();
    let (app, v) = open(cx, &body, blobs.clone());
    let sources = v.update(|w, cx| {
        let app = app.read(cx);
        let d = app.media.description.as_ref().unwrap();
        let snapshot = &app.active.as_ref().unwrap().snapshot;
        assert_eq!(d.parts.len(), 3);
        let sources = [0, 2].map(|i| {
            let p = &d.image(i).unwrap().picture;
            assert_eq!(&body[p.span.clone()], STILL);
            assert_eq!(
                p.source.address(snapshot),
                Some("https://images.example.org/same.png")
            );
            p.source.clone()
        });
        assert_ne!(sources[0], sources[1]);
        first_picture(w, cx);
        sources
    });
    for i in [0usize, 2] {
        v.update(|w, cx| {
            if i == 2 {
                w.press("tab", cx);
                video_visible(w, at);
                w.press("tab", cx);
            }
            assert_eq!(w.find(("description-item", i)).focused(), Some(true));
            w.press("enter", cx);
        });
        settle(v);
        v.update(|w, cx| {
            let d = app.read(cx).media.description.as_ref().unwrap();
            assert!(d.image(0).unwrap().consent);
            assert_eq!(d.image(2).unwrap().consent, i == 2);
            assert_eq!(*blobs.images.lock().unwrap(), sources[..=i / 2]);
            revealed(w, i);
            w.press("enter", cx);
            assert!(app.read(cx).media.viewer_focus.is_focused(w));
            w.press("escape", cx);
            w.render_frame(cx);
            revealed(w, i);
            let opener = w.find(("description-image", i));
            assert_eq!(opener.role(), Some(Role::Button));
            let label = if i == 0 {
                "Open 1. Canvas"
            } else {
                "Open 2. After · Canvas"
            };
            assert_eq!(opener.label(), Some(label));
        });
    }
}
