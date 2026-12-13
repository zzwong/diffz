mod comparison;
mod evidence;
mod foreground;
mod geometry;
mod mixed;
mod posters;
mod reading;
mod refresh;
mod video;
use super::*;
use crate::review_panels::ContextKind;
use gpui_kit::{ScrollDelta, Task, Window, point, px, size};

fn review(body: &str) -> Opened {
    let mut snapshot = crate::media::tests::hosted(&["shot.png"]);
    snapshot.overview.description = Some(body.into());
    Opened {
        snapshot,
        drafts: vec![],
        view: SavedView::default(),
    }
}

fn settle(visual: &mut VisualTestContext) {
    for _ in 0..4 {
        visual.update(|window, cx| window.render_frame(cx));
        visual.run_until_parked();
    }
}

fn open<'a>(
    cx: &'a mut TestAppContext,
    body: &str,
    blobs: Arc<Blobs>,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    open_review(cx, review(body), blobs, crate::media::RETAINED_BYTES)
}

fn open_review(
    cx: &mut TestAppContext,
    review: Opened,
    blobs: Arc<Blobs>,
    limit: u64,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (app, v) = crate::app::rich_ownership_test::rooted_workbench(cx);
    v.update(|w, cx| {
        w.activate_window();
        crate::commands::bind(cx);
    });
    v.simulate_resize(size(px(900.), px(620.)));
    v.update(|w, cx| {
        app.update(cx, |app, cx| {
            app.services = blobs;
            app.media.limit = limit;
            app.install(review, vec![], cx);
            app.preferred_widths.overview = 280.;
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Description, w, cx);
        })
    });
    settle(v);
    (app, v)
}

fn first_picture(w: &mut Window, cx: &mut gpui_kit::App) {
    w.press("tab", cx); // Close
    for _ in 0..3 {
        w.press("tab", cx);
        assert_eq!(w.find("review-summary").focused(), Some(true));
    }
    w.press("tab", cx);
    assert_eq!(w.find(("description-item", 0usize)).focused(), Some(true));
}

fn revealed(window: &Window, index: usize) {
    let viewport = window.find("overview-scroll-description").bounds();
    let image = window.find(("description-image", index));
    assert_eq!(image.focused(), Some(true), "{:?}", image.path());
    let ring = image.bounds().dilate(px(3.));
    assert!(
        image.visible() && viewport.intersect(&ring) == ring,
        "{ring:?} outside {viewport:?}"
    );
}

#[gpui_kit::test]
fn description_tab_reveals_each_occurrence_and_escape_restores_the_visible_opener(
    cx: &mut TestAppContext,
) {
    let blobs = Arc::new(Blobs::default());
    let body = format!(
        "{}![Last canvas](https://example.org/last)",
        "<img width='320' height='200' src='https://example.org/demo' alt='Canvas'>\n\n".repeat(8)
    );
    let (app, v) = open(cx, &body, blobs.clone());
    let reads = || blobs.images.lock().unwrap().len();
    assert!((1..=3).contains(&reads()), "{} initial requests", reads());
    v.update(|w, cx| {
        first_picture(w, cx);
        revealed(w, 0);
        w.scroll(
            "overview-scroll-description",
            ScrollDelta::Pixels(point(px(0.), px(-2000.))),
            cx,
        );
    });
    settle(v);
    assert!(reads() < 9);
    v.update(|w, cx| {
        assert!(!w.find(("description-image", 0usize)).visible());
        assert!(w.find(("description-image", 8usize)).visible());
        let last = &app
            .read(cx)
            .media
            .description
            .as_ref()
            .unwrap()
            .image(8)
            .unwrap()
            .picture;
        assert!(blobs.images.lock().unwrap().contains(&last.source));
        w.press("tab", cx);
        revealed(w, 1);
        w.press("enter", cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert!(app.read(cx).media.viewer_focus.is_focused(w));
        w.press("right", cx);
        w.scroll(
            "overview-scroll-description",
            ScrollDelta::Pixels(point(px(0.), px(-800.))),
            cx,
        );
        assert!(app.read(cx).media.viewer_focus.is_focused(w));
        w.press("escape", cx);
        w.render_frame(cx);
        revealed(w, 1);
        w.scroll(
            "overview-scroll-description",
            ScrollDelta::Pixels(point(px(0.), px(-800.))),
            cx,
        );
        w.press("shift-tab", cx);
        revealed(w, 0);
    });
    for _ in 0..8 {
        v.update(|w, cx| w.press("tab", cx));
        settle(v);
    }
    v.update(|w, cx| {
        revealed(w, 8);
        w.press("enter", cx);
        assert!(app.read(cx).media.viewer_focus.is_focused(w));
        w.press("escape", cx);
        w.render_frame(cx);
        revealed(w, 8);
        let opener = w.find(("description-image", 8usize));
        assert_eq!(opener.role(), Some(gpui_kit::Role::Button));
        assert_eq!(opener.label(), Some("Open Last canvas"));
    });
}

#[gpui_kit::test]
fn description_reveals_load_and_the_larger_focused_picture(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = "![Canvas](https://images.example.org/a)\n\n".repeat(8);
    let (_, v) = open(cx, &body, blobs.clone());
    v.update(|w, cx| {
        first_picture(w, cx);
        for _ in 0..6 {
            w.press("tab", cx);
        }
        let viewport = w.find("overview-scroll-description").bounds();
        let prompt = w.find(("description-image", 6usize)).bounds();
        assert_eq!(viewport.intersect(&prompt), prompt);
        assert_eq!(prompt.size.height, px(88.));
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    v.update(|w, _| {
        assert!(w.find(("description-image", 6usize)).bounds().size.height > px(150.));
        revealed(w, 6);
    });
}

#[gpui_kit::test]
fn fitted_viewers_suspend_panel_reads_until_escape(cx: &mut TestAppContext) {
    for file_viewer in [false, true] {
        let blobs = Arc::new(Blobs::default());
        let body = format!(
            "<img width='320' height='200' src='https://images.example.org/a' alt='Canvas'>\n\n{}",
            "<img width='320' height='200' src='https://example.org/b' alt='Other'>\n\n".repeat(8)
        );
        let (app, v) = open(cx, &body, blobs.clone());
        if file_viewer {
            click_load(v);
            settle(v);
            assert_eq!(blobs.reads.lock().unwrap().len(), 2);
            v.update(|w, cx| app.read(cx).context_selector.clone().focus(w, cx));
        }
        v.update(|w, cx| {
            first_picture(w, cx);
            w.press("enter", cx);
        });
        settle(v);
        let reads = || blobs.images.lock().unwrap().len();
        let before = reads();
        assert!((2..=4).contains(&before));
        let opener = v.update(|w, cx| {
            revealed(w, 0);
            let opener = app
                .read(cx)
                .media
                .description
                .as_ref()
                .unwrap()
                .image(0)
                .unwrap()
                .focus
                .clone();
            if file_viewer {
                app.update(cx, |app, cx| {
                    let file = app.viewport.as_ref().unwrap().borrow().file.clone();
                    app.open_viewer(file, Side::Right, w, cx);
                });
            } else {
                w.press("enter", cx);
            }
            opener
        });
        settle(v);
        v.simulate_resize(size(px(1360.), px(1040.)));
        settle(v);
        v.update(|w, _| w.activate_window());
        v.deactivate_window();
        v.update(|w, _| w.activate_window());
        v.update(|w, cx| {
            // Enter was pressed in the other window. Only its repeats reach us.
            assert!(geometry::down(w, cx, "enter", true));
            assert!(geometry::down(w, cx, "enter", true));
            geometry::up(w, cx, "enter");
        });
        settle(v);
        assert_eq!(reads(), before);
        v.update(|w, cx| {
            let media = &app.read(cx).media;
            assert!(media.viewer_focus.is_focused(w));
            assert!(media.description.as_ref().unwrap().visible.is_empty());
            assert!(matches!(media.image_state(0), Some(ImageState::Ready(_))));
            w.press("escape", cx);
        });
        settle(v);
        assert!(reads() > before);
        v.update(|w, cx| {
            let d = app.read(cx).media.description.as_ref().unwrap();
            assert!(d.image(0).unwrap().consent);
            assert_eq!(d.visible.len(), reads());
            if !file_viewer {
                assert!(opener.is_focused(w));
                revealed(w, 0);
                assert_eq!(
                    w.find(("description-image", 0usize)).label(),
                    Some("Open Canvas")
                );
            }
        });
    }
}

#[gpui_kit::test]
fn fitted_viewer_cancels_panel_work_before_the_next_frame(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, "Initial text", blobs.clone());
    click_load(v);
    settle(v);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    let holds = v.update(|_, cx| crate::media::hold_decode_slots(cx));
    let body = "![Canvas](https://example.org/a)\n\n".repeat(12);
    refresh_pr(v, &app, &blobs, review(&body).snapshot);
    settle(v);
    v.update(|w, cx| {
        // Leave a new measurement to be delivered after the viewer opens.
        w.scroll(
            "overview-scroll-description",
            ScrollDelta::Pixels(point(px(0.), px(-1800.))),
            cx,
        );
        w.render_frame(cx);
        assert!(w.find(("description-image", 11usize)).visible());
        app.update(cx, |app, cx| {
            assert_eq!(app.media.store.as_ref().unwrap().in_flight(), 2);
            let file = app.viewport.as_ref().unwrap().borrow().file.clone();
            app.open_viewer(file, Side::Left, w, cx);
            assert!(app.media.description.as_ref().unwrap().visible.is_empty());
        });
        let app = app.clone();
        w.defer(cx, move |_, cx| {
            let d = app.read(cx).media.description.as_ref().unwrap();
            assert!(d.visible.is_empty(), "stale prepaint restored demand");
        });
    });
    drop(holds);
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|w, cx| {
        assert_eq!(app.read(cx).media.store.as_ref().unwrap().in_flight(), 0);
        w.press("escape", cx);
    });
    settle(v);
    assert!(!blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn description_hidden_panel_drops_transport_waiting_for_a_shared_slot(cx: &mut TestAppContext) {
    let holds = cx.update(crate::media::hold_decode_slots);
    let blobs = Arc::new(Blobs::default());
    let body = "![Canvas](https://example.org/a)\n\n".repeat(8);
    let (app, v) = open(cx, &body, blobs.clone());
    v.update(|w, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(app.media.store.as_ref().unwrap().in_flight(), 2);
            app.choose_kind(ContextKind::Checks, w, cx);
        })
    });
    settle(v);
    drop(holds);
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|_, cx| assert_eq!(app.read(cx).media.store.as_ref().unwrap().in_flight(), 0));
}

#[gpui_kit::test]
fn description_consent_is_per_occurrence_and_expires_on_same_snapshot_refresh(
    cx: &mut TestAppContext,
) {
    let blobs = Arc::new(Blobs::default());
    let body = "![Canvas](https://images.example.org/a)\n\n![Second](https://images.example.org/a)";
    let (app, v) = open(cx, body, blobs.clone());
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|w, cx| {
        first_picture(w, cx);
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    let replacement = review(&body.replace("Canvas", "New"));
    v.update(|w, cx| {
        revealed(w, 0);
        app.update(cx, |app, cx| {
            let active = app.active.as_mut().unwrap();
            assert_eq!(active.snapshot.id, replacement.snapshot.id);
            active.view_ack = active.view.revision;
            app.open_pending(
                OpenRequest::Fixture("F18".into()),
                true,
                Some((Cancellation::default(), Task::ready(Ok(replacement)))),
                cx,
            );
        });
    });
    settle(v);
    v.update(|w, cx| {
        let app = app.read(cx);
        assert!(app.context_selector.is_focused(w));
        assert_eq!(app.media.live(), 0);
        assert_eq!(
            app.media
                .description
                .as_ref()
                .unwrap()
                .image(0)
                .unwrap()
                .name(),
            "New"
        );
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}
