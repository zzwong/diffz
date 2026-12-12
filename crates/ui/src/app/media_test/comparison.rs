use super::*;
use gpui_kit::{KeyUpEvent, Keystroke, px, size};

fn narrow(cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    let (window, view) = workbench(cx, Arc::new(Blobs::default()));
    cx.update(crate::commands::bind);
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| {
        window.activate_window();
        view.update(cx, |app, cx| {
            app.install(local("first", &names("shot", 2)), vec![], cx);
            app.files_visible = true;
            app.files_width = 220.;
            app.inspector_visible = true;
            app.overview_width = 280.;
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
        let card = cx.debug_bounds("focused-image-card").unwrap();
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
    cx.simulate_keystrokes("tab enter");
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    cx.update(|window, cx| {
        let media = &view.read(cx).media;
        assert_eq!(media.viewer.as_ref().unwrap().from, Side::Right);
        assert!(media.viewer_focus.contains_focused(window, cx));
    });
    cx.simulate_keystrokes("left escape");
    visible(&mut cx, Side::Right);
}

#[gpui_kit::test]
fn same_snapshot_refresh_cancels_pending_output_and_drops_painted_output(cx: &mut TestAppContext) {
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
