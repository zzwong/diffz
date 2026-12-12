use super::*;
use gpui_kit::{App, InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};

const LIST: &str = "overview-scroll-checks";
const GROUP: &str = "check-group-passed";

fn down(w: &mut Window, cx: &mut App, key: &'static str, is_held: bool) -> bool {
    w.dispatch_event(
        KeyDownEvent {
            keystroke: Keystroke::parse(key).unwrap(),
            is_held,
            prefer_character_input: false,
        }
        .to_platform_input(),
        cx,
    )
    .default_prevented
}

fn up(w: &mut Window, cx: &mut App, key: &'static str) -> bool {
    w.dispatch_event(
        KeyUpEvent {
            keystroke: Keystroke::parse(key).unwrap(),
        }
        .to_platform_input(),
        cx,
    )
    .default_prevented
}

// Check both edges before GPUI can turn the release into a click, including
// on controls that would leave the review or launch an external handler.
pub(super) fn hide_and_reveal(
    w: &mut Window,
    cx: &mut App,
    panel: &str,
    id: impl Into<ElementId>,
    away: &str,
) {
    let id = id.into();
    let focus = w.focused(cx).unwrap();
    for key in ["enter", "space"] {
        w.press(away, cx);
        settle(w, cx);
        assert!(!w.find(id.clone()).visible(), "{id:?}");
        assert!(down(w, cx, key, false), "{id:?} accepted hidden {key}");
        settle(w, cx);
        assert!(up(w, cx, key));
        settle(w, cx);
        assert!(focus.is_focused(w));
        let clip = w.find(format!("overview-scroll-{panel}")).bounds();
        let ring = w.find(id.clone()).bounds().dilate(px(3.));
        assert_eq!(clip.intersect(&ring), ring, "{id:?}");
    }
}

fn passed_group(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let mut results = ["failure"; 28];
    results[24..].fill("success");
    let mut review = linked_checks("a.rs", &results);
    for check in &mut review.snapshot.overview.checks {
        check.url = None;
    }
    let (app, visual) = narrow_checks(review, cx);
    visual.update(|w, c| {
        w.press("tab", c);
        w.press("tab", c);
        settle(w, c);
        assert_revealed(w, GROUP);
    });
    (app, visual)
}

#[gpui_kit::test]
fn hidden_checks_enter_reveals_before_expanding(cx: &mut TestAppContext) {
    check_press(cx, "enter", "home");
}

#[gpui_kit::test]
fn hidden_checks_space_reveals_before_expanding(cx: &mut TestAppContext) {
    check_press(cx, "space", "wheel");
}

#[gpui_kit::test]
fn clipped_checks_cancel_a_press_even_if_the_group_returns(cx: &mut TestAppContext) {
    for key in ["space", "enter"] {
        for when in ["partial", "during", "away and back"] {
            check_press(cx, key, when);
        }
    }
}

fn check_press(cx: &mut TestAppContext, key: &'static str, when: &str) {
    let (app, visual) = passed_group(cx);
    visual.update(|w, c| {
        let expanded = |c: &App| {
            app.read(c)
                .active
                .as_ref()
                .unwrap()
                .expanded_checks
                .contains(&CheckGroup::Passed)
        };
        let focus = w.focused(c).unwrap();
        let pressed = matches!(when, "during" | "away and back");
        assert!(!expanded(c));
        if pressed {
            down(w, c, key, false);
        }
        if when == "home" {
            w.press("home", c);
        } else {
            let delta = if when == "wheel" {
                px(4000.)
            } else {
                w.find(LIST).bounds().bottom() - w.find(GROUP).bounds().bottom() + px(5.)
            };
            w.scroll(LIST, ScrollDelta::Pixels(point(px(0.), delta)), c);
        }
        settle(w, c);
        let clip = w.find(LIST).bounds();
        let bounds = w.find(GROUP).bounds();
        assert!(bounds.bottom() > clip.bottom());
        assert_eq!(
            bounds.top() < clip.bottom(),
            !matches!(when, "home" | "wheel")
        );
        if when == "away and back" {
            w.scroll(LIST, ScrollDelta::Pixels(point(px(0.), px(-500.))), c);
            settle(w, c);
            assert_revealed(w, GROUP);
        }
        if !pressed {
            down(w, c, key, false);
            settle(w, c);
            assert!(!expanded(c));
            assert_revealed(w, GROUP);
        }
        // Duplicate downs and marked repeat pairs must not count as fresh input.
        for held in [false, true] {
            down(w, c, key, held);
            settle(w, c);
        }
        up(w, c, key);
        settle(w, c);
        assert!(!expanded(c), "{key} {when}");
        assert_revealed(w, GROUP);
        down(w, c, key, true);
        up(w, c, key);
        settle(w, c);
        assert!(!expanded(c));
        assert!(focus.is_focused(w));
        down(w, c, key, false);
        down(w, c, key, true);
        up(w, c, key);
        settle(w, c);
        assert!(expanded(c));
        assert_revealed(w, GROUP);
        let first = w.find(("check", 24usize)).bounds();
        assert_eq!(clip.intersect(&first), first);
    });
}

#[gpui_kit::test]
fn checks_resize_reveals_focus_without_rearming_a_cancelled_key(cx: &mut TestAppContext) {
    let (app, visual) = passed_group(cx);
    visual.update(|w, c| {
        down(w, c, "space", false);
        w.scroll(LIST, ScrollDelta::Pixels(point(px(0.), px(4000.))), c);
        settle(w, c);
        assert!(!w.find(GROUP).visible());
    });
    visual.simulate_resize(size(px(1360.), px(900.)));
    visual.update(|w, c| {
        settle(w, c);
        assert_revealed(w, GROUP);
        up(w, c, "space");
        assert!(
            app.read(c)
                .active
                .as_ref()
                .unwrap()
                .expanded_checks
                .is_empty()
        );
        w.press("space", c);
        settle(w, c);
        assert_revealed(w, GROUP);
        assert!(w.find(("check", 24usize)).visible());
    });
}

#[gpui_kit::test]
fn checks_release_on_close_does_not_block_the_next_visible_press(cx: &mut TestAppContext) {
    let (app, visual) = passed_group(cx);
    visual.update(|w, c| {
        w.press("home", c);
        down(w, c, "enter", false);
        settle(w, c);
        assert_revealed(w, GROUP);
        w.press("shift-tab", c);
        assert_ne!(w.find(GROUP).focused(), Some(true));
        up(w, c, "enter");
        w.press("tab", c);
        assert_revealed(w, GROUP);
        assert!(
            app.read(c)
                .active
                .as_ref()
                .unwrap()
                .expanded_checks
                .is_empty()
        );
        w.press("enter", c);
        settle(w, c);
        assert!(w.find(("check", 24usize)).visible());
    });
}

#[gpui_kit::test]
fn checks_details_require_a_fresh_press_after_end(cx: &mut TestAppContext) {
    let (_, visual) = narrow_checks(linked_checks("a.rs", &["failure"; 24]), cx);
    visual.update(|w, c| {
        w.press("tab", c);
        w.press("tab", c);
        hide_and_reveal(w, c, "checks", ("check-details", 0usize), "end");
    });
}
