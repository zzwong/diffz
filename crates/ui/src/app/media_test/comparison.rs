use super::*;
use gpui_kit::{KeyUpEvent, Keystroke, px, size};

fn narrow(cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    narrow_with(cx, "first", 2)
}

fn narrow_with(
    cx: &mut TestAppContext,
    title: &str,
    count: usize,
) -> (Entity<Workbench>, VisualTestContext) {
    narrow_files(cx, title, &names("shot", count))
}

fn narrow_files(
    cx: &mut TestAppContext,
    title: &str,
    files: &[String],
) -> (Entity<Workbench>, VisualTestContext) {
    narrow_with_blobs(cx, title, files, Arc::new(Blobs::default()))
}

fn narrow_with_blobs(
    cx: &mut TestAppContext,
    title: &str,
    files: &[String],
    blobs: Arc<Blobs>,
) -> (Entity<Workbench>, VisualTestContext) {
    let (window, view) = workbench(cx, blobs);
    cx.update(crate::commands::bind);
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        window.activate_window();
        view.update(cx, |app, cx| {
            app.install(local(title, files), vec![], cx);
            app.files_visible = true;
            app.preferred_widths.files = 220.;
            app.inspector_visible = true;
            app.preferred_widths.overview = 280.;
        });
        window.render_frame(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        view.read(cx).diff_focus.clone().focus(window, cx);
        window.render_frame(cx);
    });
    cx.simulate_keystrokes("tab");
    (view, cx)
}

#[gpui_kit::test]
fn tab_in_both_directions_and_escape_reveal_the_named_opener(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow(cx);
    let visible = |cx: &mut VisualTestContext, side| {
        cx.update(|window, cx| {
            window.render_frame(cx);
            let app = view.read(cx);
            assert!(app.media.card_focus(side).is_focused(window));
        });
        let card = cx
            .debug_bounds(match side {
                Side::Left => "media-card-before",
                Side::Right => "media-card-after",
            })
            .unwrap();
        let pane = cx.debug_bounds("comparison-cards").unwrap();
        let overlay = cx.debug_bounds("inspector-overlay").unwrap();
        assert_eq!(pane.size.width, px(400.));
        assert!(
            card.top() >= pane.top() + px(3.) && card.bottom() <= pane.bottom() - px(3.),
            "{card:?} not revealed in {pane:?}"
        );
        assert!(card.right() + px(3.) < overlay.left());
    };
    cx.simulate_keystrokes("tab tab");
    visible(&mut cx, Side::Right);
    cx.simulate_keystrokes("shift-tab");
    visible(&mut cx, Side::Left);
    cx.simulate_keystrokes("tab");
    visible(&mut cx, Side::Right);
    cx.simulate_keystrokes("enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    cx.update(|window, cx| {
        let media = &view.read(cx).media;
        assert_eq!(viewer_sides(view.read(cx)), (Side::Right, Side::Right));
        assert!(media.viewer_focus.contains_focused(window, cx));
    });
    cx.simulate_keystrokes("left escape");
    visible(&mut cx, Side::Right);
}

#[gpui_kit::test]
fn still_zoom_follows_the_pair_and_resets_on_close(cx: &mut TestAppContext) {
    use gpui_kit::{PinchEvent, ScrollDelta, ScrollEvent, point};
    let blobs = Arc::new(Blobs::default());
    let (view, mut cx) = narrow_with_blobs(cx, "first", &names("shot", 1), blobs.clone());
    cx.simulate_keystrokes("tab");
    enter(&mut cx);
    let level = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            w.render_frame(c);
            assert!(w.magnification().is_identity());
            w.try_find("zoom-level")
                .map(|el| el.label().unwrap().to_owned())
        })
    };
    assert_eq!(level(&mut cx), None);
    cx.simulate_event(PinchEvent {
        delta: 1.,
        ..Default::default()
    });
    assert_eq!(level(&mut cx), None, "pinch outside the picture");
    let position = cx.update(|w, _| w.find("viewer-image").bounds().center());
    cx.simulate_event(PinchEvent {
        position,
        delta: 1.,
        ..Default::default()
    });
    assert_eq!(level(&mut cx).as_deref(), Some("2.0× fit"));
    cx.simulate_keystrokes("shift-right");
    cx.update(|_, c| assert_eq!(viewer_sides(view.read(c)).0, Side::Left));
    cx.simulate_keystrokes("right");
    assert_eq!(level(&mut cx).as_deref(), Some("2.0× fit"));
    cx.update(|_, c| assert_eq!(viewer_sides(view.read(c)).0, Side::Right));
    cx.simulate_keystrokes("0");
    assert_eq!(level(&mut cx), None);
    cx.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., 9.)),
        ..Default::default()
    });
    for _ in 0..60 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(8));
        cx.update(|w, c| w.simulate_next_frame(c));
    }
    assert_eq!(level(&mut cx).as_deref(), Some("2.0× fit"));
    cx.simulate_keystrokes("escape");
    paint_cards(&mut cx);
    cx.update(|w, c| assert!(view.read(c).media.before_focus.is_focused(w)));
    enter(&mut cx);
    assert_eq!(level(&mut cx), None);
    cx.update(|w, c| w.click("zoom-in", c));
    assert_eq!(level(&mut cx).as_deref(), Some("2.0× fit"));
    cx.update(|w, c| w.click("zoom-fit", c));
    assert_eq!(level(&mut cx), None);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn still_zoom_keeps_keyboard_focus_when_a_button_reaches_its_limit(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow(cx);
    cx.simulate_keystrokes("tab");
    enter(&mut cx);
    cx.update(|w, c| {
        w.render_frame(c);
        w.press("tab", c); // Close
        w.press("tab", c); // Fit
        let fit = w.focused(c).unwrap();
        w.press("tab", c);
        for _ in 0..5 {
            w.press("enter", c);
        }
        assert_eq!(w.find("zoom-level").label(), Some("32.0× fit"));
        assert!(fit.is_focused(w));
        w.press("shift-tab", c);
        w.press("enter", c);
        assert_eq!(w.find("zoom-level").label(), Some("16.0× fit"));
        w.press("0", c);
        assert!(fit.is_focused(w));
        w.press("escape", c);
        assert!(view.read(c).media.before_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn resizing_reveals_after_without_another_key_but_wheel_scroll_wins(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, point};
    let (view, mut cx) = narrow_with(cx, "tall full size", 1);
    cx.simulate_keystrokes("tab tab");
    let measure = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            w.render_frame(c);
            w.simulate_next_frame(c);
            w.render_frame(c);
            assert!(view.read(c).media.after_focus.is_focused(w));
        });
        let card = cx.debug_bounds("media-card-after").unwrap();
        let pane = cx.debug_bounds("comparison-cards").unwrap();
        (card, pane)
    };
    for (width, height) in [(900., 620.), (1360., 900.), (900., 620.)] {
        cx.simulate_resize(size(px(width), px(height)));
        let (card, pane) = measure(&mut cx);
        assert!(card.size.height > pane.size.height);
        assert!((card.top() - pane.top() - crate::design::SPACE_8).abs() <= px(1.));
    }
    let (card, pane) = measure(&mut cx);
    cx.simulate_event(ScrollEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(150.25))),
        ..Default::default()
    });
    assert!((measure(&mut cx).0.top() - card.top() - px(150.25)).abs() < px(1.));
    cx.simulate_keystrokes("shift-tab tab");
    assert_eq!(measure(&mut cx).0.top(), card.top());
}

#[gpui_kit::test]
fn hidden_ready_card_opens_on_the_first_press_without_rereading(cx: &mut TestAppContext) {
    use gpui_kit::{KeyDownEvent, ScrollDelta, ScrollEvent, point};
    for title in ["growing", "shrinking"] {
        let blobs = Arc::new(Blobs::default());
        let (view, mut cx) = narrow_with_blobs(cx, title, &names("shot", 1), blobs.clone());
        let frame = paint_cards;
        for (side, selector, key, dy) in [
            (Side::Left, "media-card-before", "enter", -1000.),
            (Side::Right, "media-card-after", "space", 1000.),
        ] {
            cx.simulate_resize(size(px(900.), px(475.)));
            if side == Side::Right {
                cx.simulate_keystrokes("tab");
            }
            frame(&mut cx);
            let pane = cx.debug_bounds("comparison-cards").unwrap();
            cx.simulate_event(ScrollEvent {
                position: pane.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            });
            frame(&mut cx);
            let hidden = cx.debug_bounds(selector).unwrap();
            assert!(!pane.intersects(&hidden), "{hidden:?} in {pane:?}");
            let id = |cx: &VisualTestContext| {
                view.read_with(cx, |app, _| {
                    let store = app.media.store.as_ref().unwrap();
                    store.ready(&super::key(app, side)).unwrap().image.id
                })
            };
            let original = id(&cx);
            let keystroke = Keystroke::parse(key).unwrap();
            for is_held in [false, true, true] {
                cx.simulate_event(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held,
                    prefer_character_input: false,
                });
                frame(&mut cx);
            }
            cx.simulate_event(KeyUpEvent {
                keystroke: keystroke.clone(),
            });
            frame(&mut cx);
            cx.update(|_, c| assert_eq!(viewer_sides(view.read(c)), (side, side)));
            assert_eq!(id(&cx), original);
            cx.simulate_keystrokes("escape");
            frame(&mut cx);
            let revealed = cx.debug_bounds(selector).unwrap();
            assert!(revealed.top() >= pane.top() && revealed.top() < pane.center().y);
            cx.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: true,
                prefer_character_input: false,
            });
            cx.simulate_event(KeyUpEvent { keystroke });
            cx.update(|w, c| {
                let media = &view.read(c).media;
                assert!(media.viewer.is_none());
                assert!(media.card_focus(side).is_focused(w));
            });
            assert_eq!(id(&cx), original);
            assert_eq!(blobs.reads.lock().unwrap().len(), 2);
        }
    }
}

fn paint_cards(cx: &mut VisualTestContext) {
    cx.update(|w, c| {
        w.render_frame(c);
        w.simulate_next_frame(c);
        w.render_frame(c);
    });
}

fn sentinel(cx: &mut VisualTestContext) {
    cx.update(|_, c| c.write_to_clipboard(gpui_kit::ClipboardItem::new_string("unchanged".into())));
}

fn clipboard(cx: &mut VisualTestContext) -> String {
    cx.update(|_, c| c.read_from_clipboard().unwrap().text().unwrap())
}

const WEBP_NOTICES: [(&str, Side, &str); 2] = [
    ("webp after", Side::Left, "image-side-0-copy-path"),
    ("webp before", Side::Right, "image-side-1-copy-path"),
];

#[gpui_kit::test]
fn reader_copy_requires_a_fresh_visible_press_beside_a_tall_webp(cx: &mut TestAppContext) {
    use gpui_kit::{KeyDownEvent, ScrollDelta, ScrollEvent, point};
    for (title, side, selector) in WEBP_NOTICES {
        let (view, mut cx) = narrow_files(cx, title, &["card.webp".into()]);
        if side == Side::Right {
            cx.simulate_keystrokes("tab");
        }
        let visible = |cx: &mut VisualTestContext| {
            paint_cards(cx);
            cx.update(|w, c| assert!(view.read(c).media.card_focus(side).is_focused(w)));
            let pane = cx.debug_bounds("comparison-cards").unwrap();
            let ring = cx.debug_bounds(selector).unwrap().dilate(px(3.));
            assert_eq!(pane.intersect(&ring), ring);
        };
        visible(&mut cx);
        for width in [1360., 900.] {
            cx.simulate_resize(size(px(width), px(620.)));
            visible(&mut cx);
        }
        let scroll = view.read_with(&cx, |a, _| a.media.compare_scroll.clone());
        let pane = scroll.bounds();
        let wheel = |cx: &mut VisualTestContext, clipped| {
            let button = cx.debug_bounds(selector).unwrap();
            let dy = match (side, clipped) {
                (Side::Left, true) => pane.top() - button.center().y,
                (Side::Right, true) => pane.bottom() - button.center().y,
                (Side::Left, false) => px(-2000.),
                (Side::Right, false) => px(2000.),
            };
            cx.simulate_event(ScrollEvent {
                position: pane.center(),
                delta: ScrollDelta::Pixels(point(px(0.), dy)),
                ..Default::default()
            });
            paint_cards(cx);
            let button = cx.debug_bounds(selector).unwrap();
            assert_ne!(pane.intersect(&button), button);
            assert_eq!(pane.intersects(&button), clipped);
        };
        wheel(&mut cx, false);
        for width in [940., 900.] {
            cx.simulate_resize(size(px(width), px(620.)));
            visible(&mut cx);
        }
        for (key, clipped) in [("enter", false), ("space", true)] {
            sentinel(&mut cx);
            wheel(&mut cx, clipped);
            let stroke = Keystroke::parse(key).unwrap();
            let up = || KeyUpEvent {
                keystroke: stroke.clone(),
            };
            for is_held in [false, true, true, false] {
                cx.simulate_event(KeyDownEvent {
                    keystroke: stroke.clone(),
                    is_held,
                    prefer_character_input: false,
                });
                paint_cards(&mut cx);
            }
            cx.simulate_event(up());
            assert_eq!(clipboard(&mut cx), "unchanged");
            visible(&mut cx);
            let offset = scroll.offset();
            cx.simulate_keystrokes(key);
            wheel(&mut cx, false);
            scroll.set_offset(offset);
            visible(&mut cx);
            cx.simulate_event(up());
            assert_eq!(clipboard(&mut cx), "unchanged");
            cx.simulate_keystrokes(key);
            assert_eq!(clipboard(&mut cx), "unchanged");
            cx.simulate_event(up());
            assert_eq!(clipboard(&mut cx), "card.webp");
            sentinel(&mut cx);
            cx.simulate_event(up());
            assert_eq!(clipboard(&mut cx), "unchanged");
        }
        wheel(&mut cx, true);
        let clipped = pane.intersect(&cx.debug_bounds(selector).unwrap());
        cx.simulate_click(clipped.center(), Default::default());
        visible(&mut cx);
        assert_eq!(clipboard(&mut cx), "unchanged");
        let button = cx.debug_bounds(selector).unwrap();
        let offset = scroll.offset();
        cx.simulate_mouse_down(
            button.center(),
            gpui_kit::MouseButton::Left,
            Default::default(),
        );
        wheel(&mut cx, false);
        scroll.set_offset(offset);
        visible(&mut cx);
        cx.simulate_mouse_up(
            button.center(),
            gpui_kit::MouseButton::Left,
            Default::default(),
        );
        assert_eq!(clipboard(&mut cx), "unchanged");
        cx.simulate_click(button.center(), Default::default());
        assert_eq!(clipboard(&mut cx), "card.webp");
    }
}

#[gpui_kit::test]
fn reader_copy_fits_one_sided_refusals_across_the_stack_breakpoint(cx: &mut TestAppContext) {
    let deleted = local_patch(
        "deleted",
        "diff --git a/wide.jpg b/wide.jpg\ndeleted file mode 100644\nindex 1111111..0000000\nBinary files a/wide.jpg and /dev/null differ\n",
    );
    for (review, side, frame, explanation, selector) in [
        (
            added("wide.jpg"),
            Side::Right,
            "media-card-after",
            "media-notice-after",
            "image-side-1-copy-path",
        ),
        (
            deleted,
            Side::Left,
            "media-card-before",
            "media-notice-before",
            "image-side-0-copy-path",
        ),
    ] {
        let (window, view) = workbench(cx, Arc::new(Blobs::default()));
        cx.update(crate::commands::bind);
        let mut cx = VisualTestContext::from_window(window, cx);
        cx.update(|w, c| {
            w.activate_window();
            view.update(c, |app, c| {
                app.install(review, vec![], c);
                app.files_visible = true;
                app.preferred_widths.files = 282.;
                app.inspector_visible = false;
            });
            w.render_frame(c);
        });
        cx.run_until_parked();
        cx.update(|w, c| {
            let app = view.read(c);
            let store = app.media.store.as_ref().unwrap();
            assert!(matches!(
                store.state(&key(app, side)),
                Some(ImageState::Refused {
                    error: diffz_core::media::MediaError::TooLarge { .. },
                    ..
                })
            ));
            app.diff_focus.clone().focus(w, c);
        });
        paint_cards(&mut cx);
        cx.simulate_keystrokes("tab");
        for find in [false, true] {
            view.update(&mut cx, |app, c| {
                app.find_visible = find;
                c.notify();
            });
            // One pixel either side of stacking and of two 320 px columns.
            for width in [519., 520., 687., 688.] {
                cx.simulate_resize(size(
                    px(282. + width) + crate::design::reader_inset(true),
                    px(425.),
                ));
                paint_cards(&mut cx);
                cx.update(|w, c| assert!(view.read(c).media.card_focus(side).is_focused(w)));
                let pane = cx.debug_bounds("comparison-cards").unwrap();
                assert_eq!(pane.size.width, px(width));
                let card = cx.debug_bounds(frame).unwrap();
                let button = cx.debug_bounds(selector).unwrap();
                let ring = button.dilate(px(3.));
                assert_eq!(
                    pane.intersect(&card),
                    card,
                    "{side:?} {width} find={find} {pane:?}"
                );
                assert_eq!(card.intersect(&ring), ring);
                let notice = cx.debug_bounds(explanation);
                assert_eq!(notice.is_some(), (520. ..688.).contains(&width));
                if let Some(notice) = notice {
                    assert!(notice.bottom() < ring.top());
                }
                // With Find open the stacked pair can scroll far enough to
                // clip the outer card while leaving the button visible.
                let clip = (find && width == 519.).then(|| {
                    let scroll = view.read_with(&cx, |a, _| a.media.compare_scroll.clone());
                    let y = if side == Side::Left { -1000. } else { 0. };
                    (scroll, px(y))
                });
                check_refusal_copy(&mut cx, frame, selector, clip);
            }
        }
    }
}

fn check_refusal_copy(
    cx: &mut VisualTestContext,
    frame: &'static str,
    selector: &'static str,
    clip: Option<(gpui_kit::ScrollHandle, gpui_kit::Pixels)>,
) {
    for click in [false, true] {
        sentinel(cx);
        let activate = |cx: &mut VisualTestContext| {
            if click {
                let target = cx.debug_bounds(selector).unwrap().center();
                cx.simulate_click(target, Default::default());
            } else {
                enter(cx);
            }
        };
        if let Some((scroll, y)) = &clip {
            let pane = scroll.bounds();
            scroll.set_offset(gpui_kit::point(px(0.), *y));
            paint_cards(cx);
            let clipped = cx.debug_bounds(frame).unwrap();
            assert_ne!(pane.intersect(&clipped), clipped);
            activate(cx);
            paint_cards(cx);
            assert_eq!(clipboard(cx), "unchanged");
            let revealed = cx.debug_bounds(frame).unwrap();
            assert_eq!(pane.intersect(&revealed), revealed);
        }
        activate(cx);
        assert_eq!(clipboard(cx), "wide.jpg");
        sentinel(cx);
        if click {
            let target = cx.debug_bounds(selector).unwrap().center();
            cx.simulate_mouse_up(target, gpui_kit::MouseButton::Left, Default::default());
        } else {
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
        }
        assert_eq!(clipboard(cx), "unchanged");
        // Measure Copy Path rather than the shorter Copied label.
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(3));
        cx.run_until_parked();
        paint_cards(cx);
    }
}

fn maximize_panels(view: &Entity<Workbench>, cx: &mut VisualTestContext) {
    view.update(cx, |app, c| {
        app.preferred_widths.files = 405.;
        app.preferred_widths.overview = 405.;
        c.notify();
    });
}

#[gpui_kit::test]
fn reader_copy_ring_clears_both_maximized_panels_in_either_order(cx: &mut TestAppContext) {
    for (title, side, selector) in WEBP_NOTICES {
        let (view, mut cx) = narrow_files(cx, title, &["card.webp".into()]);
        if side == Side::Right {
            cx.simulate_keystrokes("tab");
        }
        maximize_panels(&view, &mut cx);
        let scroll = view.read_with(&cx, |a, _| a.media.compare_scroll.clone());
        for (width, height) in [(900., 620.), (780., 520.), (1050., 620.)] {
            cx.simulate_resize(size(px(width), px(height)));
            paint_cards(&mut cx);
            let pane = cx.debug_bounds("comparison-cards").unwrap();
            let panel = cx.debug_bounds("inspector-overlay").unwrap();
            let ring = cx.debug_bounds(selector).unwrap().dilate(px(3.));
            cx.update(|w, c| {
                let app = view.read(c);
                assert!(app.media.card_focus(side).is_focused(w));
                assert!(ring.left() > px(app.files_width));
            });
            assert!(ring.right() < panel.left(), "{ring:?} under {panel:?}");
            assert_eq!(pane.intersect(&ring), ring);
            assert!(pane.size.width >= px(320.));
            if width <= 900. {
                // Hide the stacked action. The next resize must reveal it again.
                let y = if side == Side::Left { -2000. } else { 0. };
                scroll.set_offset(gpui_kit::point(px(0.), px(y)));
                paint_cards(&mut cx);
                let hidden = cx.debug_bounds(selector).unwrap();
                assert!(
                    !pane.intersects(&hidden),
                    "{width} {side:?}: {hidden:?} in {pane:?}"
                );
            }
        }
    }
}

#[gpui_kit::test]
fn reader_copy_overflow_interrupts_a_press_even_when_the_card_fits(cx: &mut TestAppContext) {
    use gpui_kit::MouseButton;
    for (title, side, selector) in WEBP_NOTICES {
        let (view, mut cx) = narrow_files(cx, title, &["card.webp".into()]);
        if side == Side::Right {
            cx.simulate_keystrokes("tab");
        }
        maximize_panels(&view, &mut cx);
        let resize = |cx: &mut VisualTestContext, width| {
            cx.simulate_resize(size(px(width), px(620.)));
            paint_cards(cx);
            cx.debug_bounds(selector).unwrap()
        };
        // Force an undersized host to test the guard independently of the panel clamp.
        let clipped = |cx: &mut VisualTestContext| {
            view.update(cx, |app, _| {
                app.preferred_widths.files = 180.;
                app.preferred_widths.overview = 280.;
            });
            let button = resize(cx, 550.);
            let pane = cx.debug_bounds("comparison-cards").unwrap();
            let card = cx
                .debug_bounds(if side == Side::Left {
                    "media-card-before"
                } else {
                    "media-card-after"
                })
                .unwrap();
            assert_eq!(pane.intersect(&card), card);
            assert!(button.right() > pane.right() && pane.intersects(&button));
            pane.intersect(&button).center()
        };
        let up = || KeyUpEvent {
            keystroke: Keystroke::parse("space").unwrap(),
        };
        sentinel(&mut cx);
        resize(&mut cx, 780.);
        let exposed = clipped(&mut cx);
        enter(&mut cx);
        assert_eq!(clipboard(&mut cx), "unchanged");
        cx.simulate_click(exposed, Default::default());
        assert_eq!(clipboard(&mut cx), "unchanged");
        // Leave the button itself visible but cut through the focus ring.
        let right = cx.debug_bounds(selector).unwrap().right();
        let button = resize(&mut cx, f32::from(right) + 281.);
        let pane = cx.debug_bounds("comparison-cards").unwrap();
        assert_eq!(pane.intersect(&button), button);
        assert!(button.dilate(px(3.)).right() > pane.right());
        enter(&mut cx);
        assert_eq!(clipboard(&mut cx), "unchanged");
        resize(&mut cx, 780.);
        cx.simulate_keystrokes("space");
        clipped(&mut cx);
        let button = resize(&mut cx, 780.);
        cx.simulate_event(up());
        assert_eq!(clipboard(&mut cx), "unchanged");
        cx.simulate_mouse_down(button.center(), MouseButton::Left, Default::default());
        clipped(&mut cx);
        assert_eq!(resize(&mut cx, 780.), button);
        cx.simulate_mouse_up(button.center(), MouseButton::Left, Default::default());
        assert_eq!(clipboard(&mut cx), "unchanged");
        cx.simulate_keystrokes("space");
        cx.simulate_event(up());
        assert_eq!(clipboard(&mut cx), "card.webp");
        sentinel(&mut cx);
        cx.simulate_event(up());
        assert_eq!(clipboard(&mut cx), "unchanged");
        cx.simulate_click(button.center(), Default::default());
        assert_eq!(clipboard(&mut cx), "card.webp");
    }
}

#[gpui_kit::test]
fn reader_copy_does_not_follow_focus_across_files_or_window_activation(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow_with(cx, "denied", 2);
    paint_cards(&mut cx);
    sentinel(&mut cx);
    let up = || KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    };
    cx.simulate_keystrokes("enter");
    cx.deactivate_window();
    cx.run_until_parked();
    cx.simulate_event(up());
    enter(&mut cx);
    assert_eq!(clipboard(&mut cx), "unchanged");
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    cx.simulate_keystrokes("enter ]");
    cx.run_until_parked();
    cx.simulate_keystrokes("tab");
    paint_cards(&mut cx);
    cx.update(|w, c| assert!(view.read(c).media.before_focus.is_focused(w)));
    cx.simulate_event(up());
    assert_eq!(clipboard(&mut cx), "unchanged");
    enter(&mut cx);
    assert_eq!(clipboard(&mut cx), "shot-1.png");
}

#[gpui_kit::test]
fn reader_copy_cannot_act_behind_a_palette(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow_files(cx, "webp after", &["card.webp".into()]);
    paint_cards(&mut cx);
    sentinel(&mut cx);
    cx.update(|w, c| {
        view.update(c, |app, c| {
            app.command(crate::commands::Command::Palette, w, c)
        });
        w.render_frame(c);
        view.read(c).media.before_focus.clone().focus(w, c);
        w.render_frame(c);
    });
    enter(&mut cx);
    assert_eq!(clipboard(&mut cx), "unchanged");
}

#[gpui_kit::test]
fn a_ready_file_press_cannot_survive_an_interruption(cx: &mut TestAppContext) {
    use crate::commands::Command;
    use gpui_kit::MouseButton;
    let blobs = Arc::new(Blobs::default());
    let (view, mut cx) = narrow_with_blobs(cx, "first", &names("shot", 2), blobs.clone());
    cx.simulate_keystrokes("tab");
    paint_cards(&mut cx);
    let at = cx.debug_bounds("media-card-before").unwrap().center();
    cx.simulate_mouse_down(at, MouseButton::Left, Default::default());
    cx.update(|w, c| {
        view.update(c, |app, c| {
            app.command(Command::Palette, w, c);
            app.command(Command::Cancel, w, c);
        });
    });
    paint_cards(&mut cx);
    cx.simulate_mouse_up(at, MouseButton::Left, Default::default());
    assert!(view.read_with(&cx, |app, _| app.media.viewer.is_none()));
    cx.simulate_click(at, Default::default());
    cx.update(|_, c| assert_eq!(viewer_sides(view.read(c)), (Side::Left, Side::Left)));
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn clipped_card_opens_but_a_modal_still_blocks_it(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, point};
    let (view, mut cx) = narrow(cx);
    cx.simulate_resize(size(px(900.), px(520.)));
    cx.simulate_keystrokes("tab");
    let pane = cx.debug_bounds("comparison-cards").unwrap();
    cx.simulate_event(ScrollEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-80.))),
        ..Default::default()
    });
    cx.update(|w, c| w.render_frame(c));
    let card = cx.debug_bounds("media-card-before").unwrap();
    assert!(card.top() < pane.top() && card.bottom() > pane.top());
    enter(&mut cx);
    cx.update(|_, c| assert_eq!(viewer_sides(view.read(c)), (Side::Left, Side::Left)));
    cx.simulate_keystrokes("escape");
    paint_cards(&mut cx);
    cx.simulate_event(ScrollEvent {
        position: pane.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-80.))),
        ..Default::default()
    });
    paint_cards(&mut cx);
    let card = cx.debug_bounds("media-card-before").unwrap();
    assert!(card.top() < pane.top());
    cx.simulate_click(pane.intersect(&card).center(), Default::default());
    cx.update(|_, c| assert_eq!(viewer_sides(view.read(c)), (Side::Left, Side::Left)));
    cx.simulate_keystrokes("escape");
    cx.update(|w, c| {
        w.render_frame(c);
        assert!(view.read(c).media.viewer.is_none());
        view.update(c, |app, c| {
            app.command(crate::commands::Command::Palette, w, c)
        });
        w.render_frame(c);
        view.read(c).media.before_focus.clone().focus(w, c);
        w.render_frame(c);
    });
    enter(&mut cx);
    assert!(view.read_with(&cx, |app, _| app.media.viewer.is_none()));
}

#[gpui_kit::test]
fn mixed_resolution_cards_share_the_fitted_mat_in_both_orders(cx: &mut TestAppContext) {
    for title in ["growing", "shrinking"] {
        let (view, mut cx) = narrow_with(cx, title, 1);
        for width in [900., 1360.] {
            cx.simulate_resize(size(px(width), px(620.)));
            cx.update(|w, c| w.render_frame(c));
            let before = cx.debug_bounds("media-mat-before").unwrap();
            let after = cx.debug_bounds("media-mat-after").unwrap();
            assert_eq!(before.size.height, after.size.height);
            assert_eq!(before.size.height, px(320.));
            assert!(cx.debug_bounds("wrapped-segment-0").is_none());
        }
        cx.simulate_keystrokes("tab enter");
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        cx.update(|_, c| assert_eq!(viewer_sides(view.read(c)), (Side::Right, Side::Right)));
        cx.simulate_keystrokes("escape");
        cx.update(|w, c| {
            let a = view.read(c);
            assert!(a.media.after_focus.is_focused(w));
            let store = a.media.store.as_ref().unwrap();
            for side in [Side::Left, Side::Right] {
                let ready = store.ready(&key(a, side)).unwrap();
                let full = (title == "growing") == (side == Side::Left);
                assert_eq!(ready.facts.width, 1200);
                assert_eq!(ready.facts.height, if full { 8000 } else { 8400 });
                assert_eq!(ready.preview.width, if full { 1200 } else { 585 });
            }
        });
    }
}

#[gpui_kit::test]
fn unequal_stills_keep_the_checker_without_extra_modes(cx: &mut TestAppContext) {
    let (_, mut cx) = narrow_with(cx, "unequal", 1);
    assert!(cx.debug_bounds("wrapped-segment-0").is_none());
    assert!(cx.debug_bounds("checker-image").is_some());
}

#[gpui_kit::test]
fn reduced_pngs_keep_their_original_facts_without_comparison_controls(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow_with(cx, "tall", 1);
    assert!(
        cx.debug_bounds("Comparison needs full resolution, not reduced previews.")
            .is_some()
    );
    assert!(cx.debug_bounds("wrapped-segment-0").is_none());
    cx.simulate_keystrokes("right end");
    cx.update(|w, c| {
        let app = view.read(c);
        assert!(app.media.before_focus.is_focused(w));
        let store = app.media.store.as_ref().unwrap();
        for side in [Side::Left, Side::Right] {
            let ready = store.ready(&key(app, side)).unwrap();
            assert_eq!((ready.facts.width, ready.facts.height), (600, 10000));
            assert_eq!((ready.preview.width, ready.preview.height), (246, 4096));
            assert!(w.has_image_atlas_entry(&ready.image));
        }
        assert!(app.media.comparison_output().is_none());
        assert_eq!(
            store.retained(),
            2 * crate::design::texture_bytes(246, 4096)
        );
    });
}

#[gpui_kit::test]
fn copy_path_on_an_oversized_file_keeps_both_file_shortcuts(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow_with(cx, "oversized", 3);
    assert!(cx.debug_bounds("image-side-0-copy-path").is_some());
    cx.update(|w, c| assert!(view.read(c).media.before_focus.is_focused(w)));
    for index in [1, 2] {
        cx.simulate_keystrokes("]");
        cx.update(|w, c| {
            let app = view.read(c);
            assert_eq!(
                selected_file(app),
                app.active.as_ref().unwrap().snapshot.patch.files[index].id
            );
            assert!(app.diff_focus.is_focused(w));
        });
    }
}

#[gpui_kit::test]
fn repeated_file_shortcuts_leave_either_slider_for_the_mounted_diff(cx: &mut TestAppContext) {
    for title in ["first", "mixed"] {
        let (view, mut cx) = narrow_with(cx, title, 3);
        let check = |cx: &mut VisualTestContext, index: usize| {
            cx.run_until_parked();
            cx.update(|w, c| {
                w.render_frame(c);
                let app = view.read(c);
                assert_eq!(
                    selected_file(app),
                    app.active.as_ref().unwrap().snapshot.patch.files[index].id
                );
                assert!(app.diff_focus.is_focused(w));
            });
        };
        cx.simulate_keystrokes("right tab ] ]");
        check(&mut cx, 2);
        cx.simulate_keystrokes("tab right right tab");
        assert!(cx.debug_bounds("percent-slider").is_some());
        cx.simulate_keystrokes("[ [");
        check(&mut cx, 0);
        if title == "mixed" {
            cx.simulate_keystrokes("tab ]");
            check(&mut cx, 1);
            assert!(cx.debug_bounds("checker-image").is_some());
            cx.simulate_keystrokes("tab");
            cx.update(|w, c| assert!(view.read(c).media.after_focus.is_focused(w)));
        }
    }
}

#[gpui_kit::test]
fn swipe_and_rail_apply_the_first_motion_and_final_release_only_to_the_pressed_track(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{Modifiers, MouseButton, point};
    let (view, mut cx) = narrow(cx);
    cx.simulate_keystrokes("right");
    for selector in ["swipe-surface", "slider-rail"] {
        let bounds = cx.debug_bounds(selector).unwrap();
        let read =
            |cx: &VisualTestContext| view.read_with(cx, |app, _| app.media.comparison_percent());
        let far = point(px(800.), bounds.center().y);
        cx.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::default());
        assert_eq!(read(&cx), 50);
        cx.simulate_mouse_move(far, MouseButton::Left, Modifiers::default());
        assert_eq!(read(&cx), 100);
        cx.simulate_mouse_up(
            point(px(100.), far.y),
            MouseButton::Left,
            Modifiers::default(),
        );
        assert_eq!(read(&cx), 0);
        cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
        assert_eq!(read(&cx), 0);
    }
}

#[gpui_kit::test]
fn stale_drags_cannot_transfer_or_resume_after_returning(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};
    for (surface, keys, move_first) in [
        ("slider-rail", "shift-tab right", false),
        ("slider-rail", "shift-tab right", true),
        ("slider-rail", "shift-tab right left", true),
        ("swipe-surface", "shift-tab right left", true),
        ("slider-rail", "] tab right", true),
        ("slider-rail", "] [ tab right", true),
    ] {
        let (view, mut cx) = narrow(cx);
        cx.simulate_keystrokes("right");
        let percent =
            |cx: &VisualTestContext| view.read_with(cx, |app, _| app.media.comparison_percent());
        let bounds = cx.debug_bounds(surface).unwrap();
        let press = point(bounds.left() + bounds.size.width / 4., bounds.center().y);
        cx.simulate_mouse_down(press, MouseButton::Left, Modifiers::default());
        assert!(percent(&cx) < 40);
        for key in keys.split_whitespace() {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("slider-rail").is_some(), "{keys}");
        assert_eq!(percent(&cx), 50);
        if move_first {
            let far = point(bounds.right(), press.y);
            cx.simulate_mouse_move(far, MouseButton::Left, Modifiers::default());
            assert_eq!(percent(&cx), 50, "move after {keys}");
        }
        cx.simulate_mouse_up(press, MouseButton::Left, Modifiers::default());
        assert_eq!(percent(&cx), 50, "release after {keys}");
    }
}

#[gpui_kit::test]
fn two_maximized_panels_leave_the_modes_and_rail_in_reach(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow(cx);
    maximize_panels(&view, &mut cx);
    cx.simulate_keystrokes("right tab end");
    for (width, files, inspector) in [
        (900., 288., 280.),
        (780., 180., 280.),
        (1360., 405., 405.),
        (900., 288., 280.),
    ] {
        cx.simulate_resize(size(px(width), px(520.)));
        cx.update(|w, c| {
            let app = view.read(c);
            assert_eq!((app.files_width, app.overview_width), (files, inspector));
            w.render_frame(c);
        });
        if width == 1360. {
            continue;
        }
        let overlay = cx.debug_bounds("inspector-overlay").unwrap();
        for selector in [
            "wrapped-segment-0",
            "wrapped-segment-1",
            "wrapped-segment-2",
            "wrapped-segment-3",
            "percent-slider",
            "swipe-surface",
        ] {
            let child = cx.debug_bounds(selector).expect(selector);
            assert!(child.right() + px(3.) < overlay.left());
        }
        assert!(cx.debug_bounds("slider-rail").unwrap().size.width > px(100.));
    }
}

#[gpui_kit::test]
fn reinstall_cancels_pending_output_and_drops_painted_output(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow(cx);
    let held = cx.update(|_, c| crate::media::hold_decode_slots(c));
    cx.simulate_keystrokes("end");
    let one = crate::design::texture_bytes(320, 200);
    let refresh = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            view.update(c, |app, c| {
                let store = app.media.store.as_ref().unwrap();
                assert_eq!(store.retained(), one * 3);
                let next = local("first", &names("shot", 2));
                assert_eq!(store.snapshot(), &next.snapshot.id);
                app.install(next, vec![], c);
            });
            w.render_frame(c);
        })
    };
    refresh(&mut cx);
    drop(held);
    cx.run_until_parked();
    cx.update(|w, c| {
        w.render_frame(c);
        let app = view.read(c);
        assert!(app.media.comparison_output().is_none());
        assert_eq!(app.media.store.as_ref().unwrap().retained(), one * 2);
        app.diff_focus.clone().focus(w, c);
    });
    cx.simulate_keystrokes("tab end");
    cx.run_until_parked();
    let output = cx.update(|w, c| {
        w.render_frame(c);
        let output = view.read(c).media.comparison_output().unwrap();
        assert!(w.has_image_atlas_entry(&output));
        output
    });
    refresh(&mut cx);
    cx.update(|w, _| assert!(!w.has_image_atlas_entry(&output)));
}

fn refresh(view: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let previous = view.update(cx, |app, cx| {
        let next = local("first", &names("shot", 2));
        let active = app.active.as_mut().unwrap();
        let previous = active.snapshot.clone();
        assert_eq!(previous.id, next.snapshot.id);
        // The debounced view save hasn't run on the test clock.
        active.view_ack = active.view.revision;
        app.open_pending(
            OpenRequest::LocalWorktree("/var/empty/repo".into()),
            true,
            Some((Cancellation::default(), gpui_kit::Task::ready(Ok(next)))),
            cx,
        );
        assert!(app.loading, "{}", app.status);
        previous
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        w.render_frame(c);
        let app = view.read(c);
        assert!(!app.loading && app.offered.is_none());
        assert!(!Arc::ptr_eq(
            &previous,
            &app.active.as_ref().unwrap().snapshot
        ));
    });
}

#[gpui_kit::test]
fn same_snapshot_refresh_restarts_only_derived_work(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow(cx);
    let originals = |cx: &VisualTestContext| {
        view.read_with(cx, |app, _| {
            let store = app.media.store.as_ref().unwrap();
            [Side::Left, Side::Right].map(|side| store.ready(&key(app, side)).unwrap().image.id)
        })
    };
    let images = originals(&cx);
    let held = cx.update(|_, c| crate::media::hold_decode_slots(c));
    cx.simulate_keystrokes("right right tab right");
    cx.run_until_parked();
    let (epoch, old) = view.read_with(&cx, |app, _| app.media.comparison_job());
    assert!(!old.cancelled());
    refresh(&view, &mut cx);
    assert!(old.cancelled());
    assert_eq!(originals(&cx), images);
    let one = crate::design::texture_bytes(320, 200);
    view.read_with(&cx, |app, _| {
        let (next_epoch, new) = app.media.comparison_job();
        assert_ne!(epoch, next_epoch);
        assert!(!new.cancelled());
        assert!(app.media.comparison_output().is_none());
        assert_eq!(app.media.comparison_percent(), 51);
        assert_eq!(app.media.store.as_ref().unwrap().retained(), one * 3);
    });
    drop(held);
    cx.run_until_parked();
    let output = cx.update(|w, c| {
        w.render_frame(c);
        let output = view.read(c).media.comparison_output().unwrap();
        assert!(w.has_image_atlas_entry(&output));
        output
    });
    refresh(&view, &mut cx);
    assert_eq!(originals(&cx), images);
    cx.update(|w, c| {
        assert!(!w.has_image_atlas_entry(&output));
        let media = &view.read(c).media;
        assert_ne!(media.comparison_output().unwrap().id, output.id);
        assert_eq!(media.store.as_ref().unwrap().retained(), one * 3);
    });
}

#[gpui_kit::test]
fn hosted_modes_use_only_the_consented_pair_and_drop_it_on_proof_loss(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    let mut snapshot = pr_with_previous_path(true);
    snapshot.title = "first".into();
    show_pr(&mut cx, &view, snapshot.clone());
    cx.simulate_keystrokes("tab right end");
    assert!(cx.debug_bounds("image-redirects").is_some());
    assert!(cx.debug_bounds("wrapped-segment-0").is_none());
    assert!(blobs.reads.lock().unwrap().is_empty());
    click_load(&mut cx);
    assert_eq!(blobs.hosted_reads.lock().unwrap().len(), 2);
    let one = crate::design::texture_bytes(320, 200);
    for keys in ["tab right", "right", "right"] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|w, c| w.render_frame(c));
        for line in [
            "Size change: 0 B",
            "Before: 320 × 200 · 1.8 KB · PNG",
            "After: 320 × 200 · 1.8 KB · PNG",
        ] {
            assert!(cx.debug_bounds(line).is_some(), "{line}");
        }
        assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    }
    let mask = cx.update(|w, c| {
        let output = view.read(c).media.comparison_output().unwrap();
        assert!(w.has_image_atlas_entry(&output));
        output
    });
    let held = cx.update(|_, c| crate::media::hold_decode_slots(c));
    refresh_pr(&mut cx, &view, &blobs, snapshot.clone());
    cx.update(|w, _| assert!(!w.has_image_atlas_entry(&mask)));
    for keys in ["left", "right", "left left right", "end", "left tab right"] {
        let (_, previous) = view.read_with(&cx, |app, _| app.media.comparison_job());
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        assert!(previous.cancelled());
        view.read_with(&cx, |app, _| {
            assert!(app.media.comparison_output().is_none());
            assert_eq!(app.media.store.as_ref().unwrap().retained(), one * 3);
        });
    }
    let (_, pending) = view.read_with(&cx, |app, _| app.media.comparison_job());
    let mut lost = snapshot.clone();
    lost.patch.files[0].image_proof = None;
    refresh_pr(&mut cx, &view, &blobs, lost);
    assert!(pending.cancelled());
    drop(held);
    cx.run_until_parked();
    cx.update(|w, c| {
        let app = view.read(c);
        assert!(app.diff_focus.is_focused(w));
        assert_eq!(app.media.store.as_ref().unwrap().retained(), 0);
        assert!(app.media.comparison_output().is_none());
    });
    refresh_pr(&mut cx, &view, &blobs, snapshot);
    assert!(cx.debug_bounds("load-images").is_some());
    assert!(cx.debug_bounds("percent-slider").is_none());
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
}

#[gpui_kit::test]
fn unknown_previous_path_has_no_copy_action_or_size_delta(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    let mut cx = VisualTestContext::from_window(window, cx);
    show_pr(&mut cx, &view, pr_with_previous_path(false));
    click_load(&mut cx);
    cx.update(|w, c| w.render_frame(c));
    assert_eq!(
        *blobs.reads.lock().unwrap(),
        [("dusk.png".to_string(), Side::Right)]
    );
    assert!(cx.debug_bounds("media-card-before").is_some());
    assert!(cx.debug_bounds("media-facts-before").is_none());
    assert!(cx.debug_bounds("media-facts-after").is_some());
    assert!(cx.debug_bounds("image-side-0-copy-path").is_none());
    assert!(cx.debug_bounds("Size change: 0 B").is_none());
    assert!(cx.debug_bounds("Comparison needs both images.").is_none());
}

#[gpui_kit::test]
fn rejected_output_retires_once_and_stays_rejected_across_modes_and_remounts(
    cx: &mut TestAppContext,
) {
    use crate::design::RejectPaint;
    let (view, mut cx) = narrow(cx);
    let frame = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|w, c| w.render_frame(c));
    };
    cx.simulate_keystrokes("right right tab");
    frame(&mut cx);
    let rejected = cx.update(|w, c| {
        let output = view.read(c).media.comparison_output().unwrap();
        assert!(w.has_image_atlas_entry(&output));
        c.set_global(RejectPaint(Default::default()));
        w.render_frame(c);
        output
    });
    refresh(&view, &mut cx);
    let one = crate::design::texture_bytes(320, 200);
    for keys in [
        "right",
        "left",
        "home",
        "end",
        "shift-tab end",
        "home right",
        "home",
        "tab enter",
    ] {
        frame(&mut cx);
        assert!(cx.debug_bounds("image-paint-notice").is_some());
        cx.simulate_keystrokes(keys);
        frame(&mut cx);
        cx.update(|w, c| {
            assert_eq!(*c.global::<RejectPaint>().0.borrow(), [rejected.id.0]);
            assert!(!w.has_image_atlas_entry(&rejected));
            let media = &view.read(c).media;
            assert_eq!(media.store.as_ref().unwrap().retained(), one * 2);
            assert!(media.comparison_output().is_none());
        });
    }
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    frame(&mut cx);
    assert!(view.read_with(&cx, |app, _| app.media.viewer.is_some()));
    cx.simulate_keystrokes("right escape");
    cx.update(|_, c| {
        assert_eq!(
            c.remove_global::<RejectPaint>().0.into_inner(),
            [rejected.id.0]
        )
    });
    let select = |cx: &mut VisualTestContext, index: usize| {
        view.update(cx, |app, c| {
            let file = app.active.as_ref().unwrap().snapshot.patch.files[index]
                .id
                .clone();
            app.select_file(file, c);
        });
        frame(cx);
    };
    select(&mut cx, 1);
    assert!(cx.debug_bounds("image-paint-notice").is_none());
    cx.update(|w, c| view.read(c).diff_focus.clone().focus(w, c));
    cx.simulate_keystrokes("tab end");
    frame(&mut cx);
    assert!(view.read_with(&cx, |app, _| app.media.comparison_output().is_some()));
    select(&mut cx, 0);
    assert!(cx.debug_bounds("image-paint-notice").is_some());
    assert_eq!(
        view.read_with(&cx, |app, _| app.media.store.as_ref().unwrap().retained()),
        4 * one
    );
}

#[gpui_kit::test]
fn a_rejected_card_blocks_its_peer_and_derived_paints(cx: &mut TestAppContext) {
    use crate::design::RejectPaint;
    let (view, mut cx) = narrow(cx);
    cx.update(|w, c| {
        c.set_global(RejectPaint(Default::default()));
        w.render_frame(c);
    });
    for keys in ["right", "right tab", "right", "shift-tab end"] {
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.update(|w, c| {
            w.render_frame(c);
            assert_eq!(c.global::<RejectPaint>().0.borrow().len(), 1);
            assert_eq!(
                view.read(c).media.store.as_ref().unwrap().retained(),
                2 * crate::design::texture_bytes(320, 200)
            );
        });
        assert!(cx.debug_bounds("image-paint-notice").is_some());
    }
}

#[gpui_kit::test]
fn mixed_resolution_paints_both_sides_between_maximized_panels(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc};
    for title in ["growing", "shrinking"] {
        let (view, mut cx) = narrow_with(cx, title, 1);
        maximize_panels(&view, &mut cx);
        let painted = Rc::new(RefCell::new(Vec::new()));
        let seen = painted.clone();
        cx.update(|_, c| {
            c.set_global(crate::design::ViewerAtlas(Rc::new(move |image| {
                seen.borrow_mut().push(image.id);
                true
            })));
        });
        cx.simulate_resize(size(px(780.), px(520.)));
        for (side, selector) in [
            (Side::Left, "media-mat-before"),
            (Side::Right, "media-mat-after"),
        ] {
            if side == Side::Right {
                cx.simulate_keystrokes("tab");
            }
            painted.borrow_mut().clear();
            paint_cards(&mut cx);
            let mat = cx.debug_bounds(selector).unwrap();
            let pane = cx.debug_bounds("comparison-cards").unwrap();
            let panel = cx.debug_bounds("inspector-overlay").unwrap();
            assert!(mat.right() < panel.left() && pane.intersects(&mat));
            cx.update(|w, c| {
                let app = view.read(c);
                assert!(app.media.card_focus(side).is_focused(w));
                let store = app.media.store.as_ref().unwrap();
                let image = &store.ready(&key(app, side)).unwrap().image;
                assert!(
                    painted.borrow().contains(&image.id),
                    "empty {selector}: {mat:?}"
                );
                assert!(w.has_image_atlas_entry(image));
            });
        }
        cx.update(|_, c| c.remove_global::<crate::design::ViewerAtlas>());
    }
}

#[gpui_kit::test]
fn onion_reversal_keeps_the_displayed_texture_and_releases_only_the_replacement(
    cx: &mut TestAppContext,
) {
    let (view, mut cx) = narrow_with(cx, "blend", 1);
    let one = crate::design::texture_bytes(320, 200);
    cx.simulate_keystrokes("right right tab");
    cx.run_until_parked();
    let (old, held) = cx.update(|w, c| {
        w.render_frame(c);
        (
            view.read(c).media.comparison_output().unwrap(),
            crate::media::hold_decode_slots(c),
        )
    });
    let rail = cx.debug_bounds("slider-rail").unwrap();
    let mut at = rail.center();
    at.x += (rail.size.width - crate::design::TOGGLE_KNOB) * 0.43;
    cx.simulate_click(at, Default::default());
    cx.update(|w, c| {
        w.render_frame(c);
        let m = &view.read(c).media;
        assert_eq!(m.comparison_percent(), 93);
        assert_eq!(m.store.as_ref().unwrap().retained(), 4 * one);
    });
    let serial = view.read_with(&cx, |app, _| app.media.comparison_serial());
    let (_, obsolete) = view.read_with(&cx, |app, _| app.media.comparison_job());
    cx.simulate_click(rail.center(), Default::default());
    let check = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            w.render_frame(c);
            let m = &view.read(c).media;
            assert_eq!(m.comparison_percent(), 50);
            assert_eq!(m.comparison_output().unwrap().id, old.id);
            assert!(w.has_image_atlas_entry(&old));
            m.store.as_ref().unwrap().retained()
        })
    };
    assert_eq!(check(&mut cx), 4 * one);
    drop(held);
    cx.run_until_parked();
    assert_eq!(check(&mut cx), 3 * one);
    assert!(obsolete.cancelled());
    assert_eq!(
        view.read_with(&cx, |app, _| app.media.comparison_serial()),
        serial
    );
    assert!(cx.debug_bounds("Showing 50% After.").is_some());
    // A later request waits for the cancelled worker to release its slot and charge.
    let held = cx.update(|_, c| crate::media::hold_decode_slots(c));
    cx.simulate_keystrokes("right left left");
    view.read_with(&cx, |app, _| {
        assert_eq!(app.media.comparison_serial(), serial + 1);
        assert_eq!(app.media.store.as_ref().unwrap().retained(), 4 * one);
        assert!(app.media.comparison_job().1.cancelled());
    });
    drop(held);
    cx.run_until_parked();
    view.read_with(&cx, |app, _| {
        assert_eq!(app.media.comparison_serial(), serial + 2);
        assert_eq!(app.media.store.as_ref().unwrap().retained(), 3 * one);
        assert_eq!(
            app.media.comparison_output().unwrap().as_bytes(0).unwrap()[0],
            49
        );
    });
    cx.simulate_keystrokes("end");
    cx.update(|w, c| {
        w.render_frame(c);
        assert_eq!(
            view.read(c).media.store.as_ref().unwrap().retained(),
            2 * one
        );
        assert!(!w.has_image_atlas_entry(&old));
    });
}

#[gpui_kit::test]
fn onion_keeps_painting_while_drag_and_repeat_coalesce(cx: &mut TestAppContext) {
    use gpui_kit::{Modifiers, MouseButton, point};
    let (view, mut cx) = narrow_with(cx, "blend", 1);
    let one = crate::design::texture_bytes(320, 200);
    cx.simulate_keystrokes("right right tab");
    cx.run_until_parked();
    let old = cx.update(|w, c| {
        w.render_frame(c);
        view.read(c).media.comparison_output().unwrap()
    });
    let held = cx.update(|_, c| crate::media::hold_decode_slots(c));
    cx.simulate_keystrokes("right");
    let (_, running) = view.read_with(&cx, |app, _| app.media.comparison_job());
    let mat = cx.debug_bounds("comparison-mat").unwrap();
    assert!(mat.size.height > px(100.));
    let rail = cx.debug_bounds("slider-rail").unwrap();
    // Stay away from the displayed 50% so the running blend is still useful.
    let mut start = rail.center();
    start.x += (rail.size.width - crate::design::TOGGLE_KNOB) * 0.01;
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    for dx in [-40., 30., 60.] {
        let at = point(rail.center().x + px(dx), rail.center().y);
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::default());
        cx.update(|w, c| {
            w.render_frame(c);
            let m = &view.read(c).media;
            assert_eq!(m.comparison_output().unwrap().id, old.id);
            assert!(w.has_image_atlas_entry(&old));
            assert_eq!(m.store.as_ref().unwrap().retained(), 4 * one);
        });
        assert_eq!(cx.debug_bounds("comparison-mat"), Some(mat));
        assert!(cx.debug_bounds("Updating… Showing 50% After.").is_some());
    }
    cx.simulate_mouse_up(start, MouseButton::Left, Modifiers::default());
    for is_held in [false, true, true, true] {
        cx.simulate_event(gpui_kit::KeyDownEvent {
            keystroke: Keystroke::parse("right").unwrap(),
            is_held,
            prefer_character_input: false,
        });
        cx.update(|w, c| w.render_frame(c));
    }
    assert!(!running.cancelled());
    drop(held);
    cx.run_until_parked();
    cx.update(|w, c| {
        w.render_frame(c);
        let m = &view.read(c).media;
        assert_eq!(m.comparison_percent(), 55);
        assert_eq!(m.store.as_ref().unwrap().retained(), 3 * one);
        assert!(!w.has_image_atlas_entry(&old));
        let output = m.comparison_output().unwrap();
        assert!(w.has_image_atlas_entry(&output));
        assert!(
            output
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [55, 55, 55, 255])
        );
    });
}

#[gpui_kit::test]
fn keyboard_modes_charge_a_single_texture_and_release_it_on_switch(cx: &mut TestAppContext) {
    let (view, mut cx) = narrow(cx);
    let one = crate::design::texture_bytes(320, 200);
    let drawn = |cx: &mut VisualTestContext, n| {
        cx.run_until_parked();
        cx.update(|w, c| {
            w.render_frame(c);
            let media = &view.read(c).media;
            assert_eq!(media.store.as_ref().unwrap().retained(), one * n);
            let output = media.comparison_output();
            if let Some(image) = &output {
                assert!(w.has_image_atlas_entry(image));
            }
            output
        })
    };
    cx.simulate_keystrokes("right tab home right end");
    let rail = cx.debug_bounds("percent-slider").unwrap();
    let swipe = cx.debug_bounds("swipe-surface").unwrap();
    assert!(rail.right() < px(620.) && swipe.right() < px(620.));
    assert!(drawn(&mut cx, 2).is_none());
    cx.simulate_keystrokes("shift-tab right tab");
    let blend = drawn(&mut cx, 3).unwrap();
    cx.simulate_keystrokes("home");
    assert!(drawn(&mut cx, 2).is_none());
    cx.update(|w, _| assert!(!w.has_image_atlas_entry(&blend)));
    cx.simulate_keystrokes("end");
    assert!(drawn(&mut cx, 2).is_none());
    cx.simulate_keystrokes("shift-tab right");
    let mask = drawn(&mut cx, 3).unwrap();
    assert!(
        mask.as_bytes(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 0, 0, 255])
    );
    cx.update(|w, c| {
        view.update(c, |app, c| {
            let id = app.active.as_ref().unwrap().snapshot.patch.files[1]
                .id
                .clone();
            app.select_file(id, c);
            assert_eq!(app.media.store.as_ref().unwrap().retained(), 2 * one);
        });
        w.render_frame(c);
        assert!(!w.has_image_atlas_entry(&mask));
    });
}
