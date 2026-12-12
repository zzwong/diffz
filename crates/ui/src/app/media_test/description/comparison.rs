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
            for key in ["right", "space", ".", "r"] {
                w.press(key, cx);
            }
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
fn derived_pressure_retires_only_the_visible_thumbnail_and_does_not_retry(cx: &mut TestAppContext) {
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
            assert_eq!(store.retained(), if keys == "home" { 2 } else { 3 } * one);
            assert_eq!(a.media.comparison_output().is_some(), keys != "home");
            assert!(matches!(
                a.media.image_state(0),
                Some(ImageState::Failed(_))
            ));
            assert!(!w.has_image_atlas_entry(&thumbnail));
            assert_eq!(store.live(), 2);
        });
    }
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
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
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
}
