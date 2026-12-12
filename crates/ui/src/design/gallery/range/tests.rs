use super::*;
use gpui_kit::test::TestWindowExt;
use std::rc::Rc;

#[gpui_kit::test]
fn slider_reveals_its_range_in_both_directions_and_captures_the_drag(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (window, gallery) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                let mut gallery = Gallery::new(window, cx);
                gallery.page = Page::Media;
                gallery
            })
        })
        .unwrap()
    });
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.run_until_parked();
    cx.update(|w, c| {
        w.activate_window();
        gallery.read(c).focus.clone().focus(w, c);
        w.render_frame(c);
    });
    let away = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            gallery.read(c).scroll.set_offset(point(px(0.), px(-700.)));
            w.render_frame(c);
        });
        assert!(cx.debug_bounds("percent-slider").unwrap().bottom() < px(0.));
    };
    let visible = |cx: &mut VisualTestContext| {
        let viewport = cx.update(|w, c| {
            w.render_frame(c);
            let g = gallery.read(c);
            assert!(g.range.focus.is_focused(w));
            g.scroll.bounds()
        });
        let control = cx.debug_bounds("percent-slider").unwrap();
        assert!(control.top() >= viewport.top() + px(3.) && control.bottom() < viewport.bottom());
    };
    away(&mut cx);
    for _ in 0..10 {
        cx.simulate_keystrokes("tab");
        if cx.update(|w, c| gallery.read(c).range.focus.is_focused(w)) {
            break;
        }
    }
    visible(&mut cx);
    for (key, expected) in [
        ("end", 100),
        ("left", 99),
        ("home", 0),
        ("up", 1),
        ("down", 0),
        ("right", 1),
    ] {
        cx.simulate_keystrokes(key);
        assert_eq!(gallery.read_with(&cx, |g, _| g.range.value), expected);
    }
    cx.simulate_keystrokes("tab");
    away(&mut cx);
    cx.simulate_keystrokes("shift-tab");
    visible(&mut cx);
    let rail = cx.debug_bounds("slider-rail").unwrap();
    let center = rail.center();
    let outside = point(rail.right() + px(10.), rail.bottom() + px(80.));
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
    assert_eq!(gallery.read_with(&cx, |g, _| g.range.value), 100);
    let left = point(rail.left() - px(10.), outside.y);
    cx.simulate_mouse_up(left, MouseButton::Left, Modifiers::default());
    assert_eq!(gallery.read_with(&cx, |g, _| g.range.value), 0);
    cx.simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
    assert_eq!(gallery.read_with(&cx, |g, _| g.range.value), 50);
    cx.simulate_mouse_move(
        center + point(px(10.), px(0.)),
        MouseButton::Left,
        Modifiers::default(),
    );
    cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(center, None, Modifiers::default());
    assert_eq!(gallery.read_with(&cx, |g, _| g.range.value), 100);
    cx.update(|_, cx| {
        let range = &gallery.read(cx).range;
        let element = slider(
            "gallery-range",
            "After",
            range.value,
            &range.focus,
            Skin::new(true),
            Ground::Raised,
            Rc::new(|_, _, _| {}),
        );
        assert_eq!(element.a11y_role(), Some(A11yRole::Slider));
        let mut node = accesskit::Node::new(A11yRole::Slider);
        element.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some("After"));
        assert_eq!(node.value(), Some("100%"));
        assert_eq!(node.numeric_value(), Some(100.));
        assert_eq!(node.min_numeric_value(), Some(0.));
        assert_eq!(node.max_numeric_value(), Some(100.));
        assert_eq!(node.numeric_value_step(), Some(1.));
        for action in [
            accesskit::Action::Focus,
            accesskit::Action::SetValue,
            accesskit::Action::Increment,
            accesskit::Action::Decrement,
        ] {
            assert!(node.supports_action(action));
        }
    });
}
