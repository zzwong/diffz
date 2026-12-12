use super::*;
use gpui_kit::{
    KeyUpEvent, Keystroke, RenderImage, Role, WindowVisibility, px, size, test::TestQueryExt,
};
use std::time::Duration;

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
