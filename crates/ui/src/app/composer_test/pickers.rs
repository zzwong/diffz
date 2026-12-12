use super::*;
use diffz_core::domain::SavedReply;

fn picker(cx: &mut VisualTestContext, app: &Entity<Workbench>, step: SlashMenu, items: usize) {
    let scroll = cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        assert_eq!(a.composer.comment_slash, Some(step));
        assert!(a.discard_candidate.is_none());
        a.composer.menu_scroll.clone()
    });
    let form = cx.debug_bounds("line-comment").unwrap();
    inside(cx, form, &["comment-slash-menu"]);
    let menu = cx.debug_bounds("comment-slash-menu").unwrap();
    inside(cx, menu, &["comment-menu-rows"]);
    assert!(cx.debug_bounds("discard-line").is_none());
    assert!(cx.debug_bounds("done-line").is_none());
    let rows = scroll.bounds();
    for i in 0..items {
        let item = scroll.bounds_for_item(i).unwrap();
        assert!(
            item.size.height > px(0.) && item.size.width > px(0.) && rows.intersect(&item) == item,
            "{step:?} item {i}: {item:?} outside {rows:?}"
        );
    }
    assert_eq!(scroll.max_offset(), point(px(0.), px(0.)), "{step:?}");
}

fn writing(cx: &mut VisualTestContext, app: &Entity<Workbench>, menu: Option<SlashMenu>) {
    cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        assert!(a.panel == Panel::Line);
        assert_eq!(a.composer.comment_slash, menu);
        assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
    });
}

#[gpui_kit::test]
fn composer_language_tab_reaches_back_in_both_directions_and_escape_returns_to_writing(
    cx: &mut TestAppContext,
) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("/ down enter up");
    for key in ["tab", "tab", "shift-tab"] {
        press(cx, key);
        picker(cx, &app, SlashMenu::Language, 7);
        cx.update(|w, c| {
            let editor = &app.read(c).composer;
            assert!(editor.menu_focus.contains_focused(w, c));
            assert!(editor.menu_back.is_focused(w));
        });
    }
    press(cx, "enter");
    writing(cx, &app, Some(SlashMenu::Commands));
    picker(cx, &app, SlashMenu::Commands, 4);
    cx.simulate_keystrokes("down enter shift-tab");
    picker(cx, &app, SlashMenu::Language, 7);
    cx.update(|w, c| assert!(app.read(c).composer.menu_back.is_focused(w)));
    press(cx, "escape");
    writing(cx, &app, None);
    cx.update(|_, c| assert_eq!(draft(app.read(c)).body, "/"));
    press(cx, "escape");
    cx.update(|w, c| assert!(app.read(c).diff_focus.is_focused(w)));
}

#[gpui_kit::test]
fn composer_narrow_empty_replies_fit_with_back_and_disabled_save(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("/ down down enter");
    picker(cx, &app, SlashMenu::Replies, 3);
    cx.simulate_keystrokes("up down enter");
    writing(cx, &app, Some(SlashMenu::Replies));
    cx.update(|w, c| {
        let a = app.read(c);
        assert_eq!(a.composer.reply_cursor(w, false), None);
        assert_eq!(draft(a).body, "/");
        assert!(a.settings.saved_replies.is_empty());
    });
    for key in ["shift-tab", "tab"] {
        press(cx, key);
        picker(cx, &app, SlashMenu::Replies, 3);
        cx.update(|w, c| assert!(app.read(c).composer.reply_controls[0].is_focused(w)));
    }
    press(cx, "enter");
    writing(cx, &app, Some(SlashMenu::Commands));
    cx.simulate_keystrokes("escape space x space / down down enter");
    picker(cx, &app, SlashMenu::Replies, 3);
    press(cx, "enter");
    picker(cx, &app, SlashMenu::Replies, 3);
    cx.update(|_, c| assert_eq!(app.read(c).settings.saved_replies.len(), 1));
}

#[gpui_kit::test]
fn composer_saved_replies_skip_disabled_save_on_open_wrap_and_enter(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    cx.update(|_, c| {
        app.update(c, |a, _| {
            a.settings.saved_replies = ["first", "same"]
                .map(|s| SavedReply {
                    title: s.into(),
                    body: s.into(),
                })
                .into();
        })
    });
    cx.simulate_keystrokes("s a m e space / down down enter");
    for (key, expected) in [(None, 1), (Some("up"), 2), (Some("down"), 1)] {
        if let Some(key) = key {
            press(cx, key);
        }
        picker(cx, &app, SlashMenu::Replies, 4);
        cx.update(|w, c| assert_eq!(app.read(c).composer.reply_cursor(w, false), Some(expected)));
    }
    // A stale selection must not activate the disabled row either.
    cx.update(|_, c| app.update(c, |a, _| a.composer.comment_slash_index = 0));
    press(cx, "enter");
    cx.update(|_, c| assert_eq!(draft(app.read(c)).body, "same /"));
    cx.simulate_keystrokes("down tab");
    cx.update(|w, c| assert!(app.read(c).composer.reply_controls[1].is_focused(w)));
    press(cx, "escape");
    writing(cx, &app, None);
    cx.simulate_keystrokes("backspace / down down enter enter");
    writing(cx, &app, None);
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(draft(a).body.ends_with("first"));
        assert_eq!(a.settings.saved_replies.len(), 2);
    });
}

#[gpui_kit::test]
fn composer_empty_draft_selects_the_first_reply_until_the_last_removal(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    cx.update(|_, c| {
        app.update(c, |a, _| {
            a.settings.saved_replies.push(SavedReply {
                title: "First".into(),
                body: "First.".into(),
            })
        })
    });
    let slash = cx.debug_bounds("comment-slash").unwrap().center();
    cx.simulate_click(slash, Default::default());
    picker(cx, &app, SlashMenu::Commands, 4);
    cx.simulate_keystrokes("down down enter up down");
    picker(cx, &app, SlashMenu::Replies, 3);
    cx.update(|_, c| assert_eq!(app.read(c).composer.comment_slash_index, 1));
    press(cx, "shift-tab");
    cx.update(|w, c| assert!(app.read(c).composer.reply_controls[1].is_focused(w)));
    press(cx, "space");
    writing(cx, &app, Some(SlashMenu::Replies));
    picker(cx, &app, SlashMenu::Replies, 3);
    press(cx, "enter");
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(a.active.as_ref().unwrap().drafts.is_empty());
        assert!(a.settings.saved_replies.is_empty());
    });
    press(cx, "escape");
    writing(cx, &app, None);
}

#[gpui_kit::test]
fn composer_constrained_commands_empty_search_and_invalid_table_return_to_writing(
    cx: &mut TestAppContext,
) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("/ z z z");
    picker(cx, &app, SlashMenu::Commands, 1);
    press(cx, "shift-tab");
    writing(cx, &app, None);
    cx.simulate_keystrokes("space / enter tab end backspace");
    picker(cx, &app, SlashMenu::Table, 3);
    cx.simulate_resize(size(px(780.), px(520.)));
    picker(cx, &app, SlashMenu::Table, 3);
    let rows = cx.debug_bounds("comment-menu-rows").unwrap();
    inside(
        cx,
        rows,
        &[
            "comment-menu-back",
            "columns",
            "rows",
            "comment-table-grid",
            "insert-table",
        ],
    );
    press(cx, "escape");
    writing(cx, &app, None);
}
