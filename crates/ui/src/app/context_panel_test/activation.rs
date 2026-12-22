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

fn second_commit(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (app, v) = description(commit_range(), cx);
    v.update(|w, c| {
        for key in ["down", "down", "tab", "tab", "tab", "tab"] {
            w.press(key, c);
        }
        assert_eq!(w.find(("commit-action", 1usize)).focused(), Some(true));
    });
    (app, v)
}

#[gpui_kit::test]
fn description_open_matches_the_key_and_stop(cx: &mut TestAppContext) {
    let (app, v) = second_commit(cx);
    overlapping_keys(&app, v);
}

#[gpui_kit::test]
fn tree_open_matches_the_key_and_stop(cx: &mut TestAppContext) {
    let (app, v) = super::super::commits_test::open_buttons(cx);
    v.simulate_keystrokes("tab tab");
    overlapping_keys(&app, v);
}

fn overlapping_keys(app: &Entity<Workbench>, v: &mut VisualTestContext) {
    v.update(|w, c| {
        for (first, second) in [("enter", "space"), ("space", "enter")] {
            for moved in [false, true] {
                down(w, c, first, false);
                if moved {
                    w.press("tab", c);
                }
                down(w, c, second, false);
                up(w, c, first);
                assert!(!app.read(c).loading);
                up(w, c, second);
                assert!(!app.read(c).loading);
                down(w, c, second, true);
                up(w, c, second);
                assert!(!app.read(c).loading);
                down(w, c, second, false);
                down(w, c, second, true);
                up(w, c, second);
                let index = 1 + usize::from(moved);
                super::super::commits_test::expect_open(app, c, index);
                down(w, c, first, false);
                down(w, c, second, false);
                up(w, c, second);
                super::super::commits_test::expect_open(app, c, index);
                up(w, c, first);
                assert!(!app.read(c).loading);
                if moved {
                    w.press("shift-tab", c);
                }
            }
        }
    });
}

// Hold installation behind the previous write while the reader moves on.
fn delayed_open(
    cx: &mut TestAppContext,
    keep: usize,
) -> (
    Entity<Workbench>,
    &mut VisualTestContext,
    smol::channel::Receiver<()>,
) {
    use crate::app::rich_ownership_test::Offline;
    let (app, v) = second_commit(cx);
    let mut next = commit_range();
    let commits = &mut next.snapshot.overview.commits.as_mut().unwrap().commits;
    *commits = vec![commits.remove(keep)];
    let (pending, done) = smol::channel::bounded(1);
    v.update(|w, c| {
        app.update(c, |a, _| {
            a.services = std::sync::Arc::new(Offline {
                next: Some(next),
                ..Default::default()
            });
            a.recent_write = Some(pending);
        });
        let generation = app.read(c).open_generation;
        w.press("enter", c);
        let a = app.read(c);
        let list = a
            .active
            .as_ref()
            .unwrap()
            .snapshot
            .overview
            .commits
            .as_ref()
            .unwrap();
        assert_eq!(a.loading_request, list.open_request(1));
        assert_eq!(a.open_generation, generation + 1);
    });
    (app, v, done)
}

#[gpui_kit::test]
fn description_replacement_cancels_open(cx: &mut TestAppContext) {
    for key in ["space", "enter"] {
        for hidden in [true, false] {
            let (app, v, done) = delayed_open(cx, 1);
            let generation = v.update(|w, c| {
                w.press("shift-tab", c);
                if hidden {
                    w.press("end", c);
                    assert!(!w.find(("commit-action", 0usize)).visible());
                }
                down(w, c, key, false);
                settle(w, c);
                assert_description_ring(w, ("commit-action", 0usize));
                app.read(c).open_generation
            });
            drop(done);
            v.run_until_parked();
            v.update(|w, c| {
                assert!(!app.read(c).loading);
                assert!(w.try_find(("commit-action", 1usize)).is_none());
                up(w, c, key);
                assert_eq!(app.read(c).open_generation, generation);
                assert!(app.read(c).diff_focus.is_focused(w));
                w.click(("commit-open", 0usize), c);
                super::super::commits_test::expect_open(&app, c, 0);
            });
        }
    }
}

#[gpui_kit::test]
fn description_replacement_cancels_pointer_open(cx: &mut TestAppContext) {
    use gpui_kit::MouseButton;
    let (app, v, done) = delayed_open(cx, 1);
    let first = ("commit-action", 0usize);
    let (point, generation) =
        v.update(|w, c| (w.find(first).bounds().center(), app.read(c).open_generation));
    v.simulate_mouse_down(point, MouseButton::Left, Default::default());
    drop(done);
    v.run_until_parked();
    let point = v.update(|w, _| w.find(first).bounds().center());
    v.simulate_mouse_up(point, MouseButton::Left, Default::default());
    v.update(|w, c| {
        assert_eq!(app.read(c).open_generation, generation);
        w.click(("commit-open", 0usize), c);
        super::super::commits_test::expect_open(&app, c, 0);
    });
}

#[gpui_kit::test]
fn description_replacement_preserves_a_surviving_commit(cx: &mut TestAppContext) {
    for (keep, key) in [(0, "shift-tab"), (2, "tab")] {
        let (app, v, done) = delayed_open(cx, keep);
        let focus = v.update(|w, c| {
            w.press(key, c);
            down(w, c, "enter", false);
            w.focused(c).unwrap()
        });
        drop(done);
        v.run_until_parked();
        v.update(|w, c| {
            assert!(focus.is_focused(w));
            assert_eq!(w.find(("commit-action", 0usize)).focused(), Some(true));
            up(w, c, "enter");
            assert!(!app.read(c).loading);
            w.press("enter", c);
            super::super::commits_test::expect_open(&app, c, 0);
        });
    }
}

#[gpui_kit::test]
fn description_replacement_keeps_shortcuts_on_a_mounted_stop(cx: &mut TestAppContext) {
    use crate::app::Panel;
    cx.update(crate::commands::bind);
    let (app, v, done) = delayed_open(cx, 1);
    v.simulate_keystrokes("tab");
    drop(done);
    v.run_until_parked();
    let (palette, open) = if cfg!(target_os = "macos") {
        ("cmd-k", "cmd-o")
    } else {
        ("ctrl-k", "ctrl-o")
    };
    for (key, panel) in [
        (palette, Panel::Palette),
        ("f1", Panel::Keys),
        (open, Panel::Open),
    ] {
        v.simulate_keystrokes(key);
        v.update(|_, c| assert_eq!(app.read(c).panel, panel));
        v.simulate_keystrokes("escape");
        v.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
    }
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

fn hover_tip(visual: &mut VisualTestContext, x: f32, y: f32) {
    visual.simulate_mouse_move(point(px(x), px(y)), None, Default::default());
    visual
        .executor()
        .advance_clock(std::time::Duration::from_secs(1));
    visual.run_until_parked();
    visual.update(settle);
}

#[gpui_kit::test]
fn checks_tooltip_does_not_consume_key_down(cx: &mut TestAppContext) {
    covered_group(cx, "space", false);
}

#[gpui_kit::test]
fn checks_tooltip_during_a_press_does_not_change_the_target(cx: &mut TestAppContext) {
    covered_group(cx, "enter", true);
}

fn covered_group(cx: &mut TestAppContext, key: &'static str, during: bool) {
    let (app, v) = passed_group(cx);
    let tip = v.update(|w, c| {
        if during {
            down(w, c, key, false);
        }
        crate::design::watch_tip(w, c)
    });
    hover_tip(v, 640., 569.);
    v.update(|w, c| {
        let label = w.find(GROUP).bounds();
        assert!(
            tip.get()
                .unwrap()
                .contains(&point(label.left() + px(32.), label.center().y))
        );
        if !during {
            down(w, c, key, false);
        }
    });
    if during {
        v.simulate_mouse_move(point(px(400.), px(300.)), None, Default::default());
    }
    v.update(|w, c| {
        crate::design::watch_tip(w, c);
        settle(w, c);
    });
    v.update(|w, c| {
        assert!(tip.get().is_none());
        up(w, c, key);
        settle(w, c);
        assert!(
            app.read(c)
                .active
                .as_ref()
                .unwrap()
                .expanded_checks
                .contains(&CheckGroup::Passed)
        );
        assert_revealed(w, GROUP);
        let first = w.find(("check", 24usize)).bounds();
        assert_eq!(w.find(LIST).bounds().intersect(&first), first);
    });
}

#[gpui_kit::test]
fn summary_shortcuts_follow_keyboard_focus_even_under_a_tooltip(cx: &mut TestAppContext) {
    for covered in [true, false] {
        let (app, v) = description(long_change(), cx);
        let tip = v.update(|w, c| {
            w.press("down", c);
            w.press("down", c);
            if covered {
                w.press("tab", c);
                w.press("tab", c);
            }
            w.press("end", c);
            down(w, c, "enter", false);
            settle(w, c);
            crate::design::watch_tip(w, c)
        });
        let close = v.update(|w, _| w.find("close").bounds().center());
        hover_tip(v, f32::from(close.x), f32::from(close.y));
        v.update(|w, c| {
            let bounds = tip.get().unwrap();
            assert!(bounds.intersects(&w.find("summary-annotations").bounds()));
            assert!(!bounds.intersects(&w.find("summary-comments").bounds()));
            up(w, c, "enter");
            settle(w, c);
            if covered {
                assert_eq!(app.read(c).shown_kind(), ContextKind::Annotations);
            } else {
                assert_eq!(app.read(c).shown_kind(), ContextKind::Comments);
            }
        });
    }
}

#[gpui_kit::test]
fn fractional_scroll_keeps_visible_checks_pressable_in_place(cx: &mut TestAppContext) {
    let mut results = ["failure"; 13];
    results[12] = "success";
    let mut review = linked_checks("a.rs", &results);
    for check in &mut review.snapshot.overview.checks {
        check.url = None;
    }
    // Leave room to scroll the disclosure past the top even while collapsed.
    review.snapshot.overview.notices =
        vec![diffz_core::review_details::ReviewNotice::Fact("Saved.".into()); 40];
    let (_app, visual) = narrow_checks(review, cx);
    // GPUI snaps scroll offsets to device pixels, not logical pixels.
    visual.simulate_scale_factor_change(1.2);
    visual.simulate_resize(size(px(1360.), px(900.)));
    visual.update(|w, c| {
        w.press("tab", c);
        w.press("tab", c);
        settle(w, c);
        let scroll_to = |w: &mut Window, c: &mut App, top| {
            let delta = top - w.find(GROUP).bounds().top();
            w.scroll(LIST, ScrollDelta::Pixels(point(px(0.), delta)), c);
            settle(w, c);
        };
        let passed = ("check", 12usize);
        let clip = w.find(LIST).bounds();
        for edge in [512., 256., 128.] {
            scroll_to(w, c, px(edge - 16.3));
            let bounds = w.find(GROUP).bounds();
            let ring = bounds.dilate(px(4.));
            assert!(
                ring.top() < px(edge) && ring.bottom() > px(edge),
                "{ring:?}"
            );
            assert!(ring.top() >= clip.top() && ring.bottom() <= clip.bottom());
            assert_ne!(clip.intersect(&ring).size.height, ring.size.height);
            for (key, open) in [("enter", true), ("space", false)] {
                down(w, c, key, false);
                settle(w, c);
                up(w, c, key);
                settle(w, c);
                assert_eq!(w.find(GROUP).bounds(), bounds, "{key} at {edge}");
                assert_eq!(w.try_find(passed).is_some_and(|row| row.visible()), open);
            }
        }
        scroll_to(w, c, clip.top() - px(0.8));
        assert!(w.find(GROUP).bounds().top() < clip.top());
        down(w, c, "space", false);
        settle(w, c);
        assert!(w.find(GROUP).bounds().top() >= clip.top());
        up(w, c, "space");
        settle(w, c);
        assert!(w.find(passed).visible());
    });
}

#[gpui_kit::test]
fn hidden_checks_enter_reveals_and_expands(cx: &mut TestAppContext) {
    check_press(cx, "enter", "home");
}

#[gpui_kit::test]
fn hidden_checks_space_reveals_and_expands(cx: &mut TestAppContext) {
    check_press(cx, "space", "wheel");
}

#[gpui_kit::test]
fn clipped_checks_keep_the_same_press_when_the_group_moves(cx: &mut TestAppContext) {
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
        assert!(expanded(c), "{key} {when}");
        assert_revealed(w, GROUP);
        down(w, c, key, true);
        up(w, c, key);
        settle(w, c);
        assert!(expanded(c));
        assert!(focus.is_focused(w));
        w.press(key, c);
        assert!(!expanded(c));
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
fn checks_resize_reveals_focus_and_preserves_the_press(cx: &mut TestAppContext) {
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
                .contains(&CheckGroup::Passed)
        );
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
