use super::{ContextKind, Workbench};
use crate::{
    app::rich_ownership_test::{opened, rooted_workbench},
    commands::Command,
};
use diffz_adapters::service::Services;
use diffz_core::{domain::*, presentation, provider::Opened};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{Context, TestAppContext, Window, px, size};
use serde_json::json;
use std::sync::Arc;

fn comparison() -> Opened {
    patch_with_start("start.rs")
}

fn patch_with_start(name: &str) -> Opened {
    let lines = (1..=100)
        .map(|i| format!("+## line {i}\n"))
        .collect::<String>();
    let patch = format!(
        "diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1,100 @@\n-old\n{lines}diff --git a/retry.rs b/retry.rs\n--- a/retry.rs\n+++ b/retry.rs\n@@ -1 +1,2 @@\n-u32\n+u8\n+retry\n"
    );
    let mut review = opened(name, "new");
    review.snapshot = Snapshot::new(
        "Retry".into(),
        diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    );
    let s = &mut review.snapshot;
    s.local = Some(LocalRepository {
        root: "/example".into(),
        base: Some("a".repeat(40)),
        capture: LocalCapture::Compare,
    });
    s.local_head = Some("b".repeat(40));
    review.drafts.push(Draft {
        id: DraftId("note".into()),
        snapshot: s.id.clone(),
        file: s.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 70,
        line: 70,
        file_level: false,
        body: "Keep this note".into(),
        version: 1,
        saved_version: 1,
        published: false,
    });
    review
}

fn report() -> String {
    json!({
        "version":1,"tool":"API check","repository":"/example","base":"a".repeat(40),"head":"b".repeat(40),
        "coverage":"Only public types","complete":false,
        "findings":[{"path":"retry.rs","side":"Right","start":1,"end":2,"title":"Narrowed","explanation":"Check the caller. ".repeat(150)},
                    {"path":"caller.rs","side":"Right","start":1,"title":"Outside","explanation":"Not in the patch."}]
    }).to_string()
}

fn enter(app: &mut Workbench, path: &std::path::Path, w: &mut Window, c: &mut Context<Workbench>) {
    app.command(Command::OpenFindings, w, c);
    app.report_input.update(c, |input, c| {
        input.set_value(path.to_string_lossy().into_owned(), w, c)
    });
    app.load_report(w, c);
}

#[gpui_kit::test]
fn report_jump_preserves_review_and_restores_scrolled_search(cx: &mut TestAppContext) {
    for split in [true, false] {
        let (view, v) = rooted_workbench(cx);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        let services = Arc::new(Services::new(dir.path(), false).unwrap());
        v.simulate_resize(size(px(if split { 900. } else { 1360. }), px(700.)));
        v.update(|w, c| {
            view.update(c, |app, c| {
                app.settings.split = split;
                app.showing_home = false;
                app.install(comparison(), vec![], c);
                app.services = services;
                app.search_hits =
                    presentation::find(&app.active.as_ref().unwrap().snapshot, "line 70", 100);
                app.navigate_hit(true, c);
                app.diff_focus.focus(w, c);
            });
            w.render_frame(c);
            w.render_frame(c);
        });
        std::fs::write(&path, "{}").unwrap();
        v.update(|w, c| view.update(c, |app, c| enter(app, &path, w, c)));
        v.run_until_parked();
        v.update(|w, c| {
            assert!(view.read(c).report.error.is_some());
            assert!(view.read(c).annotations.is_empty());
            w.press("escape", c);
            view.update(c, |a, c| {
                a.command(Command::NextFile, w, c);
                a.navigate_hit(true, c);
            });
            w.render_frame(c);
            w.render_frame(c);
        });
        std::fs::write(&path, report()).unwrap();
        v.update(|w, c| view.update(c, |app, c| enter(app, &path, w, c)));
        v.run_until_parked();
        v.update(|w, c| {
            w.render_frame(c);
            w.render_frame(c);
            let a = view.read(c);
            assert_eq!(a.shown_kind(), ContextKind::Annotations);
            assert_eq!(a.annotations.len(), 1);
            assert_eq!(a.kind_count(ContextKind::Annotations), Some(2));
            let before = a
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .anchor
                .clone()
                .unwrap();
            assert!(before.point.line > 1);
            w.press("pagedown", c);
            w.render_frame(c);
            w.press("home", c);
            w.render_frame(c);
            assert!(view.read(c).report_jump_focus.is_focused(w));
            w.press("enter", c);
            w.render_frame(c);
            let a = view.read(c);
            assert!(a.can_return_from_report());
            assert!(a.diff_focus.is_focused(w));
            let sel = a
                .viewport
                .as_ref()
                .unwrap()
                .borrow()
                .selection
                .clone()
                .unwrap();
            assert_eq!((sel.start.line, sel.end.line), (1, 2));
            assert_ne!(before.point.file, sel.start.file);
            w.press("alt-left", c);
            w.render_frame(c);
            w.render_frame(c);
            let a = view.read(c);
            assert!(a.diff_focus.is_focused(w));
            assert!(!a.can_return_from_report());
            let viewport = a.viewport.as_ref().unwrap().borrow();
            assert_eq!(viewport.file, before.point.file);
            assert_eq!(viewport.selection.as_ref().unwrap().start.line, 70);
            assert_eq!(viewport.active_search.as_ref().unwrap().start.line, 70);
            let after = viewport.anchor.as_ref().unwrap();
            assert_eq!(before.point.line, after.point.line);
            assert!((before.viewport_y - after.viewport_y).abs() < 1.);
            assert_eq!(a.active.as_ref().unwrap().drafts[0].body, "Keep this note");
        });
    }
}

#[gpui_kit::test]
fn changing_the_path_clears_the_previous_error_or_pending_read(cx: &mut TestAppContext) {
    let (view, v) = rooted_workbench(cx);
    v.update(|w, c| {
        view.update(c, |app, c| {
            app.install(comparison(), vec![], c);
            app.showing_home = false;
            enter(app, std::path::Path::new("relative"), w, c);
            assert!(app.report.error.is_some());
            app.report_input
                .update(c, |input, c| input.replace_all("/example/new.json", w, c));
        });
    });
    v.update(|w, c| {
        view.update(c, |app, c| {
            assert!(app.report.error.is_none());
            app.load_report(w, c);
            assert!(app.report.task.is_some());
            app.report_input
                .update(c, |input, c| input.replace_all("/example/other.json", w, c));
        });
    });
    v.update(|_, c| assert!(view.read(c).report.task.is_none()));
}

#[gpui_kit::test]
fn report_reveals_the_jump_button_after_long_coverage(cx: &mut TestAppContext) {
    let (view, v) = rooted_workbench(cx);
    v.simulate_resize(size(px(640.), px(560.)));
    v.update(|w, c| {
        view.update(c, |app, c| {
            app.install(comparison(), vec![], c);
            app.showing_home = false;
            let data = report().replace("Only public types", &"Only public types. ".repeat(80));
            let r = diffz_core::findings::check(
                &app.active.as_ref().unwrap().snapshot,
                data.as_bytes(),
            )
            .unwrap();
            app.report.install(r);
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Annotations, w, c);
            app.focus_report_action(w, c);
        });
        w.render_frame(c);
        w.render_frame(c);
        assert!(w.find("jump-finding").visible());
        w.press("shift-tab", c);
        w.render_frame(c);
        assert!(w.find("next-finding").visible());
        w.press("enter", c);
        w.render_frame(c);
        assert_eq!(view.read(c).report.selected, 1);
        assert!(w.find("next-finding").visible());
    });
}

#[gpui_kit::test]
fn changing_revision_drops_loaded_and_in_flight_reports(cx: &mut TestAppContext) {
    let (view, v) = rooted_workbench(cx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.json");
    std::fs::write(&path, report()).unwrap();
    v.update(|w, c| {
        view.update(c, |app, c| {
            app.install(comparison(), vec![], c);
            app.showing_home = false;
            app.services = Arc::new(Services::new(dir.path(), false).unwrap());
            let r = diffz_core::findings::check(
                &app.active.as_ref().unwrap().snapshot,
                report().as_bytes(),
            )
            .unwrap();
            app.report.install(r);
            app.merge_annotations();
            assert_eq!(app.annotations.len(), 1);
            app.report.selected = 1;
            app.jump_report(w, c);
            assert!(!app.can_return_from_report());
            enter(app, &path, w, c);
            assert!(app.report.task.is_some());
            app.install(opened("next.rs", "other"), vec![], c);
        })
    });
    v.run_until_parked();
    v.update(|_, c| {
        let a = view.read(c);
        assert!(a.report.loaded.is_none() && a.annotations.is_empty());
        assert!(a.report.task.is_none());
        assert!(a.command_blocked(Command::OpenFindings).is_some());
    });
}

#[gpui_kit::test]
fn returning_to_rendered_markdown_restores_the_block_and_offset(cx: &mut TestAppContext) {
    let (view, v) = rooted_workbench(cx);
    v.update(|w, c| {
        view.update(c, |app, c| {
            app.settings.rich = true;
            app.showing_home = false;
            app.install(patch_with_start("start.md"), vec![], c);
            let report = diffz_core::findings::check(
                &app.active.as_ref().unwrap().snapshot,
                report().as_bytes(),
            )
            .unwrap();
            app.report.install(report);
            app.merge_annotations();
        });
        w.render_frame(c);
        view.update(c, |app, c| {
            let list = &app.rich_cache.as_ref().unwrap().list;
            let mut top = list.logical_scroll_top();
            top.item_ix = 40;
            top.offset_in_item = px(8.);
            list.scroll_to(top);
            app.jump_report(w, c);
            assert!(app.rich_cache.is_none());
            app.return_from_report(w, c);
        });
        w.render_frame(c);
        let after = view
            .read(c)
            .rich_cache
            .as_ref()
            .unwrap()
            .list
            .logical_scroll_top();
        assert_eq!(after.item_ix, 40);
        assert_eq!(after.offset_in_item, px(8.));
    });
}
