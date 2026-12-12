use super::*;
use crate::media::OpenedReviews;
use gpui_kit::Role;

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
            assert_eq!(opener.label(), Some("Open Canvas"));
        });
    }
}
