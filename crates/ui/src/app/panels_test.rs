use super::Panel;
use super::rich_ownership_test::{opened, rooted_workbench};
use crate::commands::Command;
use diffz_adapters::service::Services;
use diffz_core::domain::{Side, SnapshotId, SourcePoint};
use gpui_kit::{Focusable, TestAppContext, px, size, test::TestWindowExt};
use std::sync::Arc;

#[gpui_kit::test]
fn export_keeps_the_destination_visible_and_returns_to_the_diff(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("context.json");
    cx.simulate_resize(size(px(640.), px(560.)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", &"source text ".repeat(500)), vec![], c);
            a.services = Arc::new(Services::new(dir.path(), false).unwrap());
            let mut v = a.viewport.as_ref().unwrap().borrow_mut();
            let point = SourcePoint {
                snapshot: v.snapshot.id.clone(),
                file: v.file.clone(),
                side: Side::Right,
                line: 1,
                byte_column: 0,
            };
            v.select_source_line(point);
            drop(v);
            a.diff_focus.focus(w, c);
            a.command(Command::Export, w, c);
        });
        w.render_frame(c);
        let a = app.read(c);
        assert!(a.export_input.read(c).focus_handle(c).is_focused(w));
        assert!(a.dialog_list.scroll.max_offset().y > px(0.));
        assert!(w.find("export-file").visible());
        w.press("enter", c);
        w.render_frame(c);
        assert!(w.find("export-error").visible());
        app.update(c, |a, c| {
            a.export_input.update(c, |input, c| {
                input.replace_all(path.to_string_lossy().into_owned(), w, c)
            })
        });
    });
    cx.update(|w, c| {
        assert!(app.read(c).export_error.is_none());
        w.press("enter", c);
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(path.exists());
        assert_eq!(a.panel, Panel::None);
        assert!(a.diff_focus.is_focused(w));
        assert!(a.export_context.is_none());
    });

    // An identical selection and destination can belong to a new dialog.
    let second = dir.path().join("second.json");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.command(Command::Export, w, c);
            a.export_input.update(c, |input, c| {
                input.replace_all(second.to_string_lossy().into_owned(), w, c)
            });
            a.export(w, c);
            assert!(a.exporting);
            a.command(Command::Cancel, w, c);
            a.command(Command::Export, w, c);
            a.export(w, c);
        });
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(second.exists());
        assert_eq!(a.panel, Panel::Export);
        assert!(a.export_input.read(c).focus_handle(c).is_focused(w));
        assert!(!a.exporting);
        assert!(a.export_error.is_none());
    });
}

#[gpui_kit::test]
fn dialog_lists_scroll_with_focus_and_never_repeat_a_notice_behind_the_card(
    cx: &mut TestAppContext,
) {
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(640.), px(560.)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", "new"), vec![], c);
            a.diff_focus.focus(w, c);
            a.command(Command::Recent, w, c);
            a.recent_read = None;
            let example = a.recent[0].clone();
            a.recent = (0..20)
                .map(|i| {
                    let mut row = example.clone();
                    row.id = SnapshotId(format!("review-{i}"));
                    row
                })
                .collect();
        });
        w.render_frame(c);
        w.press("shift-tab", c);
        w.render_frame(c);
        w.render_frame(c);
        assert!(w.find(("remove-recent", 19usize)).visible());
        w.press("tab", c);
        w.press("tab", c);
        w.render_frame(c);
        w.render_frame(c);
        assert!(w.find("recent-open").visible());
        app.update(c, |a, _| a.status = "Recent history updated.".into());
        w.render_frame(c);
        assert!(app.read(c).status_message().is_none());
        w.press("escape", c);
        app.update(c, |a, c| a.command(Command::Keys, w, c));
        w.render_frame(c);
        for key in ["pagedown", "end"] {
            w.press(key, c);
            w.render_frame(c);
            assert!(app.read(c).dialog_list.scroll.offset().y < px(0.));
            w.press("home", c);
            assert_eq!(app.read(c).dialog_list.scroll.offset().y, px(0.));
        }
    });
}

#[gpui_kit::test]
fn review_dock_follows_the_inspector_edge_including_at_minimum_width(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1600.), px(800.)));
    for width in [280., 400., 570.] {
        let inspector = cx.update(|w, c| {
            app.update(c, |a, c| {
                a.install(opened("a.rs", "new"), vec![], c);
                a.preferred_widths.overview = width;
                a.inspector_visible = true;
            });
            w.render_frame(c);
            let inspector = w.find("review-overview").bounds();
            app.update(c, |a, c| a.command(Command::Preview, w, c));
            w.render_frame(c);
            let a = app.read(c);
            assert_eq!(a.review_dock(w), Some(inspector.size.width));
            inspector
        });
        let verdict = cx.debug_bounds("wrapped-segment-2").unwrap();
        assert!(verdict.left() >= inspector.left() && verdict.right() <= inspector.right());
        cx.simulate_keystrokes("escape");
    }
}
