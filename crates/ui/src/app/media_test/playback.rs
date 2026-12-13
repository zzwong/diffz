use super::*;
use gpui_kit::{
    KeyUpEvent, Keystroke, RenderImage, Role, WindowVisibility, px, size, test::TestQueryExt,
};
use std::{cell::Cell, rc::Rc, time::Duration};

fn viewer(cx: &mut TestAppContext, blobs: Arc<Blobs>) -> (Entity<Workbench>, VisualTestContext) {
    let (window, app) = workbench(cx, blobs);
    cx.update(crate::commands::bind);
    cx.simulate_window_resize(window, size(px(900.), px(620.)));
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.update(|window, cx| {
        window.activate_window();
        app.update(cx, |a, cx| {
            a.install(
                local("stills", &["ridge.gif".into(), "other.bin".into()]),
                vec![],
                cx,
            )
        });
        window.render_frame(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        app.read(cx)
            .media
            .card_focus(Side::Left)
            .clone()
            .focus(window, cx);
        window.render_frame(cx);
    });
    press(&mut cx, "enter");
    (app, cx)
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    });
    cx.run_until_parked();
    cx.update(|window, cx| window.render_frame(cx));
}

fn shown(cx: &mut VisualTestContext, label: &str) {
    cx.update(|w, _| {
        let node = w.find_by_label(label);
        assert!(matches!(node.role(), Some(Role::Label | Role::Status)));
        assert!(node.visible(), "{label}");
    });
}

fn tick(cx: &mut VisualTestContext, ms: u64) {
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
    cx.update(|w, cx| w.render_frame(cx));
}

pub(super) fn apng(side: Side, width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_animated(2, 0).unwrap();
    encoder.set_sep_def_img(true).unwrap();
    let mut writer = encoder.write_header().unwrap();
    // Both defaults and both first frames match. Every pixel changes in frame two.
    let last = if side == Side::Left { 0 } else { 255 };
    for gray in [40, 90, last] {
        writer
            .write_image_data(&vec![gray; (width * height) as usize])
            .unwrap();
    }
    writer.finish().unwrap();
    bytes
}

#[gpui_kit::test]
fn apng_notes_fit_both_cards_beside_a_floating_inspector(cx: &mut TestAppContext) {
    for (title, label) in [
        ("apng", "Animation · default image only"),
        ("tall apng", "Reduced · APNG default image"),
    ] {
        let (window, view) = workbench(cx, Arc::new(Blobs::default()));
        let mut cx = VisualTestContext::from_window(window, cx);
        show_pr(&mut cx, &view, local(title, &["loop.png".into()]).snapshot);
        // A host below the window minimum still exercises a wrapped chip.
        for (width, files) in [(654., 180.), (865., 282.), (900., 326.), (1360., 282.)] {
            let floating = width < 1360.;
            cx.simulate_resize(size(px(width), px(if floating { 620. } else { 900. })));
            let notes = cx.update(|window, cx| {
                view.update(cx, |app, _| {
                    app.files_visible = true;
                    app.preferred_widths.files = files;
                    app.inspector_visible = floating;
                    app.preferred_widths.overview = 389.;
                });
                window.render_frame(cx);
                window.find_all_by_label(label)
            });
            assert_eq!(notes.len(), 2, "{label}");
            for (selector, note) in ["media-mat-before", "media-mat-after"]
                .into_iter()
                .zip(notes)
            {
                let mat = cx.debug_bounds(selector).unwrap();
                let bounds = note.bounds();
                assert!(
                    bounds.left() >= mat.left() && bounds.right() <= mat.right(),
                    "{bounds:?} outside {mat:?}"
                );
                assert!(bounds.bottom() < mat.top());
                if floating {
                    let panel = cx.debug_bounds("inspector-overlay").unwrap();
                    assert!(bounds.right() < panel.left());
                }
                let single_line = bounds.size.height == crate::design::KEYCAP_HEIGHT;
                let wrapped =
                    bounds.size.height >= px(crate::design::Role::CaptionStrong.line_height() * 2.);
                assert!((width != 654. && single_line) || (floating && wrapped));
            }
        }
    }
}

#[gpui_kit::test]
fn apng_defaults_never_enable_comparison_playback_or_extra_reads(cx: &mut TestAppContext) {
    for hosted in [false, true] {
        let blobs = Arc::new(Blobs::default());
        let (window, view) = workbench(cx, blobs.clone());
        cx.update(crate::commands::bind);
        let mut cx = VisualTestContext::from_window(window, cx);
        if hosted {
            let mut snapshot = crate::media::tests::hosted(&["loop.png"]);
            snapshot.title = "apng".into();
            show_pr(&mut cx, &view, snapshot);
            assert!(blobs.reads.lock().unwrap().is_empty());
            click_load(&mut cx);
        } else {
            show_pr(&mut cx, &view, local("apng", &["loop.png".into()]).snapshot);
        }
        tick(&mut cx, 0);
        assert!(
            cx.debug_bounds("Comparison needs two still images.")
                .is_some()
        );
        assert!(cx.debug_bounds("wrapped-segment-0").is_none());
        let card = cx.debug_bounds("media-mat-before").unwrap();
        cx.simulate_click(card.center(), Default::default());
        for (arrow, side) in [("left", Side::Left), ("right", Side::Right)] {
            for key in [arrow, ".", "r", "space"] {
                press(&mut cx, key);
            }
            tick(&mut cx, 500);
            cx.update(|window, cx| {
                let app = view.read(cx);
                assert_eq!(viewer_sides(app).0, side);
                let store = app.media.store.as_ref().unwrap();
                let ready = store.ready(&key(app, side)).unwrap();
                assert!(ready.animated && ready.source_digest.is_none());
                assert!(window.has_image_atlas_entry(&ready.image));
                assert_eq!(&ready.image.as_bytes(0).unwrap()[..4], &[40, 40, 40, 255]);
                let label = format!(
                    "{}: loop.png, 300 by 200 pixels, {}, animation, default image only",
                    crate::media::media_side(side).label(),
                    crate::media::format_bytes(ready.bytes)
                );
                let viewer = window.find("viewer-image");
                assert_eq!(viewer.role(), Some(Role::Image));
                assert_eq!(viewer.label(), Some(label.as_str()));
                assert_eq!(
                    window.find(("image-side", side as usize)).label(),
                    viewer.label()
                );
                assert!(window.try_find("playback-limits").is_none());
                assert!(window.try_find_by_label("Play").is_none());
                assert_eq!(app.media.playback_pulls, 0);
                assert_eq!(store.playback_reserved(), 0);
                assert!(app.media.comparison_output().is_none());
            });
        }
        press(&mut cx, "escape");
        assert_eq!(blobs.reads.lock().unwrap().len(), 2);
        assert_eq!(
            blobs.hosted_reads.lock().unwrap().len(),
            if hosted { 2 } else { 0 }
        );
    }
}

#[gpui_kit::test]
fn hosted_animations_stay_on_the_first_frame_after_load_images(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, app) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let mut cx = VisualTestContext::from_window(window, cx);
    let mut snapshot = crate::media::tests::hosted(&["ridge.gif"]);
    snapshot.title = "stills".into();
    show_pr(&mut cx, &app, snapshot.clone());
    assert!(blobs.reads.lock().unwrap().is_empty());
    click_load(&mut cx);
    tick(&mut cx, 0);
    assert_eq!(blobs.hosted_reads.lock().unwrap().len(), 2);
    let card = cx.debug_bounds("media-mat-before").unwrap();
    cx.simulate_click(card.center(), Default::default());
    tick(&mut cx, 0);
    for (arrow, side) in [("left", Side::Left), ("right", Side::Right)] {
        press(&mut cx, arrow);
        for key in [".", "r", "space"] {
            press(&mut cx, key);
            tick(&mut cx, 500);
        }
        assert_eq!(blobs.reads.lock().unwrap().len(), 2);
        cx.update(|window, cx| {
            let app = app.read(cx);
            assert_eq!(viewer_sides(app).0, side);
            let store = app.media.store.as_ref().unwrap();
            let ready = store.ready(&key(app, side)).unwrap();
            assert!(ready.animated && ready.source_digest.is_none());
            assert!(matches!(
                ready.note(),
                crate::design::PreviewNote::FirstFrame
            ));
            assert!(window.has_image_atlas_entry(&ready.image));
            assert!(window.try_find("frame-counter").is_none());
            assert!(window.try_find("playback-limits").is_none());
            for label in ["Play", "Pause", "Next Frame", "Restart"] {
                assert!(window.try_find_by_label(label).is_none(), "{label}");
            }
            assert_eq!(app.media.playback_pulls, 0);
            assert_eq!(store.playback_reserved(), 0);
        });
    }
    press(&mut cx, "left");
    snapshot.patch.files[0].image_proof = None;
    refresh_pr(&mut cx, &app, &blobs, snapshot);
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert!(app.media.viewer.is_none());
        assert!(app.diff_focus.is_focused(window));
        assert_eq!(app.media.live(), 0);
    });
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn proof_change_retires_the_playing_frame_and_cancels_the_waiting_pull(cx: &mut TestAppContext) {
    // Exercise invalidation with a live stream without granting playback to a PR.
    let (app, mut cx) = playing_recording(cx);
    tick(&mut cx, 100);
    shown(&mut cx, "Playing · Frame 2");
    let permits = cx.update(|_, cx| crate::media::hold_decode_slots(cx));
    tick(&mut cx, 100);
    cx.update(|window, cx| {
        let image = app.update(cx, |app, _| {
            let image = app.media.playing_image().unwrap();
            assert!(window.has_image_atlas_entry(&image));
            assert_eq!(app.media.playback_pulls, 3);
            let old = &app.active.as_ref().unwrap().snapshot;
            let mut new = (**old).clone();
            let file = &mut new.patch.files[0];
            file.image_proof = Some(diffz_core::patch::ImageProof::new(
                &new.id, &file.id, false, None,
            ));
            assert!(app.media.refresh(old, &new));
            assert!(app.media.viewer.is_none());
            assert!(app.media.playing_image().is_none());
            assert_eq!(app.media.store.as_ref().unwrap().playback_reserved(), 0);
            image
        });
        window.render_frame(cx);
        assert!(!window.has_image_atlas_entry(&image));
    });
    drop(permits);
    tick(&mut cx, 500);
    app.read_with(&cx, |app, _| {
        assert_eq!(app.media.playback_pulls, 3);
        assert!(app.media.playing_image().is_none());
    });
}

#[gpui_kit::test]
fn buttons_step_pause_restart_and_return_accessible_focus(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, mut cx) = viewer(cx, blobs.clone());
    let focused = |cx: &mut VisualTestContext, i: usize| {
        assert!(cx.update(|w, cx| app.read(cx).media.playback_focus[i].is_focused(w)));
    };
    let cx = &mut cx;
    tick(cx, 500);
    shown(cx, "Frame 1");
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    cx.simulate_keystrokes("tab tab");
    tick(cx, 0);
    focused(cx, 0);
    press(cx, "enter");
    focused(cx, 0);
    tick(cx, 99);
    shown(cx, "Playing · Frame 1");
    press(cx, "space");
    tick(cx, 500);
    shown(cx, "Paused · Frame 1");
    let permits = cx.update(|_, cx| crate::media::hold_decode_slots(cx));
    drop(permits);
    cx.simulate_keystrokes("tab");
    tick(cx, 0);
    focused(cx, 1);
    press(cx, "enter");
    shown(cx, "Ended · Frame 2");
    cx.simulate_keystrokes("tab");
    tick(cx, 0);
    focused(cx, 2);
    press(cx, "space");
    shown(cx, "Frame 1");
    cx.simulate_keystrokes("shift-tab shift-tab");
    press(cx, "enter");
    tick(cx, 100);
    shown(cx, "Ended · Frame 2");
    assert_eq!(blobs.reads.lock().unwrap().len(), 4);
    press(cx, "escape");
    cx.update(|window, _| {
        let opener = window
            .find_all_by_role(Role::Image)
            .into_iter()
            .find(|item| {
                item.label()
                    .is_some_and(|name| name.starts_with("Before: ridge.gif"))
            })
            .unwrap();
        assert!(opener.visible());
        assert_eq!(opener.focused(), Some(true));
    });
    press(cx, "enter");
    shown(cx, "Frame 1");
}

#[gpui_kit::test]
fn resume_counts_only_playing_time_on_the_scheduler(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let mut long = GIF.to_vec();
    let start = long.windows(3).position(|s| s == b"!\xf9\x04").unwrap();
    long[start + 4..start + 6].copy_from_slice(&250u16.to_le_bytes());
    *blobs.animation.lock().unwrap() = Some(long);
    let (_, mut cx) = viewer(cx, blobs.clone());
    let cx = &mut cx;
    press(cx, "space");
    for elapsed in [780, 1000] {
        tick(cx, elapsed);
        press(cx, "space");
        tick(cx, 3000);
        shown(cx, "Paused · Frame 1");
        press(cx, "space");
        shown(cx, "Playing · Frame 1");
    }
    tick(cx, 719);
    shown(cx, "Playing · Frame 1");
    tick(cx, 1);
    shown(cx, "Ended · Frame 2");
    assert_eq!(blobs.reads.lock().unwrap().len(), 3);
}

#[gpui_kit::test]
fn pause_during_open_or_step_holds_the_pull_until_requested(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (_, mut cx) = viewer(cx, blobs.clone());
    let cx = &mut cx;
    for action in ["space", "."] {
        let permits = cx.update(|_, cx| crate::media::hold_decode_slots(cx));
        press(cx, "space");
        press(cx, "space");
        drop(permits);
        tick(cx, 500);
        shown(cx, "Paused · Frame 1");
        press(cx, action);
        if action == "space" {
            tick(cx, 99);
            shown(cx, "Playing · Frame 1");
            tick(cx, 1);
        }
        shown(cx, "Ended · Frame 2");
        press(cx, "r");
    }

    press(cx, "space");
    let permits = cx.update(|_, cx| crate::media::hold_decode_slots(cx));
    press(cx, ".");
    press(cx, "space");
    press(cx, "space");
    drop(permits);
    tick(cx, 500);
    shown(cx, "Paused · Frame 1");
    // The requested step was already due, not partway through a delay.
    press(cx, "space");
    shown(cx, "Ended · Frame 2");
    assert_eq!(blobs.reads.lock().unwrap().len(), 5);
}

#[gpui_kit::test]
fn restart_and_step_replace_the_old_deadline(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    *blobs.animation.lock().unwrap() = Some(recording());
    let (_, mut cx) = viewer(cx, blobs.clone());
    let cx = &mut cx;
    press(cx, "space");
    tick(cx, 60);
    press(cx, "r");
    shown(cx, "Frame 1");
    press(cx, "space");
    tick(cx, 80);
    shown(cx, "Playing · Frame 1");
    press(cx, ".");
    shown(cx, "Paused · Frame 2");
    press(cx, "space");
    tick(cx, 99);
    shown(cx, "Playing · Frame 2");
    tick(cx, 1);
    shown(cx, "Playing · Frame 3");
    assert_eq!(blobs.reads.lock().unwrap().len(), 4);
}

#[gpui_kit::test]
fn viewer_shortcuts_leave_space_to_the_focused_button(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    *blobs.animation.lock().unwrap() = Some(recording());
    let (_, mut cx) = viewer(cx, blobs);
    let cx = &mut cx;
    cx.simulate_keystrokes("tab tab tab");
    press(cx, "space");
    shown(cx, "Paused · Frame 2");
    press(cx, ".");
    shown(cx, "Paused · Frame 3");
    press(cx, "r");
    shown(cx, "Frame 1");
    press(cx, "space");
    shown(cx, "Paused · Frame 2");
    cx.simulate_keystrokes("tab");
    press(cx, "space");
    shown(cx, "Frame 1");
}

#[gpui_kit::test]
fn hidden_switched_and_closed_viewers_cancel_queued_reads(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, mut cx) = viewer(cx, blobs.clone());
    let cx = &mut cx;
    let permits = cx.update(|_, cx| crate::media::hold_decode_slots(cx));
    press(cx, "space");
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    cx.simulate_visibility_change(WindowVisibility::Visible);
    tick(cx, 500);
    shown(cx, "Frame 1");
    press(cx, ".");
    press(cx, "right");
    shown(cx, "WebP playback can exceed the memory limit.");
    press(cx, "left");
    press(cx, "space");
    press(cx, "escape");
    press(cx, "enter");
    drop(permits);
    tick(cx, 1000);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    shown(cx, "Frame 1");
    let mut changed = GIF.to_vec();
    changed[11] ^= 1;
    *blobs.animation.lock().unwrap() = Some(changed);
    press(cx, ".");
    shown(cx, "The image changed. Refresh the review to play it.");
    *blobs.animation.lock().unwrap() = None;
    press(cx, "escape");
    press(cx, "enter");
    press(cx, ".");
    let image = app.read_with(cx, |app, _| app.media.playing_image().unwrap());
    cx.update(|window, cx| {
        assert!(window.has_image_atlas_entry(&image));
        app.update(cx, |a, cx| {
            let next = a.active.as_ref().unwrap().snapshot.patch.files[1]
                .id
                .clone();
            a.select_file(next, cx);
        });
        window.render_frame(cx);
        assert!(!window.has_image_atlas_entry(&image));
    });
}

#[gpui_kit::test]
fn pause_holds_a_late_frame_and_review_replacement_discards_it(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, mut cx) = viewer(cx, blobs.clone());
    let cx = &mut cx;
    press(cx, "space");
    let permits = cx.update(|_, cx| crate::media::hold_decode_slots(cx));
    tick(cx, 100);
    press(cx, "space");
    drop(permits);
    tick(cx, 500);
    shown(cx, "Paused · Frame 1");
    press(cx, ".");
    shown(cx, "Ended · Frame 2");
    assert_eq!(blobs.reads.lock().unwrap().len(), 3);
    let old = app.read_with(cx, |a, _| a.media.playing_image().unwrap());
    let permits = cx.update(|_, cx| crate::media::hold_decode_slots(cx));
    press(cx, "space");
    cx.update(|window, cx| {
        app.update(cx, |a, cx| a.install(local("new", &[]), vec![], cx));
        window.render_frame(cx);
    });
    drop(permits);
    tick(cx, 500);
    assert_eq!(blobs.reads.lock().unwrap().len(), 3);
    cx.update(|window, _| {
        assert!(!window.has_image_atlas_entry(&old));
        assert!(window.try_find("frame-counter").is_none());
    });
}

#[gpui_kit::test]
fn playback_explains_only_a_known_disk_change(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (_, mut cx) = viewer(cx, blobs.clone());
    for (error, message) in [
        (
            diffz_core::revisions::DISK_CHANGED,
            "The image changed. Refresh the review to play it.",
        ),
        (
            "private adapter detail",
            "Couldn’t read the animation again.",
        ),
    ] {
        *blobs.unavailable.lock().unwrap() = Some(error.into());
        press(&mut cx, ".");
        shown(&mut cx, message);
        press(&mut cx, "escape");
        press(&mut cx, "enter");
    }
    assert_eq!(blobs.reads.lock().unwrap().len(), 4);
}

#[gpui_kit::test]
fn a_deferred_success_cannot_enable_the_same_still_in_a_new_viewer(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, mut cx) = viewer(cx, blobs.clone());
    let checked = Rc::new(Cell::new(false));
    let check = checked.clone();
    cx.update(|window, cx| {
        let file = selected_file(app.read(cx));
        // Reopen between painting the cached still and receiving the result.
        window.render_frame(cx);
        app.update(cx, |app, cx| {
            app.close_viewer(window, cx);
            app.open_viewer(file, Side::Left, window, cx);
        });
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| {
                let event = gpui_kit::KeyDownEvent {
                    keystroke: Keystroke::parse("space").unwrap(),
                    is_held: false,
                    prefer_character_input: false,
                };
                assert!(app.viewer_key(&event, window, cx));
                assert_eq!(app.media.playback_pulls, 0);
                check.set(true);
            });
        });
    });
    tick(&mut cx, 0);
    assert!(checked.get());
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    press(&mut cx, ".");
    shown(&mut cx, "Ended · Frame 2");
}

fn repeat_inputs(cx: &mut VisualTestContext) {
    for _ in 0..8 {
        for key in ["space", ".", "r"] {
            press(cx, key);
            tick(cx, 500);
        }
    }
}

#[gpui_kit::test]
fn playback_needs_a_successful_viewer_paint_even_when_the_card_painted(cx: &mut TestAppContext) {
    let attempts = Rc::new(Cell::new(0));
    let count = attempts.clone();
    cx.update(|cx| {
        cx.set_global(crate::design::ViewerAtlas(Rc::new(move |image| {
            count.set(count.get() + 1);
            let size = image.size(0);
            assert_eq!((size.width.0, size.height.0), (8194, 130));
            size.width.0 <= 8192
        })))
    });
    // Two single-pixel frames on a canvas at the decoder's inclusive side limit.
    let mut bytes = b"GIF89a\x00\x20\x80\x00\x80\0\0\0\0\0\xff\xff\xff".to_vec();
    for _ in 0..2 {
        bytes.extend_from_slice(b",\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0");
    }
    bytes.push(b';');
    let blobs = Arc::new(Blobs::default());
    *blobs.animation.lock().unwrap() = Some(bytes);
    let (app, mut cx) = viewer(cx, blobs.clone());
    tick(&mut cx, 0);
    assert!(cx.debug_bounds("image-paint-notice").is_some());
    repeat_inputs(&mut cx);
    assert_eq!(attempts.get(), 1);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    cx.update(|window, cx| {
        let app = app.read(cx);
        let store = app.media.store.as_ref().unwrap();
        let ready = store.ready(&key(app, Side::Left)).unwrap();
        assert!(ready.source_digest.is_some() && window.has_image_atlas_entry(&ready.image));
        assert_eq!(app.media.playback_pulls, 0);
        assert_eq!(store.playback_reserved(), 0);
        assert!(window.try_find("frame-counter").is_none());
    });
}

// Dispatch draws the newly installed frame, but its paint report is still deferred.
fn key_at_frame_two(app: &Entity<Workbench>, cx: &mut VisualTestContext, key: &'static str) {
    let sent = Rc::new(Cell::new(false));
    let fired = sent.clone();
    let _observer = cx.update(|window, cx| {
        window.observe(app, cx, move |app, window, cx| {
            if !fired.get()
                && let Some(image) = app.read(cx).media.playing_image()
            {
                fired.set(true);
                assert!(!window.has_image_atlas_entry(&image));
                assert!(window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx));
                assert_eq!(app.read(cx).media.playback_pulls, 2);
            }
        })
    });
    tick(cx, 100);
    assert!(sent.get());
}

fn playing_recording(cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    let blobs = Arc::new(Blobs::default());
    *blobs.animation.lock().unwrap() = Some(recording());
    let (app, mut cx) = viewer(cx, blobs);
    press(&mut cx, "space");
    shown(&mut cx, "Playing · Frame 1");
    (app, cx)
}

#[gpui_kit::test]
fn restart_during_paint_releases_the_stream(cx: &mut TestAppContext) {
    let (app, mut cx) = playing_recording(cx);
    key_at_frame_two(&app, &mut cx, "r");
    shown(&mut cx, "Frame 1");
    tick(&mut cx, 200);
    app.read_with(&cx, |app, _| {
        assert_eq!(app.media.playback_pulls, 2);
        assert_eq!(app.media.store.as_ref().unwrap().playback_reserved(), 0);
        assert!(app.media.playing_image().is_none());
    });
}

#[gpui_kit::test]
fn step_during_paint_pauses_once_with_a_full_delay(cx: &mut TestAppContext) {
    let (app, mut cx) = playing_recording(cx);
    key_at_frame_two(&app, &mut cx, ".");
    shown(&mut cx, "Paused · Frame 3");
    tick(&mut cx, 200);
    shown(&mut cx, "Paused · Frame 3");
    assert_eq!(app.read_with(&cx, |app, _| app.media.playback_pulls), 3);
    press(&mut cx, "space");
    tick(&mut cx, 99);
    shown(&mut cx, "Playing · Frame 3");
    tick(&mut cx, 1);
    shown(&mut cx, "Playing · Frame 4");
}

#[gpui_kit::test]
fn play_during_the_last_paint_starts_one_new_pass(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, mut cx) = viewer(cx, blobs.clone());
    press(&mut cx, "space");
    key_at_frame_two(&app, &mut cx, "space");
    shown(&mut cx, "Playing · Frame 1");
    tick(&mut cx, 100);
    shown(&mut cx, "Ended · Frame 2");
    assert_eq!(blobs.reads.lock().unwrap().len(), 4);
}

fn awaiting_frame_two(cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    let (app, mut cx) = playing_recording(cx);
    // No canvas space: the deadline can expire, but no paint can succeed yet.
    cx.simulate_resize(size(px(900.), px(80.)));
    tick(&mut cx, 100);
    (app, cx)
}

#[gpui_kit::test]
fn only_the_last_action_survives_a_late_paint(cx: &mut TestAppContext) {
    let (app, mut cx) = awaiting_frame_two(cx);
    let cx = &mut cx;
    for key in ["r", ".", "."] {
        press(cx, key);
    }
    tick(cx, 500);
    assert_eq!(app.read_with(cx, |app, _| app.media.playback_pulls), 2);
    cx.simulate_resize(size(px(900.), px(620.)));
    tick(cx, 0);
    tick(cx, 200);
    shown(cx, "Paused · Frame 3");
    assert_eq!(app.read_with(cx, |app, _| app.media.playback_pulls), 3);
}

#[gpui_kit::test]
fn pause_supersedes_a_waiting_restart_and_keeps_the_remaining_delay(cx: &mut TestAppContext) {
    let (_, mut cx) = awaiting_frame_two(cx);
    let cx = &mut cx;
    press(cx, "r");
    tick(cx, 60);
    press(cx, "space");
    tick(cx, 500);
    cx.simulate_resize(size(px(900.), px(620.)));
    tick(cx, 0);
    shown(cx, "Paused · Frame 2");
    press(cx, "space");
    tick(cx, 39);
    shown(cx, "Playing · Frame 2");
    tick(cx, 1);
    shown(cx, "Playing · Frame 3");
}

#[gpui_kit::test]
fn hiding_discards_the_step_waiting_for_paint(cx: &mut TestAppContext) {
    let (app, mut cx) = awaiting_frame_two(cx);
    let cx = &mut cx;
    press(cx, ".");
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.simulate_visibility_change(WindowVisibility::Visible);
    tick(cx, 500);
    tick(cx, 0);
    shown(cx, "Frame 1");
    assert_eq!(app.read_with(cx, |app, _| app.media.playback_pulls), 2);
    press(cx, "space");
    tick(cx, 100);
    shown(cx, "Playing · Frame 2");
}

#[gpui_kit::test]
fn playback_frame_failure_restores_the_still_and_stops_pulling(cx: &mut TestAppContext) {
    let still = Rc::new(Cell::new(None));
    let failed = Rc::new(Cell::new(0));
    let count = failed.clone();
    cx.update(|cx| {
        cx.set_global(crate::design::ViewerAtlas(Rc::new(move |image| {
            if still.get().is_none() {
                still.set(Some(image.id));
            }
            if still.get() == Some(image.id) {
                return true;
            }
            count.set(count.get() + 1);
            false
        })))
    });
    let blobs = Arc::new(Blobs::default());
    *blobs.animation.lock().unwrap() = Some(recording());
    let (app, mut cx) = viewer(cx, blobs.clone());
    cx.simulate_keystrokes("tab tab");
    press(&mut cx, "enter");
    shown(&mut cx, "Playing · Frame 1");
    key_at_frame_two(&app, &mut cx, ".");
    for _ in 0..10 {
        tick(&mut cx, 100);
    }
    repeat_inputs(&mut cx);
    assert_eq!(failed.get(), 1);
    assert_eq!(blobs.reads.lock().unwrap().len(), 3);
    shown(&mut cx, "This device couldn’t display the animation.");
    assert!(cx.debug_bounds("image-paint-notice").is_none());
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert!(app.media.viewer_focus.is_focused(window));
        assert!(app.media.playing_image().is_none());
        assert_eq!(app.media.playback_pulls, 2);
        assert_eq!(app.media.store.as_ref().unwrap().playback_reserved(), 0);
        assert!(window.try_find("frame-counter").is_none());
    });
}

// Repeat the second self-contained image block of the bundled two-frame GIF.
fn recording() -> Vec<u8> {
    let start = GIF.windows(3).rposition(|s| s == b"!\xf9\x04").unwrap();
    let mut bytes = GIF[..start].to_vec();
    for _ in 1..225 {
        bytes.extend_from_slice(&GIF[start..GIF.len() - 1]);
    }
    bytes.push(b';');
    bytes
}

#[gpui_kit::test]
fn repeated_playback_retires_every_presented_atlas_entry(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    *blobs.animation.lock().unwrap() = Some(recording());
    let (app, mut cx) = viewer(cx, blobs.clone());
    let cx = &mut cx;
    for pass in 1..=3 {
        press(cx, "space");
        let mut previous: Option<Arc<RenderImage>> = None;
        for _ in 1..225 {
            tick(cx, 100);
            cx.update(|w, cx| {
                if let Some(old) = previous.take() {
                    assert!(!w.has_image_atlas_entry(&old));
                }
                let image = app.read(cx).media.playing_image().unwrap();
                assert!(w.has_image_atlas_entry(&image));
                assert_eq!(image.frame_count(), 1);
                previous = Some(image);
            });
        }
        shown(cx, "Ended · Frame 225");
        assert_eq!(blobs.reads.lock().unwrap().len(), 2 + pass);
        press(cx, "r");
        assert!(!cx.update(|w, _| w.has_image_atlas_entry(&previous.unwrap())));
    }
}
