use super::*;
use crate::media::ViewerAt;

const PROMPT: &str = "![Canvas](https://images.example.org/a)";

#[gpui_kit::test]
fn hiding_the_window_withdraws_only_panel_demand_and_interrupts_load(cx: &mut TestAppContext) {
    use gpui_kit::WindowVisibility;
    let holds = cx.update(crate::media::hold_decode_slots);
    let blobs = Arc::new(Blobs::default());
    let body = format!("{PROMPT}\n\n![Second](https://example.org/b)");
    let (app, v) = open(cx, &body, blobs.clone());
    click_load(v);
    settle(v);
    v.update(|w, cx| {
        app.read(cx).context_selector.clone().focus(w, cx);
        w.render_frame(cx);
        first_picture(w, cx);
        geometry::down(w, cx, "enter", false);
        assert_eq!(app.read(cx).media.store.as_ref().unwrap().in_flight(), 2);
    });
    v.simulate_visibility_change(WindowVisibility::Hidden);
    drop(holds);
    v.run_until_parked();
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.simulate_visibility_change(WindowVisibility::Visible);
    settle(v);
    v.update(|w, cx| {
        geometry::up(w, cx, "enter");
        let d = app.read(cx).media.description.as_ref().unwrap();
        assert!(!d.image(0).unwrap().consent);
        assert_eq!(d.visible, [1]);
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
    v.update(|w, _| revealed(w, 0));
}

#[gpui_kit::test]
fn changed_proof_replaces_the_queued_pair_without_losing_the_panel(cx: &mut TestAppContext) {
    let holds = cx.update(crate::media::hold_decode_slots);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, PROMPT, blobs.clone());
    click_load(v);
    settle(v);
    let mut next = review("![New](https://example.org/new)").snapshot;
    let file = &mut next.patch.files[0];
    file.image_proof = Some(diffz_core::patch::ImageProof::new(
        &next.id, &file.id, true, None,
    ));
    refresh_pr(v, &app, &blobs, next);
    settle(v);
    assert!(blobs.reads.lock().unwrap().is_empty());
    drop(holds);
    settle(v);
    assert_eq!(
        *blobs.reads.lock().unwrap(),
        [("shot.png".into(), Side::Right)]
    );
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    v.update(|_, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        assert!(store.allowed(&selected_file(a)));
        assert_eq!(store.in_flight(), 0);
        assert!(matches!(
            store.state(&key(a, Side::Left)),
            Some(ImageState::Failed(_))
        ));
        assert!(store.ready(&key(a, Side::Right)).is_some());
        assert!(store.ready(&ImageKey::Description(0)).is_some());
    });
}

#[gpui_kit::test]
fn body_refresh_preserves_the_file_viewer_but_never_shares_consent(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, PROMPT, blobs.clone());
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    assert!(blobs.reads.lock().unwrap().is_empty());
    click_load(v);
    settle(v);
    let still = v.update(|w, cx| {
        app.read(cx).media.before_focus.clone().focus(w, cx);
        w.render_frame(cx);
        w.press("enter", cx);
        let a = app.read(cx);
        assert_eq!(viewer_sides(a), (Side::Left, Side::Left));
        a.media
            .store
            .as_ref()
            .unwrap()
            .ready(&key(a, Side::Left))
            .unwrap()
            .image
            .id
    });
    let mut replacement = review(&PROMPT.replace("images", "next")).snapshot;
    replacement.comments.push(ThreadComment {
        id: 7,
        root_id: 7,
        path: "shot.png".into(),
        side: None,
        line: None,
        start_line: None,
        start_side: None,
        gitlab_refs: None,
        file_level: Some(true),
        body: "Looks good.".into(),
        author: "Demo".into(),
        commit_id: "c".repeat(40),
        created_at: None,
    });
    refresh_pr(v, &app, &blobs, replacement.clone());
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        assert!(a.media.viewer_focus.is_focused(w));
        assert_eq!(viewer_sides(a), (Side::Left, Side::Left));
        assert_eq!(a.kind_count(ContextKind::Comments), Some(1));
        let store = a.media.store.as_ref().unwrap();
        assert_eq!(store.live(), 2);
        assert_eq!(store.ready(&key(a, Side::Left)).unwrap().image.id, still);
        assert!(store.allowed(&selected_file(a)));
        assert!(
            !a.media
                .description
                .as_ref()
                .unwrap()
                .image(0)
                .unwrap()
                .consent
        );
        w.press("escape", cx);
        assert!(app.read(cx).media.before_focus.is_focused(w));
    });
    settle(v);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    v.update(|w, cx| {
        app.read(cx).context_selector.clone().focus(w, cx);
        w.render_frame(cx);
        first_picture(w, cx);
        assert_eq!(
            w.find(("description-image", 0usize)).label(),
            Some("Canvas from next.example.org")
        );
        w.press("space", cx);
    });
    settle(v);
    v.update(|w, cx| {
        revealed(w, 0);
        w.press("enter", cx);
        for key in ["left", "right", "space", ".", "r"] {
            w.press(key, cx);
        }
        let media = &app.read(cx).media;
        assert_eq!(media.viewer, Some(ViewerAt::Description(0)));
        assert_eq!(media.playback_pulls, 0);
        assert_eq!(media.store.as_ref().unwrap().playback_reserved(), 0);
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    replacement.patch.files[0].image_proof = None;
    refresh_pr(v, &app, &blobs, replacement);
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        assert!(a.context_selector.is_focused(w));
        assert!(a.media.viewer.is_none());
        let store = a.media.store.as_ref().unwrap();
        assert_eq!(store.live(), 0);
        assert!(!store.allowed(&selected_file(a)));
    });
    refresh_pr(v, &app, &blobs, review(PROMPT).snapshot);
    settle(v);
    assert!(v.debug_bounds("load-images").is_some());
    assert_eq!(blobs.images.lock().unwrap().len(), 2);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn queued_file_pair_survives_replacing_a_busy_description_at_the_same_id(cx: &mut TestAppContext) {
    let holds = cx.update(crate::media::hold_decode_slots);
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(
        cx,
        &"![Old](https://example.org/old)\n\n".repeat(5),
        blobs.clone(),
    );
    click_load(v);
    settle(v);
    v.update(|_, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        assert_eq!(store.in_flight(), 2);
        for side in [Side::Left, Side::Right] {
            assert_eq!(store.state(&key(a, side)), Some(&ImageState::Pending));
        }
    });
    refresh_pr(
        v,
        &app,
        &blobs,
        review("![New](https://example.org/new)").snapshot,
    );
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    assert!(blobs.reads.lock().unwrap().is_empty());
    drop(holds);
    settle(v);
    v.update(|_, cx| {
        let a = app.read(cx);
        let store = a.media.store.as_ref().unwrap();
        assert_eq!(store.in_flight(), 0);
        assert_eq!(store.live(), 3);
        for side in [Side::Left, Side::Right] {
            assert!(store.ready(&key(a, side)).is_some());
        }
        let d = a.media.description.as_ref().unwrap();
        assert_eq!(d.image(0).unwrap().name(), "New");
        assert_eq!(d.image(0).unwrap().natural, Some((320, 200)));
        assert_eq!(
            blobs.images.lock().unwrap().as_slice(),
            std::slice::from_ref(&d.image(0).unwrap().picture.source)
        );
    });
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}
