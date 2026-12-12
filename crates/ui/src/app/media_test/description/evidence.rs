use super::*;
use gpui_kit::{MouseButton, Role};

const PANEL: &str = "overview-scroll-evidence";
const PAIR: &str =
    "![Before](https://images.example.org/same)\n\n![After](https://images.example.org/same)";

fn evidence(app: &Entity<Workbench>, v: &mut VisualTestContext) {
    v.update(|w, cx| {
        w.press("left", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Evidence);
    });
    settle(v);
}

fn visible(w: &Window, index: usize) {
    let viewport = w.find(PANEL).bounds();
    let mat = w.find(("description-image", index));
    let ring = mat.bounds().dilate(px(3.));
    assert_eq!(w.find(("description-item", index)).focused(), Some(true));
    assert!(
        mat.visible() && viewport.intersect(&ring) == ring,
        "{ring:?} not in {viewport:?}"
    );
}

#[gpui_kit::test]
fn evidence_pairs_share_only_the_approved_occurrence_and_return_focus(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, PAIR, blobs.clone());
    evidence(&app, v);
    let reads = || blobs.images.lock().unwrap().len();
    assert_eq!(reads(), 0);
    v.update(|w, cx| {
        assert_eq!(app.read(cx).kind_count(ContextKind::Evidence), Some(3));
        assert!(
            w.find(("pair-hint", 0usize))
                .label()
                .unwrap()
                .contains("Load")
        );
        for _ in 0..3 {
            w.press("tab", cx);
        }
        visible(w, 0);
        w.press("space", cx);
    });
    settle(v);
    assert_eq!(reads(), 1);
    v.update(|w, cx| {
        visible(w, 0);
        w.press("enter", cx);
        assert!(app.read(cx).media.viewer_focus.is_focused(w));
        assert_eq!(w.find("viewer-image").role(), Some(Role::Image));
        w.press("escape", cx);
        w.press("tab", cx);
        w.press("tab", cx);
        visible(w, 1);
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(reads(), 2);
    for pointer in [false, true] {
        v.update(|w, cx| {
            visible(w, 1);
            assert_eq!(
                w.find(("pair-hint", 0usize)).label(),
                Some("Open either image to compare both.")
            );
            if pointer {
                w.click(("description-image", 1usize), cx);
            } else {
                w.press("space", cx);
            }
            w.render_frame(cx);
            assert!(app.read(cx).media.viewer_focus.is_focused(w));
            let before = w.find(("pair-picture", 0usize));
            let after = w.find(("pair-picture", 1usize));
            assert_eq!(before.role(), Some(Role::Image));
            assert!(before.visible() && after.visible());
            assert!(before.bounds().right() < after.bounds().left());
            for key in ["right", "r", ".", "space"] {
                w.press(key, cx);
            }
            assert!(w.find(("pair-picture", 1usize)).visible());
            w.press("escape", cx);
            w.render_frame(cx);
            visible(w, 1);
            let opener = w.find(("description-image", 1usize));
            assert_eq!(opener.role(), Some(Role::Button));
            assert_eq!(opener.label(), Some("Open Before and After · 2. After"));
        });
    }
    assert_eq!(reads(), 2);
    assert!(blobs.reads.lock().unwrap().is_empty());
    let first = v.update(|w, cx| {
        let texture = app.read(cx).media.picture_preview(1).unwrap().image.id;
        w.press("shift-tab", cx);
        w.press("enter", cx);
        texture
    });
    settle(v);
    v.update(|w, cx| {
        revealed(w, 1);
        assert_eq!(
            app.read(cx).media.picture_preview(1).unwrap().image.id,
            first
        );
    });
    assert_eq!(reads(), 2);
    refresh_pr(
        v,
        &app,
        &blobs,
        review(&PAIR.replace("same", "new")).snapshot,
    );
    settle(v);
    evidence(&app, v);
    assert_eq!(reads(), 2);
    v.update(|w, cx| {
        assert!(app.read(cx).media.picture_preview(1).is_none());
        assert!(w.find(("description-action", 1usize)).visible());
    });
}

#[gpui_kit::test]
fn evidence_unavailable_partners_leave_single_openers_and_no_comparison_hint(
    cx: &mut TestAppContext,
) {
    for bad in [0usize, 1] {
        for blocked in [true, false] {
            let blobs = Arc::new(Blobs::default());
            let mut hosts = ["images.example.org/ok"; 2];
            hosts[bad] = if blocked {
                "localhost/blocked"
            } else {
                "example.org/refused"
            };
            let body = format!(
                "![Before](https://{})\n\n![After](https://{})",
                hosts[0], hosts[1]
            );
            let (app, v) = open(cx, &body, blobs.clone());
            evidence(&app, v);
            let good = 1 - bad;
            v.update(|w, cx| {
                assert!(w.try_find(("pair-hint", 0usize)).is_none());
                assert!(w.try_find(("description-load", bad)).is_none());
                w.click(("description-load", good), cx);
            });
            settle(v);
            v.update(|w, cx| {
                let button = w.find(("description-image", good));
                assert_eq!(button.role(), Some(Role::Button));
                assert!(!button.label().unwrap().contains("and After"));
                w.press("enter", cx);
                assert!(w.find("viewer-image").visible());
                w.press("escape", cx);
                visible(w, good);
            });
            assert_eq!(
                blobs.images.lock().unwrap().len(),
                if blocked { 1 } else { 2 }
            );
        }
    }
}

#[gpui_kit::test]
fn evidence_nested_competitors_leave_two_singles_without_extra_reads(cx: &mut TestAppContext) {
    for extra in [
        "[![After](https://example.org/c)](https://example.org)",
        "- ![Other](https://example.org/d)",
    ] {
        let blobs = Arc::new(Blobs::default());
        let body = format!(
            "## Before\n\n![x](https://example.org/a)\n\n## After\n\n![x](https://example.org/b)\n\n{extra}"
        );
        let (app, v) = open(cx, &body, blobs.clone());
        evidence(&app, v);
        v.update(|w, cx| {
            assert_eq!(app.read(cx).kind_count(ContextKind::Evidence), Some(3));
            assert!(w.try_find(("pair-hint", 1usize)).is_none());
            for i in [1usize, 3] {
                w.click(("description-image", i), cx);
                assert!(w.find("viewer-image").visible());
                w.press("escape", cx);
            }
        });
        settle(v);
        assert_eq!(blobs.images.lock().unwrap().len(), 2);
    }
}

#[gpui_kit::test]
fn evidence_scroll_replaces_demand_and_quick_close_drops_queued_reads(cx: &mut TestAppContext) {
    let holds = cx.update(crate::media::hold_decode_slots);
    let blobs = Arc::new(Blobs::default());
    let body = "![Repeated](https://example.org/a)\n\n".repeat(32);
    let (app, v) = open(cx, &body, blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| w.press("end", cx));
    settle(v);
    drop(holds);
    settle(v);
    v.update(|_, cx| {
        let a = app.read(cx);
        assert_eq!(a.kind_count(ContextKind::Evidence), Some(33));
        let d = a.media.description.as_ref().unwrap();
        let reads = blobs.images.lock().unwrap();
        assert!((1..=4).contains(&reads.len()));
        assert!(reads.contains(&d.image(31).unwrap().picture.source));
        assert!(!reads.contains(&d.image(0).unwrap().picture.source));
    });
    let reads = blobs.images.lock().unwrap().len();
    let holds = v.update(|w, cx| {
        let holds = crate::media::hold_decode_slots(cx);
        w.press("home", cx);
        holds
    });
    settle(v);
    v.update(|w, cx| {
        assert_eq!(app.read(cx).media.store.as_ref().unwrap().in_flight(), 2);
        w.press("escape", cx);
        assert!(!app.read(cx).inspector_visible);
    });
    drop(holds);
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), reads);
}

#[gpui_kit::test]
fn evidence_scroll_and_source_navigation_reveal_the_actual_target(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = "![Repeated](https://images.example.org/a)\n\n".repeat(18);
    let (app, v) = open(cx, &body, blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| {
        assert_eq!(app.read(cx).kind_count(ContextKind::Evidence), Some(19));
        for _ in 0..3 {
            w.press("tab", cx);
        }
        for (key, i) in [("tab", 1usize), ("shift-tab", 0)] {
            w.press("end", cx);
            assert!(!w.find(("description-image", 0usize)).visible());
            w.press(key, cx);
            let link = w.find(("evidence-source", 1usize));
            assert!(link.visible() && link.focused() == Some(true));
            w.press("end", cx);
            w.press(key, cx);
            visible(w, i);
        }
        w.press("end", cx);
        w.click(("evidence-source", 17usize), cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Description);
        let destination = w.find(("description-item", 17usize));
        assert_eq!(destination.focused(), Some(true));
        let bounds = destination.bounds().dilate(px(3.));
        assert_eq!(
            w.find("overview-scroll-description")
                .bounds()
                .intersect(&bounds),
            bounds
        );
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
    v.update(|w, cx| {
        w.press("left", cx);
        w.press("end", cx);
        w.render_frame(cx);
        assert_eq!(
            w.find(("description-image", 17usize)).role(),
            Some(Role::Button)
        );
        assert!(w.find(("description-action", 16usize)).visible());
    });
}

#[gpui_kit::test]
fn evidence_hidden_picture_source_cannot_switch_panels(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &format!("{PAIR}\n\n").repeat(5), blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| {
        w.press("tab", cx);
        w.press("tab", cx);
        let first = ("evidence-source", 0usize);
        assert_eq!(w.find(first).focused(), Some(true));
        w.press("end", cx);
        assert!(!w.find(first).visible());
        w.press("space", cx);
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Evidence);
        assert!(!w.find(first).visible());
        assert_eq!(w.find(first).focused(), Some(false));
        w.press("home", cx);
        assert!(w.find(first).visible());
    });
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn evidence_hidden_file_source_preserves_filter_and_wheel_position(cx: &mut TestAppContext) {
    for held in [false, true] {
        let blobs = Arc::new(Blobs::default());
        let mut opened = review("");
        opened.snapshot = crate::media::tests::hosted(&["one.png", "two.png"]);
        opened.snapshot.overview.description = Some(format!("{PAIR}\n\n").repeat(4));
        let other = opened.snapshot.patch.files[1].id.clone();
        let (app, v) = open_review(cx, opened, blobs.clone(), crate::media::RETAINED_BYTES);
        evidence(&app, v);
        let file = ("evidence-file", 1usize);
        v.update(|w, cx| {
            app.update(cx, |a, cx| {
                a.filter_input.update(cx, |i, cx| i.set_value("one", w, cx));
                a.filter_files(cx);
            });
            for _ in 0..19 {
                w.press("tab", cx);
            }
            assert!(w.find(file).visible() && w.find(file).focused() == Some(true));
            if held {
                geometry::down(w, cx, "enter", false);
            }
            w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(3000.))), cx);
        });
        settle(v);
        v.update(|w, cx| {
            assert!(!w.find(file).visible() && w.find(file).focused() == Some(true));
            if held {
                geometry::up(w, cx, "enter");
            } else {
                w.press("enter", cx);
            }
            w.render_frame(cx);
            let a = app.read(cx);
            assert_ne!(selected_file(a), other);
            assert!(!a.browser.visible_files.contains(&other));
            assert!(!w.find(file).visible());
            assert!(w.find(("evidence-source", 0usize)).visible());
        });
        assert!(blobs.reads.lock().unwrap().is_empty());
    }
}

#[gpui_kit::test]
fn evidence_file_links_reveal_filtered_collapsed_sources_without_consent(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let mut opened = review("");
    opened.snapshot = crate::media::tests::hosted(&["one.png", "art/two.png", "art/three.png"]);
    let target = opened.snapshot.patch.files[1].id.clone();
    let (app, v) = open_review(cx, opened, blobs.clone(), crate::media::RETAINED_BYTES);
    evidence(&app, v);
    v.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.browser.collapsed.insert("art".into());
            a.filter_input
                .update(cx, |input, cx| input.set_value("one", w, cx));
            a.filter_files(cx);
            assert!(!a.browser.visible_files.contains(&target));
        });
        for _ in 0..3 {
            w.press("tab", cx);
        }
        assert_eq!(w.find(("evidence-file", 1usize)).focused(), Some(true));
        w.press("enter", cx);
        w.render_frame(cx);
        let a = app.read(cx);
        assert_eq!(selected_file(a), target);
        assert!(
            a.browser
                .rows
                .iter()
                .any(|r| r.file.as_ref() == Some(&target))
        );
        assert!(a.diff_focus.is_focused(w));
        let destination = w.find("image-consent");
        assert_eq!(destination.focused(), Some(true));
        assert_eq!(destination.role(), Some(Role::Group));
        assert_eq!(destination.label(), Some("Image previews for art/two.png"));
        w.press("tab", cx);
        assert!(app.read(cx).media.load_focus.is_focused(w));
    });
    assert!(blobs.reads.lock().unwrap().is_empty());
    v.update(|w, cx| w.press("enter", cx));
    settle(v);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    v.update(|w, cx| w.click(("evidence-file", 0usize), cx));
    settle(v);
    assert!(v.debug_bounds("load-images").is_some());
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn evidence_from_comparison_by_mouse_uses_the_destination_widths(cx: &mut TestAppContext) {
    from_comparison(cx, true);
}

#[gpui_kit::test]
fn evidence_from_comparison_by_keyboard_uses_the_destination_widths(cx: &mut TestAppContext) {
    from_comparison(cx, false);
}

fn from_comparison(cx: &mut TestAppContext, mouse: bool) {
    for (files, room) in [(400., false), (300., true)] {
        let blobs = Arc::new(Blobs::default());
        let mut opened = review("");
        opened.snapshot = crate::media::tests::hosted(&["scene.png", "second.png"]);
        opened.snapshot.title = "first".into();
        let second = opened.snapshot.patch.files[1].id.clone();
        let (app, v) = open_review(cx, opened, blobs.clone(), crate::media::RETAINED_BYTES);
        v.simulate_resize(size(px(1360.), px(900.)));
        v.update(|w, c| {
            app.update(c, |a, c| {
                a.files_visible = true;
                a.preferred_widths.files = files;
                a.preferred_widths.overview = 400.;
                c.notify();
            });
            w.render_frame(c);
        });
        click_load(v);
        settle(v);
        v.update(|w, c| app.update(c, |a, c| a.choose_kind(ContextKind::Evidence, w, c)));
        v.simulate_resize(size(px(900.), px(620.)));
        settle(v);
        v.update(|w, c| {
            let a = app.read(c);
            assert_eq!((a.files_width, a.overview_width), (288., 280.));
            let link = ("evidence-file", 1usize);
            if mouse {
                w.click(link, c);
            } else {
                for _ in 0..3 {
                    w.press("tab", c);
                }
                assert_eq!(w.find(link).focused(), Some(true));
                w.press("enter", c);
            }
        });
        settle(v);
        v.update(|w, c| {
            let a = app.read(c);
            assert_eq!(selected_file(a), second);
            assert_eq!(a.inspector_visible, room);
            assert_eq!(a.files_width, files);
            assert!(w.find("image-consent").visible());
            w.press("tab", c);
            assert!(app.read(c).media.load_focus.is_focused(w));
        });
        let right = px(if room { 500. } else { 900. });
        for selector in ["image-redirects", "load-images"] {
            let bounds = v.debug_bounds(selector).unwrap();
            assert!(bounds.left() >= px(files) && bounds.right() <= right);
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(620.));
        }
        assert_eq!(blobs.reads.lock().unwrap().len(), 2);
        v.update(|w, c| w.press("enter", c));
        settle(v);
        assert_eq!(blobs.reads.lock().unwrap().len(), 4);
        v.simulate_resize(size(px(1360.), px(900.)));
        v.update(|w, c| {
            app.update(c, |a, c| {
                a.inspector_visible = true;
                c.notify();
            });
            w.render_frame(c);
            let a = app.read(c);
            assert_eq!((a.files_width, a.overview_width), (files, 400.));
        });
    }
}

#[gpui_kit::test]
fn evidence_makes_room_for_the_file_disclosure(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, "", blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.files_visible = true;
            a.preferred_widths.files = 400.;
            a.preferred_widths.overview = 400.;
            cx.notify();
        });
        w.render_frame(cx);
        assert!(!app.read(cx).has_disclosure_room(w));
        w.click(("evidence-file", 0usize), cx);
        w.render_frame(cx);
        assert!(w.find("image-consent").visible());
        w.press("tab", cx);
        assert!(app.read(cx).media.load_focus.is_focused(w));
    });
    assert!(blobs.reads.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn evidence_omits_movies_without_joining_across_them(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = "![Before](https://images.example.org/a)\n\n![After](https://images.example.org/demo.MOV?size=1)\n\n![Other](https://images.example.org/b)\n\nhttps://example.org/demo.mp4";
    let (app, v) = open(cx, body, blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| {
        let a = app.read(cx);
        assert_eq!(a.kind_count(ContextKind::Evidence), Some(3));
        let description = a.media.description.as_ref().unwrap();
        assert_eq!(description.pictures.as_deref(), Some([0, 2].as_slice()));
        assert_eq!(description.pair(0), None);
        assert!(w.find(("evidence-source", 2usize)).visible());
    });
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn a_video_card_separates_pictures_without_becoming_an_evidence_source(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let video = "https://user-images.githubusercontent.com/42/sunset.mp4";
    let body = PAIR.replace("\n\n", &format!("\n\n{video}\n\n"));
    let (app, v) = open(cx, &body, blobs.clone());
    let offset = body.find(video).unwrap();
    v.update(|w, _| assert!(w.find(("video-open", offset)).visible()));
    evidence(&app, v);
    v.update(|w, cx| {
        let a = app.read(cx);
        let description = a.media.description.as_ref().unwrap();
        assert_eq!(a.kind_count(ContextKind::Evidence), Some(3));
        assert_eq!(description.pictures.as_deref(), Some([0, 2].as_slice()));
        assert_eq!(description.pair(0), None);
        assert!(w.find(("evidence-source", 2usize)).visible());
        w.click(("evidence-source", 2usize), cx);
    });
    settle(v);
    v.update(|w, cx| {
        assert_eq!(app.read(cx).shown_kind(), ContextKind::Description);
        assert_eq!(w.find(("description-item", 2usize)).focused(), Some(true));
        assert!(w.find(("description-action", 2usize)).visible());
    });
    assert!(blobs.images.lock().unwrap().is_empty());
    assert!(blobs.reads.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn evidence_movie_suffixes_are_path_only(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = [
        "a.M2Ts?raw=1",
        "b.mPe#frame",
        "c.MPE?x=.png",
        "d.m2ts",
        "movie-m2ts?name=.mpe",
        "uuid",
        "still.PNG?film=.MOV",
    ]
    .map(|path| format!("![Movie](https://images.example.org/{path})"))
    .join("\n\n");
    let (app, v) = open(cx, &body, blobs.clone());
    evidence(&app, v);
    v.update(|_, cx| {
        let d = app.read(cx).media.description.as_ref().unwrap();
        assert_eq!(d.pictures.as_deref(), Some([4, 5, 6].as_slice()));
    });
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn evidence_expired_source_dialog_returns_to_a_visible_selector(cx: &mut TestAppContext) {
    use crate::commands::Command;
    for command in [
        Command::Keys,
        Command::Palette,
        Command::Open,
        Command::Preview,
        Command::Recent,
        Command::Themes,
    ] {
        for body in [PAIR, "plain", "![Other](https://images.example.org/a)"] {
            let blobs = Arc::new(Blobs::default());
            let (app, v) = open(cx, PAIR, blobs.clone());
            evidence(&app, v);
            v.update(|w, cx| {
                w.press("tab", cx);
                w.press("tab", cx);
                assert_eq!(w.find(("evidence-source", 0usize)).focused(), Some(true));
                app.update(cx, |a, cx| a.command(command, w, cx));
            });
            settle(v);
            refresh_pr(v, &app, &blobs, review(body).snapshot);
            settle(v);
            v.update(|w, cx| {
                assert!(app.read(cx).panel_focus.contains_focused(w, cx));
                w.press("escape", cx);
                check_selector(&app, w, cx);
            });
            assert!(blobs.images.lock().unwrap().is_empty());
        }
    }
}

fn check_selector(app: &Entity<Workbench>, w: &mut Window, cx: &mut gpui_kit::App) {
    w.render_frame(cx);
    let selector = w.find("context-selector");
    assert!(app.read(cx).context_selector.is_focused(w));
    assert_eq!(selector.label(), Some("Evidence"));
    assert_eq!(selector.role(), Some(Role::Button));
    assert!(selector.visible() && w.last_input_was_keyboard());
    w.press("enter", cx);
    assert!(app.read(cx).context_menu);
    w.press("escape", cx);
    w.press("tab", cx);
    w.press("tab", cx);
    assert_eq!(w.find(PANEL).focused(), Some(true));
}

#[gpui_kit::test]
fn evidence_file_dialog_follows_the_file_not_its_row(cx: &mut TestAppContext) {
    use crate::commands::Command;
    for (index, command) in [
        (0usize, Command::Keys),
        (1, Command::Keys),
        (0, Command::Open),
        (1, Command::Palette),
    ] {
        let blobs = Arc::new(Blobs::default());
        let mut opened = review("");
        opened.snapshot = crate::media::tests::hosted(&["first.png", "second.png", "third.png"]);
        let mut next = opened.snapshot.clone();
        next.patch.files[0].image_proof = None;
        let (app, v) = open_review(cx, opened, blobs.clone(), crate::media::RETAINED_BYTES);
        evidence(&app, v);
        v.update(|w, cx| {
            for _ in 0..index + 2 {
                w.press("tab", cx);
            }
            assert_eq!(w.find(("evidence-file", index)).focused(), Some(true));
            app.update(cx, |a, cx| a.command(command, w, cx));
        });
        settle(v);
        refresh_pr(v, &app, &blobs, next);
        settle(v);
        v.update(|w, cx| {
            assert!(app.read(cx).panel_focus.contains_focused(w, cx));
            w.press("escape", cx);
            w.render_frame(cx);
            if index == 0 {
                check_selector(&app, w, cx);
            }
            let row = w.find(("file-source", 0usize));
            assert_eq!(w.find(("evidence-file", 0usize)).focused(), Some(true));
            assert_eq!(row.role(), Some(Role::Button));
            assert_eq!(row.label(), Some("second.png"));
            let ring = row.bounds().dilate(px(3.));
            assert_eq!(w.find(PANEL).bounds().intersect(&ring), ring);
            w.press("enter", cx);
            w.render_frame(cx);
            assert_eq!(
                w.find("image-consent").label(),
                Some("Image previews for second.png")
            );
        });
        assert!(blobs.reads.lock().unwrap().is_empty());
    }
}

#[gpui_kit::test]
fn evidence_tall_same_alt_actions_name_side_and_occurrence(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let img = "<img width='310' height='720' alt='Screen' src='https://images.example.org/same'>";
    let body = format!("## Before\n\n{img}\n\n## After\n\n{img}\n\n## More\n\n{img}\n\n{img}");
    let (app, v) = open(cx, &body, blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| {
        w.press("tab", cx);
        for (i, name, identity) in [
            (1usize, "1. Before · Screen", "1. Before"),
            (3, "2. After · Screen", "2. After"),
            (5, "3. Screen", "Image 3"),
            (6, "4. Screen", "Image 4"),
        ] {
            w.press("tab", cx);
            assert_eq!(w.find(("picture-source", i)).label(), Some(name));
            w.press("tab", cx);
            let load = w.find(("description-load", i));
            assert_eq!(
                load.label(),
                Some(format!("Load {name} from images.example.org").as_str())
            );
            let caption = w.find(("description-identity", i));
            assert_eq!(caption.label(), Some(identity));
            let prompt = caption.bounds().union(&load.bounds().dilate(px(3.)));
            assert_eq!(w.find(PANEL).bounds().intersect(&prompt), prompt);
        }
    });
    assert!(blobs.images.lock().unwrap().is_empty());
    v.update(|w, cx| {
        w.scroll(PANEL, ScrollDelta::Pixels(point(px(0.), px(-90.))), cx);
        assert!(!w.find(("evidence-source", 6usize)).visible());
        assert!(
            w.find(("description-image", 6usize)).bounds().top() < w.find(PANEL).bounds().top()
        );
        w.press("enter", cx);
    });
    settle(v);
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn evidence_empty_is_not_a_pending_projection(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let mut opened = review("plain");
    opened.snapshot.patch.files.clear();
    let (app, v) = open_review(cx, opened, blobs.clone(), crate::media::RETAINED_BYTES);
    evidence(&app, v);
    v.update(|w, cx| {
        assert_eq!(app.read(cx).kind_count(ContextKind::Evidence), Some(0));
        assert_eq!(
            w.find("evidence-empty").label(),
            Some("This review has no images.")
        );
        app.update(cx, |a, _| {
            a.media.description = Some(crate::media::Description::new())
        });
        w.render_frame(cx);
        assert_eq!(app.read(cx).kind_count(ContextKind::Evidence), None);
        assert_eq!(
            w.find("evidence-loading").label(),
            Some("Looking for images…")
        );
    });
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn evidence_last_heading_uses_unprojected_competition_without_extra_requests(
    cx: &mut TestAppContext,
) {
    let blobs = Arc::new(Blobs::default());
    let img = "![](https://images.example.org/same)\n\n";
    let body = format!("{}## Before\n\n{img}## After\n\n{img}{img}", img.repeat(30));
    let (app, v) = open(cx, &body, blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| {
        let d = app.read(cx).media.description.as_ref().unwrap();
        assert_eq!(d.pictures.as_ref().unwrap().len(), 32);
        assert_eq!(d.pair(31), None);
        w.press("end", cx);
        assert_eq!(
            w.find(("picture-source", 31usize)).label(),
            Some("31. Before")
        );
        assert_eq!(
            w.find(("picture-source", 33usize)).label(),
            Some("32. After")
        );
    });
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn evidence_and_description_wheel_round_trips_require_a_fresh_press(cx: &mut TestAppContext) {
    for panel in [PANEL, "overview-scroll-description"] {
        for keyboard in [false, true] {
            let blobs = Arc::new(Blobs::default());
            let body = "![Same](https://images.example.org/same)\n\n".repeat(10);
            let (app, v) = open(cx, &body, blobs.clone());
            if panel == PANEL {
                evidence(&app, v);
            }
            let button = ("description-action", 0usize);
            let at = v.update(|w, cx| {
                if panel == PANEL {
                    for _ in 0..3 {
                        w.press("tab", cx);
                    }
                } else {
                    first_picture(w, cx);
                }
                w.find(button).bounds().center()
            });
            if keyboard {
                v.update(|w, cx| geometry::down(w, cx, "space", false));
            } else {
                v.simulate_mouse_down(at, MouseButton::Left, Default::default());
            }
            for delta in [-900., 900.] {
                v.update(|w, cx| {
                    w.scroll(panel, ScrollDelta::Pixels(point(px(0.), px(delta))), cx)
                });
                settle(v);
                v.update(|w, _| assert_eq!(w.find(button).visible(), delta > 0.));
            }
            v.update(|w, _| assert_eq!(w.find(button).bounds().center(), at));
            if keyboard {
                v.update(|w, cx| {
                    geometry::down(w, cx, "space", true);
                    geometry::up(w, cx, "space");
                });
            } else {
                v.simulate_mouse_up(at, MouseButton::Left, Default::default());
            }
            settle(v);
            assert!(
                blobs.images.lock().unwrap().is_empty(),
                "{panel}, keyboard={keyboard}"
            );
            v.update(|w, cx| {
                if keyboard {
                    w.press("space", cx);
                } else {
                    w.click(button, cx);
                }
            });
            settle(v);
            assert_eq!(blobs.images.lock().unwrap().len(), 1);
        }
    }
}

#[gpui_kit::test]
fn evidence_host_edge_covered_on_enter_requires_a_fresh_press(cx: &mut TestAppContext) {
    check_host_edge_obstruction(cx, false);
}

#[gpui_kit::test]
fn evidence_host_edge_covered_while_holding_enter_cancels_the_press(cx: &mut TestAppContext) {
    check_host_edge_obstruction(cx, true);
}

fn check_host_edge_obstruction(cx: &mut TestAppContext, already_pressed: bool) {
    let blobs = Arc::new(Blobs::default());
    let pair = PAIR.replace("images.example.org", "www.screenshots.example.org");
    let (app, v) = open(cx, &format!("{pair}\n\n{pair}"), blobs.clone());
    evidence(&app, v);
    v.update(|w, cx| {
        for _ in 0..7 {
            w.press("tab", cx);
        }
        let i = 2usize;
        visible(w, i);
        let identity = w.find(("description-identity", i));
        assert_eq!(identity.label(), Some("3. Before"));
        let action = w
            .find(("description-action", i))
            .bounds()
            .dilate(crate::design::SPACE_4);
        let host = w.find(("description-host", i)).bounds();
        // Cover only the part of the host that extends past both other children.
        let mut edge = host;
        edge.size.width = (identity.bounds().union(&action).left() - host.left()) / 2.;
        assert!(edge.size.width > px(0.));
        let tip = crate::design::watch_tip(w, cx);
        if already_pressed {
            geometry::down(w, cx, "enter", false);
            tip.set(Some(edge));
            w.refresh();
            w.render_frame(cx);
            tip.set(None);
            geometry::up(w, cx, "enter");
        } else {
            tip.set(Some(edge));
            w.press("enter", cx);
            tip.set(None);
        }
    });
    settle(v);
    v.update(|w, cx| {
        let d = app.read(cx).media.description.as_ref().unwrap();
        assert!(!d.image(2).unwrap().consent);
        assert!(blobs.images.lock().unwrap().is_empty());
        visible(w, 2);
        w.press("enter", cx);
    });
    settle(v);
    v.update(|_, cx| {
        let d = app.read(cx).media.description.as_ref().unwrap();
        let chosen = d.image(2).unwrap();
        assert!(chosen.consent);
        assert!(!d.image(0).unwrap().consent);
        assert_eq!(
            blobs.images.lock().unwrap().as_slice(),
            std::slice::from_ref(&chosen.picture.source)
        );
    });
}

#[gpui_kit::test]
fn evidence_file_disclosure_cannot_be_clipped_mid_press(cx: &mut TestAppContext) {
    for keyboard in [false, true] {
        let blobs = Arc::new(Blobs::default());
        let (app, v) = open(cx, PAIR, blobs.clone());
        let at = v.debug_bounds("load-images").unwrap().center();
        if keyboard {
            v.update(|w, cx| {
                app.read(cx).media.load_focus.clone().focus(w, cx);
                geometry::down(w, cx, "enter", false);
            });
        } else {
            v.simulate_mouse_down(at, MouseButton::Left, Default::default());
        }
        v.simulate_resize(size(px(900.), px(140.)));
        settle(v);
        v.simulate_resize(size(px(900.), px(620.)));
        settle(v);
        assert_eq!(v.debug_bounds("load-images").unwrap().center(), at);
        if keyboard {
            v.update(|w, cx| geometry::up(w, cx, "enter"));
        } else {
            v.simulate_mouse_up(at, MouseButton::Left, Default::default());
        }
        settle(v);
        assert!(blobs.reads.lock().unwrap().is_empty());
        if keyboard {
            v.update(|w, cx| w.press("enter", cx));
        } else {
            click_load(v);
        }
        settle(v);
        assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    }
}

#[gpui_kit::test]
fn evidence_round_trip_during_a_press_cannot_approve_the_returned_prompt(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let body = "![Same](https://images.example.org/same)\n\n".repeat(9);
    let (app, v) = open(cx, &body, blobs.clone());
    evidence(&app, v);
    let button = ("description-action", 0usize);
    let at = v.update(|w, cx| {
        for _ in 0..3 {
            w.press("tab", cx);
        }
        w.find(button).bounds().center()
    });
    for refresh in [false, true] {
        v.simulate_mouse_down(at, MouseButton::Left, Default::default());
        if refresh {
            refresh_pr(v, &app, &blobs, review(&body).snapshot);
        } else {
            v.update(|w, cx| {
                w.press("end", cx);
                assert!(!w.find(button).visible());
                w.press("home", cx);
            });
        }
        settle(v);
        v.update(|w, _| assert_eq!(w.find(button).bounds().center(), at));
        v.simulate_mouse_up(at, MouseButton::Left, Default::default());
        settle(v);
        assert!(blobs.images.lock().unwrap().is_empty());
    }
    v.update(|w, cx| w.click(button, cx));
    settle(v);
    v.update(|w, cx| {
        let d = app.read(cx).media.description.as_ref().unwrap();
        assert_eq!(
            blobs.images.lock().unwrap().as_slice(),
            &[d.image(0).unwrap().picture.source.clone()]
        );
        assert!(!d.image(1).unwrap().allowed());
        w.press("enter", cx);
        assert!(app.read(cx).media.viewer_focus.is_focused(w));
    });
    refresh_pr(v, &app, &blobs, review(&body).snapshot);
    settle(v);
    v.update(|w, cx| {
        let a = app.read(cx);
        assert!(a.media.viewer.is_none());
        assert!(
            !a.media
                .description
                .as_ref()
                .unwrap()
                .image(0)
                .unwrap()
                .allowed()
        );
        assert!(w.find(button).visible());
        check_selector(&app, w, cx);
    });
    assert_eq!(blobs.images.lock().unwrap().len(), 1);
}

#[gpui_kit::test]
fn evidence_file_press_cannot_authorize_another_file_or_a_refresh(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let mut opened = review("");
    opened.snapshot = crate::media::tests::hosted(&["a.png", "b.png"]);
    let next = opened.snapshot.clone();
    let id = next.patch.files[1].id.clone();
    let (app, v) = open_review(cx, opened, blobs.clone(), crate::media::RETAINED_BYTES);
    evidence(&app, v);
    for refresh in [false, true] {
        let at = v.debug_bounds("load-images").unwrap().center();
        v.simulate_mouse_down(at, MouseButton::Left, Default::default());
        if refresh {
            refresh_pr(v, &app, &blobs, next.clone());
        } else {
            v.update(|_, cx| app.update(cx, |a, cx| a.select_file(id.clone(), cx)));
        }
        settle(v);
        assert_eq!(at, v.debug_bounds("load-images").unwrap().center());
        v.simulate_mouse_up(at, MouseButton::Left, Default::default());
        settle(v);
        assert!(blobs.reads.lock().unwrap().is_empty());
    }
    click_load(v);
    settle(v);
    let reads = blobs.reads.lock().unwrap();
    assert_eq!(reads.len(), 2);
    for side in [Side::Left, Side::Right] {
        assert!(reads.contains(&("b.png".into(), side)));
    }
}

#[gpui_kit::test]
fn evidence_file_press_cannot_survive_a_cover(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, PAIR, blobs.clone());
    evidence(&app, v);
    let at = v.debug_bounds("load-images").unwrap().center();
    v.simulate_mouse_down(at, MouseButton::Left, Default::default());
    v.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.command(crate::commands::Command::Keys, w, cx);
            a.command(crate::commands::Command::Cancel, w, cx);
        });
    });
    settle(v);
    v.simulate_mouse_up(at, MouseButton::Left, Default::default());
    settle(v);
    assert!(blobs.reads.lock().unwrap().is_empty());
    click_load(v);
    settle(v);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn evidence_covered_clipped_and_stale_presses_never_authorize(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (app, v) = open(cx, &format!("{PAIR}\n\n").repeat(5), blobs.clone());
    evidence(&app, v);
    let at = v.update(|w, cx| {
        for _ in 0..3 {
            w.press("tab", cx);
        }
        w.press("end", cx);
        w.press("enter", cx);
        w.render_frame(cx);
        visible(w, 0);
        geometry::down(w, cx, "enter", true);
        geometry::up(w, cx, "enter");
        geometry::down(w, cx, "space", false);
        w.press("f1", cx);
        w.press("escape", cx);
        geometry::up(w, cx, "space");
        w.find(("description-action", 0usize)).bounds().center()
    });
    v.simulate_mouse_down(at, MouseButton::Left, Default::default());
    v.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.choose_kind(ContextKind::Description, w, cx);
            a.choose_kind(ContextKind::Evidence, w, cx);
        });
    });
    settle(v);
    v.simulate_mouse_up(at, MouseButton::Left, Default::default());
    settle(v);
    assert!(blobs.images.lock().unwrap().is_empty());
    assert!(blobs.reads.lock().unwrap().is_empty());
}
