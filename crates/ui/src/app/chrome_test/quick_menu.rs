use super::*;
use gpui_kit::point;

fn right_click(cx: &mut VisualTestContext, at: gpui_kit::Point<gpui_kit::Pixels>) {
    cx.simulate_mouse_down(at, MouseButton::Right, Default::default());
    cx.simulate_mouse_up(at, MouseButton::Right, Default::default());
    cx.update(|w, c| w.render_frame(c));
}

#[gpui_kit::test]
fn file_menu_targets_the_clicked_file_but_escape_does_not_switch(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(640.), px(560.)));
    let (first, second) = cx.update(|w, c| {
        let mut source = opened("first.rs", "first");
        source
            .snapshot
            .patch
            .files
            .extend(opened("second.rs", "second").snapshot.patch.files);
        let first = source.snapshot.patch.files[0].id.clone();
        let second = source.snapshot.patch.files[1].id.clone();
        app.update(c, |a, c| {
            a.install(source, vec![], c);
            a.browser.focus.focus(w, c);
        });
        w.render_frame(c);
        (first, second)
    });
    let at = cx.debug_bounds("tree-name-1").unwrap().center();
    cx.simulate_mouse_move(at, None, Default::default());
    right_click(cx, at);
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|w, c| w.render_frame(c));
    assert!(cx.debug_bounds("tooltip-second.rs").is_none());
    cx.update(|w, c| {
        assert!(w.try_find("quick-review").is_some());
        w.press("down", c);
        w.press("escape", c);
        assert!(app.read(c).quick_menu.is_none());
        assert!(app.read(c).browser.focus.is_focused(w));
        assert_eq!(app.read(c).viewport.as_ref().unwrap().borrow().file, first);
    });
    right_click(cx, at);
    cx.update(|w, c| {
        w.click("quick-review", c);
        let prefs = &app.read(c).active.as_ref().unwrap().view.preferences;
        assert!(prefs.reviewed(&second) && !prefs.reviewed(&first));
    });
    right_click(cx, at);
    cx.update(|w, c| {
        w.click("quick-file-comment", c);
        let a = app.read(c);
        assert!(a.panel == Panel::Line);
        let target = &a.line_context.as_ref().unwrap().end;
        assert_eq!(target.file, second);
        assert_eq!(target.line, 0);
    });
}

#[gpui_kit::test]
fn source_menu_copies_whole_lines_or_existing_selections_and_targets_comments(
    cx: &mut TestAppContext,
) {
    cx.update(crate::commands::bind);
    let (app, cx) = rooted_workbench(cx);
    let at = cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("file.rs", "changed value"), vec![], c);
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        let view = app.read(c).viewport.as_ref().unwrap().borrow();
        let frame = view.last.as_ref().unwrap();
        let (row, cell) = frame
            .rows
            .iter()
            .find_map(|row| {
                row.row
                    .cells
                    .iter()
                    .find(|cell| cell.side == Side::Right)
                    .map(|cell| (row, cell))
            })
            .unwrap();
        frame.bounds.origin + point(px(cell.x + cell.gutter + 24.), px(row.y + 10.))
    });
    right_click(cx, at);
    cx.update(|w, c| {
        w.click("quick-copy", c);
        assert_eq!(
            c.read_from_clipboard().unwrap().text().as_deref(),
            Some("changed value")
        );
        assert!(app.read(c).diff_focus.is_focused(w));
        let mut view = app.read(c).viewport.as_ref().unwrap().borrow_mut();
        let selection = view.selection.as_mut().unwrap();
        selection.start.byte_column = 7;
        selection.end.byte_column = 0;
    });
    right_click(cx, at);
    cx.update(|w, c| {
        w.click("quick-copy", c);
        assert_eq!(
            c.read_from_clipboard().unwrap().text().as_deref(),
            Some("changed")
        );
    });
    right_click(cx, at);
    cx.update(|w, c| {
        w.click("quick-comment", c);
        let a = app.read(c);
        assert!(a.panel == Panel::Line && a.quick_menu.is_none());
        let target = &a.line_context.as_ref().unwrap().end;
        assert_eq!((target.side, target.line), (Side::Right, 1));
    });
}
