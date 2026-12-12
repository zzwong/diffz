use super::{
    Panel,
    rich_ownership_test::{opened, rooted_workbench},
};
use crate::{commands, comment_editor::SlashMenu};
use diffz_core::domain::{Side, ThreadComment};
use gpui_kit::{Focusable, TestAppContext, point, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn composer_marker_focus_and_both_escape_actions(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    let marker = cx.update(|window, cx| {
        let mut review = opened("a.rs", "new");
        review.snapshot.comments.push(ThreadComment {
            id: 1,
            root_id: 1,
            path: "a.rs".into(),
            side: Some(Side::Right),
            line: Some(1),
            start_line: None,
            file_level: None,
            body: "Is this intended?".into(),
            author: "Demo".into(),
            commit_id: String::new(),
            created_at: None,
        });
        app.update(cx, |a, cx| {
            a.install(review, vec![], cx);
            a.showing_home = false;
            a.inspector_visible = true;
            a.overview_width = 280.;
            a.diff_focus.focus(window, cx);
        });
        window.render_frame(cx);
        let view = app.read(cx).viewport.as_ref().unwrap().borrow();
        let frame = view.last.as_ref().unwrap();
        let row = frame
            .rows
            .iter()
            .find(|r| r.row.cells.iter().any(|cell| cell.side == Side::Right))
            .unwrap();
        frame.bounds.origin + point(px(row.row.cells[0].gutter - 12.), px(row.y + 5.))
    });
    cx.simulate_click(marker, Default::default());
    cx.update(|window, cx| {
        window.render_frame(cx);
        let a = app.read(cx);
        assert!(a.composer.reading_thread);
        assert!(a.panel_focus.is_focused(window));
    });
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        assert!(app.read(cx).panel == Panel::None);
        assert!(app.read(cx).diff_focus.is_focused(window));
        window.render_frame(cx);
    });
    cx.simulate_keystrokes("c");
    cx.update(|window, cx| {
        window.render_frame(cx);
        let a = app.read(cx);
        assert!(!a.composer.reading_thread);
        assert!(
            a.composer
                .draft_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    cx.simulate_keystrokes("tab");
    cx.update(|window, cx| {
        let a = app.read(cx);
        assert!(a.panel_focus.contains_focused(window, cx));
        assert!(
            !a.composer
                .draft_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        assert!(a.composer.draft_input.read(cx).value().is_empty());
    });
    for in_input in [false, true] {
        cx.update(|window, cx| {
            app.update(cx, |a, cx| {
                a.composer.comment_slash = Some(SlashMenu::Table);
                if in_input {
                    a.composer
                        .table_rows_input
                        .read(cx)
                        .focus_handle(cx)
                        .focus(window, cx);
                } else {
                    a.panel_focus.focus(window, cx);
                }
                cx.notify();
            });
            window.render_frame(cx);
        });
        cx.simulate_keystrokes("escape");
        cx.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            assert!(a.panel == Panel::Line);
            assert!(a.composer.comment_slash.is_none());
            assert!(
                a.composer
                    .draft_input
                    .read(cx)
                    .focus_handle(cx)
                    .is_focused(window)
            );
        });
    }
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        assert!(app.read(cx).panel == Panel::None);
        assert!(app.read(cx).diff_focus.is_focused(window));
    });
}
