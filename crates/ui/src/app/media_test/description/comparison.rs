use super::*;
use crate::{design::texture_bytes, media::ViewerAt};
use gpui_kit::test::TestQueryExt;

const CANVAS: &str = "![Canvas](https://example.org/a)";

fn pair(body: &str) -> Opened {
    let mut snapshot = crate::media::tests::hosted(&["shot-0.png", "shot-1.png"]);
    snapshot.title = "first".into();
    snapshot.overview.description = Some(body.into());
    Opened {
        snapshot,
        drafts: vec![],
        view: SavedView::default(),
    }
}

#[gpui_kit::test]
fn description_notes_qualify_the_opener_and_viewer_without_enabling_playback(
    cx: &mut TestAppContext,
) {
    for (path, note, dimensions) in [
        ("apng", "Animation · default image only", "300 by 200"),
        (
            "reduced-apng",
            "Reduced · APNG default image",
            "320 by 9000",
        ),
        ("reduced", "Reduced", "600 by 10000"),
        ("gif", "Animation · first frame only", "240 by 135"),
    ] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(
            cx,
            &format!("![Canvas](https://example.org/{path})"),
            blobs.clone(),
        );
        v.update(|w, cx| {
            first_picture(w, cx);
            let card = w.find(("description-image", 0usize));
            assert!(card.label().unwrap().contains(note));
            let caption = w.find_by_label(note);
            assert!(caption.visible());
            assert_eq!(card.bounds().intersect(&caption.bounds()), caption.bounds());
            w.press("enter", cx);
            w.render_frame(cx);
            for key in ["right", "space", ".", "r", "="] {
                w.press(key, cx);
            }
            w.render_frame(cx);
            assert_eq!(w.find("zoom-level").label(), Some("2.0× fit"));
            let label = w.find("viewer-image").label().unwrap().to_owned();
            assert!(
                label.contains(dimensions) && label.contains(note),
                "{label}"
            );
            let detail = w.find("picture-detail");
            assert!(detail.visible() && detail.label().unwrap().starts_with(note));
            assert!(w.try_find_by_label("Play").is_none());
            let media = &app.read(cx).media;
            assert_eq!(media.viewer, Some(ViewerAt::Description(0)));
            assert_eq!(media.playback_pulls, 0);
            assert_eq!(media.store.as_ref().unwrap().playback_reserved(), 0);
            w.press("escape", cx);
            w.render_frame(cx);
            revealed(w, 0);
        });
        assert_eq!(blobs.images.lock().unwrap().len(), 1);
        assert!(blobs.reads.lock().unwrap().is_empty());
    }
}

#[gpui_kit::test]
fn equal_sized_pictures_keep_independent_verdicts_across_both_viewers(cx: &mut TestAppContext) {
    use crate::design::ViewerAtlas;
    use std::{cell::RefCell, rc::Rc};
    let blobs = Arc::new(Blobs::default());
    let body = format!("{CANVAS}\n\n{CANVAS}");
    let (app, v) = open_review(cx, pair(&body), blobs.clone(), crate::media::RETAINED_BYTES);
    click_load(v);
    settle(v);
    let attempts = Rc::new(RefCell::new(Vec::new()));
    let seen = attempts.clone();
    v.update(|w, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        let blocked = store.ready(&ImageKey::Description(0)).unwrap().image.id;
        let before = store.ready(&key(a, Side::Left)).unwrap().image.id;
        cx.set_global(ViewerAtlas(Rc::new(move |image| {
            if image.id == blocked || image.id == before {
                seen.borrow_mut().push(image.id);
                return false;
            }
            true
        })));
        app.read(cx).context_selector.clone().focus(w, cx);
        w.render_frame(cx);
        first_picture(w, cx);
        w.press("enter", cx);
    });
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        assert!(store.presentation(&ImageKey::Description(0)).failed());
        assert!(!store.presentation(&ImageKey::Description(1)).failed());
        for side in [Side::Left, Side::Right] {
            assert!(!store.presentation(&key(a, side)).failed());
        }
        assert_eq!(attempts.borrow().len(), 1);
        w.press("escape", cx);
        app.read(cx).media.before_focus.clone().focus(w, cx);
        w.render_frame(cx);
        w.press("enter", cx);
    });
    settle(v);
    v.simulate_keystrokes("right escape shift-tab end");
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        for side in [Side::Left, Side::Right] {
            assert!(store.presentation(&key(a, side)).failed());
        }
        assert!(a.media.comparison_output().is_none());
        assert!(!store.presentation(&ImageKey::Description(1)).failed());
        assert!(w.has_image_atlas_entry(&store.ready(&ImageKey::Description(1)).unwrap().image));
        assert_eq!(attempts.borrow().len(), 2);
        cx.remove_global::<ViewerAtlas>();
    });
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn pending_blend_refreshes_with_the_panel_and_switches_without_rereading(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let mut next = pair(CANVAS).snapshot;
    let (app, v) = open_review(
        cx,
        pair(CANVAS),
        blobs.clone(),
        crate::media::RETAINED_BYTES,
    );
    click_load(v);
    settle(v);
    let holds = v.update(|_, cx| crate::media::hold_decode_slots(cx));
    v.simulate_keystrokes("tab right right tab right");
    settle(v);
    let (epoch, old) = app.read_with(v, |a, _| a.media.comparison_job());
    next.patch.files[1].image_proof = None;
    refresh_pr(v, &app, &blobs, next);
    settle(v);
    let one = texture_bytes(320, 200);
    let pending = app.read_with(v, |a, _| {
        let (new_epoch, pending) = a.media.comparison_job();
        assert!(old.cancelled() && !pending.cancelled());
        assert_ne!(epoch, new_epoch);
        assert_eq!(a.media.comparison_percent(), 51);
        assert_eq!(a.media.store.as_ref().unwrap().retained(), 3 * one);
        pending
    });
    app.read_with(v, |a, _| {
        assert_eq!(a.browser.visible_files.first(), Some(&selected_file(a)))
    });
    v.simulate_keystrokes("]");
    settle(v);
    assert!(pending.cancelled());
    drop(holds);
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        assert!(a.diff_focus.is_focused(w));
        assert_eq!(
            selected_file(a),
            a.active.as_ref().unwrap().snapshot.patch.files[1].id
        );
        assert!(a.media.comparison_output().is_none());
        assert_eq!(a.media.store.as_ref().unwrap().retained(), 3 * one);
    });
    v.simulate_keystrokes("[");
    settle(v);
    v.simulate_keystrokes("tab end");
    settle(v);
    let mask = v.update(|w, cx| {
        let media = &app.read(cx).media;
        let mask = media.comparison_output().unwrap();
        assert!(w.has_image_atlas_entry(&mask));
        assert_eq!(media.store.as_ref().unwrap().retained(), 4 * one);
        mask
    });
    let mut lost = pair("![Next](https://images.example.org/b)").snapshot;
    lost.patch.files[0].image_proof = None;
    refresh_pr(v, &app, &blobs, lost);
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        assert!(!w.has_image_atlas_entry(&mask));
        assert!(a.media.comparison_output().is_none());
        assert_eq!(a.media.store.as_ref().unwrap().retained(), 0);
        assert!(a.diff_focus.is_focused(w));
    });
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn a_dialog_returns_to_the_slider_only_if_the_refreshed_pair_survives(cx: &mut TestAppContext) {
    use crate::commands::Command;
    for lost in [false, true] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open_review(
            cx,
            pair(CANVAS),
            blobs.clone(),
            crate::media::RETAINED_BYTES,
        );
        click_load(v);
        settle(v);
        v.simulate_keystrokes("tab right right tab right");
        settle(v);
        let opener = v.update(|w, cx| {
            let opener = w.focused(cx).unwrap();
            assert_eq!(app.read(cx).media.comparison_percent(), 51);
            app.update(cx, |a, cx| a.command(Command::Palette, w, cx));
            opener
        });
        settle(v);
        let mut next = pair(CANVAS).snapshot;
        if lost {
            next.patch.files[0].image_proof = None;
        }
        refresh_pr(v, &app, &blobs, next);
        settle(v);
        assert_eq!(blobs.images.lock().unwrap().len(), 1);
        v.update(|w, cx| {
            assert!(app.read(cx).panel_focus.contains_focused(w, cx));
            w.press("escape", cx);
            w.render_frame(cx);
            if lost {
                assert!(app.read(cx).diff_focus.is_focused(w));
                w.press("]", cx);
                let a = app.read(cx);
                assert_eq!(
                    selected_file(a),
                    a.active.as_ref().unwrap().snapshot.patch.files[1].id
                );
            } else {
                assert!(opener.is_focused(w));
                w.press("right", cx);
                assert_eq!(app.read(cx).media.comparison_percent(), 52);
            }
        });
        settle(v);
        assert_eq!(blobs.images.lock().unwrap().len(), 2);
        assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    }
}

#[gpui_kit::test]
fn a_description_viewer_cannot_authorize_the_underlying_file(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, CANVAS, blobs.clone());
    let action = v.debug_bounds("load-images").unwrap().center();
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("enter", cx);
        w.render_frame(cx);
        assert_eq!(app.read(cx).media.viewer, Some(ViewerAt::Description(0)));
        // Even a misdirected activation must not grant the file permission.
        app.read(cx).media.load_focus.clone().focus(w, cx);
        w.render_frame(cx);
        w.press("space", cx);
        app.read(cx).media.viewer_focus.clone().focus(w, cx);
    });
    v.simulate_click(action, Default::default());
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        assert!(!a.media.store.as_ref().unwrap().allowed(&selected_file(a)));
        assert!(a.media.description.as_ref().unwrap().visible.is_empty());
        assert_eq!(a.media.viewer, Some(ViewerAt::Description(0)));
        w.press("escape", cx);
    });
    settle(v);
    assert!(blobs.reads.lock().unwrap().is_empty());
    click_load(v);
    settle(v);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn rejected_files_keep_facts_after_eviction_without_another_read_or_paint(cx: &mut TestAppContext) {
    use crate::design::{MediaSide, RejectPaint};
    use crate::media::{a11y_label, facts_line, format_bytes, kind, sentence};
    let one = texture_bytes(320, 200);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open_review(cx, pair(""), blobs.clone(), 3 * one);
    click_load(v);
    settle(v);
    v.update(|w, cx| {
        cx.set_global(RejectPaint(Default::default()));
        w.render_frame(cx);
        assert_eq!(cx.remove_global::<RejectPaint>().0.into_inner().len(), 1);
    });
    v.simulate_keystrokes("]");
    settle(v);
    click_load(v);
    settle(v);
    // Difference occupies the third slot, so neither rejected texture can survive.
    v.simulate_keystrokes("tab end");
    settle(v);
    v.update(|_, cx| {
        let m = &app.read(cx).media;
        assert!(m.comparison_output().is_some());
        assert_eq!(m.store.as_ref().unwrap().retained(), 3 * one);
        cx.set_global(RejectPaint(Default::default()));
    });
    v.simulate_keystrokes("[");
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        assert_eq!(store.retained(), 2 * one);
        for (side, shown) in [
            (Side::Left, MediaSide::Before),
            (Side::Right, MediaSide::After),
        ] {
            let state = store.state(&key(a, side)).unwrap();
            let bytes = format_bytes(PNG.len() as u64);
            let facts = format!("320 × 200 · {bytes}");
            assert_eq!(facts_line(state), Some(facts));
            assert_eq!(kind(state), Some("PNG"));
            let reason = sentence(state, shown, "shot-0.png").unwrap();
            assert!(reason.contains("device"));
            let label = a11y_label(shown, "shot-0.png", state);
            assert!(label.contains("320 by 200") && label.contains(&bytes));
            assert!(label.contains("PNG") && label.contains(&reason));
            assert_eq!(
                w.find(("image-side", side as usize)).label(),
                Some(label.as_str())
            );
        }
        assert!(cx.remove_global::<RejectPaint>().0.into_inner().is_empty());
    });
    assert!(v.debug_bounds("Size change: 0 B").is_some());
    assert_eq!(blobs.reads.lock().unwrap().len(), 4);
}

#[gpui_kit::test]
fn rejected_description_stays_failed_after_pressure_and_return(cx: &mut TestAppContext) {
    use crate::design::RejectPaint;
    let one = texture_bytes(320, 200);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open_review(cx, pair(CANVAS), blobs.clone(), 3 * one);
    v.update(|w, cx| {
        cx.set_global(RejectPaint(Default::default()));
        w.render_frame(cx);
        assert_eq!(cx.remove_global::<RejectPaint>().0.into_inner().len(), 1);
    });
    click_load(v);
    settle(v);
    for keys in ["tab end", "]", "["] {
        v.simulate_keystrokes(keys);
        settle(v);
        let state = app.read_with(v, |a, _| {
            a.media
                .store
                .as_ref()
                .unwrap()
                .state(&ImageKey::Description(0))
                .cloned()
        });
        assert!(matches!(state, Some(ImageState::Failed(reason)) if reason.contains("device")));
    }
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn onion_falls_back_to_before_when_only_one_result_fits(cx: &mut TestAppContext) {
    let one = texture_bytes(320, 200);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open_review(cx, pair(CANVAS), blobs.clone(), 3 * one);
    click_load(v);
    settle(v);
    for keys in ["tab right right tab", "right"] {
        let holds = v.update(|_, cx| crate::media::hold_decode_slots(cx));
        v.simulate_keystrokes(keys);
        settle(v);
        assert!(v.debug_bounds("Updating… Showing 0% After.").is_some());
        assert!(v.debug_bounds("comparison-mat").is_some());
        v.update(|w, cx| {
            let a = app.read(cx);
            let store = a.media.store.as_ref().unwrap();
            assert_eq!(store.retained(), 3 * one);
            assert!(a.media.comparison_output().is_none());
            assert!(w.has_image_atlas_entry(&store.ready(&key(a, Side::Left)).unwrap().image));
        });
        drop(holds);
        settle(v);
        assert!(app.read_with(v, |a, _| a.media.comparison_output().is_some()));
    }
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn pressure_drops_the_old_blend_before_visible_pictures(cx: &mut TestAppContext) {
    let one = texture_bytes(320, 200);
    let blobs = Arc::new(Blobs::default());
    let body = "![Canvas](https://images.example.org/a)\n\n".repeat(2);
    let (app, v) = open_review(cx, pair(&body), blobs.clone(), 5 * one);
    for i in 0..2usize {
        v.update(|w, cx| w.click(("description-action", i), cx));
        settle(v);
    }
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
    click_load(v);
    settle(v);
    v.simulate_keystrokes("tab right right tab");
    settle(v);
    let old = app.read_with(v, |a, _| a.media.comparison_output().unwrap());
    let holds = v.update(|_, cx| crate::media::hold_decode_slots(cx));
    v.simulate_keystrokes("right right right");
    settle(v);
    v.update(|w, cx| {
        let m = &app.read(cx).media;
        assert_eq!(m.comparison_serial(), 2);
        assert_eq!(m.store.as_ref().unwrap().retained(), 5 * one);
        assert!(!w.has_image_atlas_entry(&old));
        for i in 0..2 {
            assert!(matches!(m.image_state(i), Some(ImageState::Ready(_))));
        }
    });
    drop(holds);
    settle(v);
    assert!(v.debug_bounds("Showing 53% After.").is_some());
    app.read_with(v, |a, _| {
        assert_eq!(a.media.comparison_serial(), 3);
        assert_eq!(a.media.store.as_ref().unwrap().retained(), 5 * one);
        for i in 0..2 {
            assert!(matches!(a.media.image_state(i), Some(ImageState::Ready(_))));
        }
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn pressure_keeps_a_picture_that_finishes_during_blend_replacement(cx: &mut TestAppContext) {
    let one = texture_bytes(320, 200);
    let blobs = Arc::new(Blobs::default());
    let body = "![Canvas](https://images.example.org/a)";
    let (app, v) = open_review(cx, pair(body), blobs.clone(), 4 * one);
    click_load(v);
    settle(v);
    v.simulate_keystrokes("tab right right tab");
    settle(v);
    let old = app.read_with(v, |a, _| a.media.comparison_output().unwrap());
    let [first, second] = v.update(|w, cx| {
        assert!(w.has_image_atlas_entry(&old));
        let slots = crate::media::hold_decode_slots(cx);
        w.click(("description-action", 0usize), cx);
        slots
    });
    settle(v);
    // Queue a permit holder behind the picture but ahead of the replacement
    // so we can inspect the first completion before the blend publishes.
    let next = v.update(|_, cx| crate::media::hold_next_decode_slot(cx));
    settle(v);
    let mode = v.debug_bounds("wrapped-segment-2").unwrap().center();
    v.simulate_click(mode, Default::default());
    v.simulate_keystrokes("tab right");
    settle(v);
    assert!(v.debug_bounds("Updating… Showing 50% After.").is_some());
    assert!(blobs.images.lock().unwrap().is_empty());
    drop(first);
    settle(v);
    let picture = v.update(|w, cx| {
        let m = &app.read(cx).media;
        assert_eq!(m.comparison_serial(), 2);
        assert!(!m.comparison_job().1.cancelled());
        let store = m.store.as_ref().unwrap();
        assert_eq!(store.retained(), 4 * one);
        assert_eq!(store.in_flight(), 0);
        assert!(!w.has_image_atlas_entry(&old));
        store.ready(&ImageKey::Description(0)).unwrap().image.id
    });
    assert!(v.debug_bounds("Updating… Showing 0% After.").is_some());
    v.simulate_keystrokes("right");
    settle(v);
    app.read_with(v, |a, _| {
        assert_eq!(a.media.comparison_serial(), 2);
        let store = a.media.store.as_ref().unwrap();
        assert_eq!(store.retained(), 4 * one);
        assert_eq!(
            store.ready(&ImageKey::Description(0)).unwrap().image.id,
            picture
        );
    });
    drop((second, next));
    settle(v);
    assert!(v.debug_bounds("Showing 52% After.").is_some());
    v.update(|w, cx| {
        let m = &app.read(cx).media;
        assert_eq!(m.comparison_serial(), 3);
        let store = m.store.as_ref().unwrap();
        assert_eq!(store.retained(), 4 * one);
        let ready = store.ready(&ImageKey::Description(0)).unwrap();
        assert_eq!(ready.image.id, picture);
        assert!(w.has_image_atlas_entry(&ready.image));
        assert!(!w.has_image_atlas_entry(&old));
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn pressure_keeps_the_same_pictures_across_image_and_text_steps(cx: &mut TestAppContext) {
    let one = texture_bytes(320, 200);
    let blobs = Arc::new(Blobs::default());
    let mut body = "<img width='320' height='80' src='https://images.example.org/a'>\n\n".repeat(5);
    body.push_str(&"More notes.\n\n".repeat(50));
    let mut review = pair(&body);
    for path in ["text-a", "text-b"] {
        let patch = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+new\n"
        );
        review.snapshot.patch.files.extend(
            parse_patch(patch.as_bytes(), Default::default())
                .unwrap()
                .files,
        );
    }
    let (app, v) = open_review(cx, review, blobs.clone(), 3 * one);
    v.simulate_resize(size(px(1360.), px(900.)));
    settle(v);
    for i in 0..4usize {
        v.update(|w, cx| w.click(("description-action", i), cx));
        settle(v);
    }
    assert_eq!(blobs.images.lock().unwrap().len(), 4);
    let winners = |v: &mut VisualTestContext| {
        app.read_with(v, |a, _| {
            assert_eq!(a.media.description.as_ref().unwrap().visible, [0, 1, 2, 3]);
            (0..4)
                .filter_map(|i| match a.media.image_state(i) {
                    Some(ImageState::Ready(r)) => Some((i, r.image.id)),
                    Some(ImageState::Failed(reason)) if reason.contains("memory") => None,
                    state => panic!("unexpected picture: {state:?}"),
                })
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(winners(v).len(), 3);
    click_load(v);
    settle(v);
    v.simulate_keystrokes("shift-j");
    settle(v);
    click_load(v);
    settle(v);
    let reads = || blobs.images.lock().unwrap().len();
    let mut extra_reads = Vec::new();
    for (index, count) in [(1, 1), (3, 3)] {
        if index == 3 {
            for _ in 0..2 {
                v.simulate_keystrokes("shift-j");
                settle(v);
            }
        }
        let shown = winners(v);
        assert_eq!(shown.len(), count);
        let before = reads();
        for keys in ["shift-k", "shift-j"].repeat(3) {
            v.simulate_keystrokes(keys);
            settle(v);
            app.read_with(v, |a, _| {
                let expected = index - usize::from(keys == "shift-k");
                assert_eq!(selected_file(a), a.browser.visible_files[expected]);
            });
            assert_eq!(winners(v), shown, "{keys} at {index}");
        }
        extra_reads.push(reads() - before);
    }
    assert_eq!(extra_reads, [0, 0], "image steps, then text steps");
    assert_eq!(
        reads(),
        8,
        "four approvals and two releases of two textures"
    );
    let shown = winners(v);
    let before = reads();
    for dy in [-4000., 4000.] {
        v.update(|w, cx| {
            w.scroll(
                "overview-scroll-description",
                ScrollDelta::Pixels(point(px(0.), px(dy))),
                cx,
            )
        });
        settle(v);
    }
    assert_eq!(winners(v), shown);
    app.read_with(v, |a, _| {
        let d = a.media.description.as_ref().unwrap();
        let log = blobs.images.lock().unwrap();
        assert_eq!(
            &log[before..],
            std::slice::from_ref(&d.image(3).unwrap().picture.source)
        );
        assert!(!log.contains(&d.image(4).unwrap().picture.source));
    });

    // Returning to the loaded file pins both sides. Leaving it for text
    // makes those two textures available to the displaced pictures again.
    for _ in 0..2 {
        v.simulate_keystrokes("shift-k");
        settle(v);
    }
    let pair_reads = || blobs.reads.lock().unwrap().len();
    for _ in 0..3 {
        let (pictures, sides) = (reads(), pair_reads());
        assert_eq!(winners(v).len(), 1);
        v.simulate_keystrokes("shift-j");
        settle(v);
        assert_eq!(winners(v).len(), 3);
        assert_eq!((reads() - pictures, pair_reads() - sides), (2, 0));
        v.simulate_keystrokes("shift-k");
        settle(v);
        assert_eq!(winners(v).len(), 1);
        assert_eq!((reads() - pictures, pair_reads() - sides), (2, 2));
    }
}

#[gpui_kit::test]
fn derived_pressure_retries_only_after_the_result_releases_space(cx: &mut TestAppContext) {
    let one = texture_bytes(320, 200);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open_review(cx, pair(CANVAS), blobs.clone(), 3 * one);
    click_load(v);
    settle(v);
    let thumbnail = v.update(|w, cx| {
        let store = app.read(cx).media.store.as_ref().unwrap();
        let image = store
            .ready(&ImageKey::Description(0))
            .unwrap()
            .image
            .clone();
        assert!(w.has_image_atlas_entry(&image));
        image
    });
    for keys in ["tab end", "left", "home", "end"] {
        v.simulate_keystrokes(keys);
        settle(v);
        v.update(|w, cx| {
            let a = app.read(cx);
            let store = a.media.store.as_ref().unwrap();
            assert_eq!(store.retained(), 3 * one);
            assert_eq!(a.media.comparison_output().is_some(), keys != "home");
            if keys == "home" {
                assert!(matches!(a.media.image_state(0), Some(ImageState::Ready(_))));
                assert_eq!(store.live(), 3);
            } else {
                assert!(matches!(
                    a.media.image_state(0),
                    Some(ImageState::Failed(_))
                ));
                assert_eq!(store.live(), 2);
            }
            assert!(!w.has_image_atlas_entry(&thumbnail));
            assert_eq!(
                blobs.images.lock().unwrap().len(),
                if matches!(keys, "home" | "end") { 2 } else { 1 }
            );
        });
    }
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    v.simulate_keystrokes("]");
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        let restored = store.ready(&ImageKey::Description(0)).unwrap();
        assert!(w.has_image_atlas_entry(&restored.image));
        assert_eq!(store.in_flight(), 0);
        assert!(store.retained() <= 3 * one);
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 3);
}
