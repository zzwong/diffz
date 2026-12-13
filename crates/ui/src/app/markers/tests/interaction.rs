use super::*;
use gpui_kit::{InputEvent, KeyDownEvent, KeyUpEvent, Keystroke};

pub(super) fn press(w: &mut Window, c: &mut App, key: &'static str, held: bool) -> bool {
    let event = KeyDownEvent {
        keystroke: Keystroke::parse(key).unwrap(),
        is_held: held,
        prefer_character_input: false,
    };
    let handled = !w.dispatch_event(event.to_platform_input(), c).propagate;
    w.render_frame(c);
    handled
}

pub(super) fn release(w: &mut Window, c: &mut App, key: &'static str) {
    let event = KeyUpEvent {
        keystroke: Keystroke::parse(key).unwrap(),
    };
    w.dispatch_event(event.to_platform_input(), c);
    w.render_frame(c);
}

pub(super) fn saved(opened: &mut Opened, line: u32) {
    opened.drafts.push(Draft {
        id: DraftId("saved".into()),
        file: opened.snapshot.patch.files[0].id.clone(),
        snapshot: opened.snapshot.id.clone(),
        side: Side::Right,
        start_line: line - 1,
        line,
        file_level: false,
        body: "saved draft".into(),
        version: 11,
        saved_version: 11,
        published: false,
    });
}

#[gpui_kit::test]
fn marker_hold_does_not_choose_or_edit(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        let mut opened = review();
        saved(&mut opened, 21);
        app.update(c, |a, c| {
            a.install(opened, vec![], c);
            a.diff_focus.focus(w, c);
        });
        w.press("m", c);
        for is_held in [false, true, true] {
            assert!(press(w, c, "enter", is_held));
            assert_eq!(app.read(c).panel, Panel::Markers);
        }
        release(w, c, "enter");
        assert!(press(w, c, "down", true));
        assert_eq!(app.read(c).marker_panel.as_ref().unwrap().cursor, 1);
        w.press("home", c);
        for key in ["space", "enter"] {
            for is_held in [false, true, true] {
                assert!(press(w, c, key, is_held));
            }
            release(w, c, key);
            let a = app.read(c);
            assert_eq!(a.panel, Panel::Line);
            assert_eq!(
                a.composer.draft_input.read(c).value().as_ref(),
                "saved draft"
            );
            assert_eq!(a.active.as_ref().unwrap().drafts[0].version, 11);
            w.press("escape", c);
            w.press("enter", c);
        }
    });
}

#[gpui_kit::test]
fn marker_direct_resume_requires_a_fresh_enter_for_newline(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        let mut opened = review();
        opened.snapshot.comments.clear();
        saved(&mut opened, 21);
        app.update(c, |a, c| {
            a.install(opened, vec![], c);
            a.diff_focus.focus(w, c);
        });
        w.press("m", c);
        for held in [false, true, true] {
            press(w, c, "enter", held);
        }
        release(w, c, "enter");
        let input = app.read(c).composer.draft_input.clone();
        assert_eq!(input.read(c).value().as_ref(), "saved draft");
        w.press("enter", c);
        assert_eq!(input.read(c).value().matches('\n').count(), 1);
    });
}

#[gpui_kit::test]
fn marker_split_needs_uncovered_source_columns(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.files_visible = true;
            a.preferred_widths.files = 282.;
            a.inspector_visible = true;
            a.preferred_widths.overview = 400.;
            a.annotator_results
                .push(finding(Side::Left, 11, 11, Severity::Warning));
            a.merge_annotations();
            a.command(Command::Split, w, c);
        });
        w.render_frame(c);
    });
    for (width, height, split) in [
        (900., 620., false),
        (1360., 900., true),
        (900., 620., false),
    ] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.update(|w, c| {
            for cmd in [
                Command::Wrap,
                Command::ZoomIn,
                Command::ZoomIn,
                Command::Wrap,
            ] {
                app.update(c, |a, c| a.command(cmd, w, c));
                w.render_frame(c);
                w.press("m", c);
                let a = app.read(c);
                assert!(a.settings.split);
                let v = a.viewport.as_ref().unwrap().borrow();
                assert_eq!(v.split, split);
                let frame = v.last.as_ref().unwrap();
                assert!(frame.bounds.size.width <= a.diff_pane_width(w));
                assert!(
                    frame
                        .rows
                        .iter()
                        .flat_map(|p| &p.row.cells)
                        .all(|cell| cell.width - cell.gutter > 4. * v.font_size)
                );
                assert!(v.marker_visible());
                let hit = frame.markers.iter().find(|h| h.selected).unwrap();
                assert_eq!(
                    v.comment_hit(hit.bounds.center()).unwrap(),
                    v.selection.as_ref().unwrap().end
                );
                drop(v);
                w.press("enter", c);
                assert_eq!(app.read(c).panel, Panel::Markers);
                w.press("escape", c);
            }
        });
    }
}

#[gpui_kit::test]
fn marker_reports_include_overlapping_threads_at_the_moving_end(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for split in [false, true] {
        let hit = cx.update(|w, c| {
            let mut opened = review();
            let root = &mut opened.snapshot.comments[0];
            root.start_line = Some(20);
            root.start_side = root.side;
            let mut old = root.clone();
            old.id = 3;
            old.root_id = 3;
            old.side = Some(Side::Left);
            old.start_side = old.side;
            old.start_line = Some(10);
            old.line = Some(12);
            opened.snapshot.comments.push(old);
            app.update(c, |a, c| {
                a.install(opened, vec![], c);
                a.annotate_cancel.cancel();
                a.annotator_results = vec![finding(Side::Right, 20, 20, Severity::Warning)];
                a.merge_annotations();
                if split {
                    a.command(Command::Split, w, c);
                }
                a.diff_focus.focus(w, c);
            });
            w.press("m", c);
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            let hit = v
                .last
                .as_ref()
                .unwrap()
                .markers
                .iter()
                .find(|h| h.selected)
                .unwrap();
            assert_eq!(hit.marker.count, if split { 2 } else { 3 });
            hit.bounds.center()
        });
        for pointer in [false, true] {
            if pointer {
                cx.simulate_click(hit, Default::default());
            } else {
                cx.simulate_keystrokes("enter");
            }
            cx.update(|w, c| {
                w.render_frame(c);
                let menu = app.read(c).marker_panel.as_ref().unwrap_or_else(|| {
                    panic!(
                        "split={split}, pointer={pointer}, panel={:?}",
                        app.read(c).panel
                    )
                });
                assert_eq!(menu.choices[0], Target::Thread(1));
                assert_eq!(menu.choices.len(), if split { 3 } else { 6 });
                assert!(menu.choices.contains(&Target::NewComment(Side::Right, 20)));
                assert_eq!(
                    menu.choices.contains(&Target::NewComment(Side::Left, 10)),
                    !split
                );
                assert_eq!(menu.choices.contains(&Target::Thread(3)), !split);
                w.press("enter", c);
                let a = app.read(c);
                assert_eq!(a.composer.reading_threads, [1]);
                assert_eq!(a.line_context.as_ref().unwrap().end.line, 20);
                assert!(a.active.as_ref().unwrap().drafts.is_empty());
                w.press("escape", c);
                assert!(
                    app.read(c)
                        .viewport
                        .as_ref()
                        .unwrap()
                        .borrow()
                        .marker_visible()
                );
            });
        }
    }
}

#[gpui_kit::test]
fn marker_escape_reveals_the_resumed_range_after_resize(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    for chooser in [false, true] {
        cx.simulate_resize(size(px(1360.), px(900.)));
        let hit = cx.update(|w, c| {
            let mut opened = opened("a.rs", "new");
            let patch = format!(
                "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,40 +1,40 @@\n-old\n+new\n{}",
                " context\n".repeat(39)
            );
            let patch = parse_patch(patch.as_bytes(), Default::default()).unwrap();
            opened.snapshot = Snapshot::new("a.rs".into(), patch, None, vec![]);
            saved(&mut opened, 28);
            app.update(c, |a, c| {
                a.install(opened, vec![], c);
                a.annotate_cancel.cancel();
                if chooser {
                    a.annotator_results = vec![finding(Side::Right, 28, 28, Severity::Note)];
                    a.merge_annotations();
                }
                a.diff_focus.focus(w, c);
            });
            w.render_frame(c);
            let v = app.read(c).viewport.as_ref().unwrap().borrow();
            v.last.as_ref().unwrap().markers[0].bounds.center()
        });
        cx.simulate_click(hit, Default::default());
        cx.update(|w, c| {
            if chooser {
                w.press("enter", c);
            }
            assert_eq!(app.read(c).panel, Panel::Line);
        });
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.update(|w, c| {
            w.press("escape", c);
            let a = app.read(c);
            assert!(a.diff_focus.is_focused(w));
            assert_eq!(a.active.as_ref().unwrap().drafts[0].version, 11);
            let v = a.viewport.as_ref().unwrap().borrow();
            let s = v.selection.as_ref().unwrap();
            assert_eq!((s.start.line, s.end.line), (27, 28));
            assert!(v.marker_visible());
            assert!(v.last.as_ref().unwrap().markers.iter().any(|h| h.selected));
            drop(v);
            w.press("enter", c);
            if chooser {
                w.press("enter", c);
            }
            assert_eq!(app.read(c).panel, Panel::Line);
        });
        cx.simulate_resize(size(px(1360.), px(900.)));
        cx.update(|w, c| {
            w.press("escape", c);
            let a = app.read(c);
            assert!(a.viewport.as_ref().unwrap().borrow().marker_visible());
            assert_eq!(a.active.as_ref().unwrap().drafts[0].version, 11);
        });
    }
}

#[gpui_kit::test]
fn marker_hints_expire_without_clearing_diagnostics(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        w.press("m", c);
        let old = app.read(c).status.clone();
        assert!(old.contains("3 items"));
        w.press("down", c);
        assert_ne!(app.read(c).status, old);
        w.press("m", c);
        app.update(c, |a, c| {
            a.annotator_results.clear();
            a.merge_annotations();
            c.notify();
        });
        w.render_frame(c);
        assert_ne!(app.read(c).status, old);
        w.press("m", c);
        w.press("enter", c);
        w.press("escape", c);
        assert!(!app.read(c).status.contains("conversation"));
        w.press("m", c);
        app.update(c, |a, c| {
            a.status = "Could not save.".into();
            a.refresh_markers();
            c.notify();
        });
        w.press("down", c);
        assert_eq!(app.read(c).status, "Could not save.");
        w.press("m", c);
        app.update(c, |a, c| a.install(opened("new.rs", "other"), vec![], c));
        w.render_frame(c);
        assert!(!app.read(c).status.contains("conversation"));
    });
}

#[gpui_kit::test]
fn marker_enter_reveals_and_opens_without_repeating_into_the_list(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.command(Command::Wrap, w, c);
            a.command(Command::Split, w, c);
        });
        w.press("m", c);
        app.update(c, |a, c| {
            a.viewport.as_ref().unwrap().borrow_mut().scroll(0., 240.);
            c.notify();
        });
        w.render_frame(c);
        app.update(c, |a, c| {
            assert!(!a.viewport.as_ref().unwrap().borrow().marker_visible());
            let mut node = accesskit::Node::new(accesskit::Role::Document);
            a.source_control(c).write_a11y_info(&mut node);
            assert!(!node.supports_action(accesskit::Action::Click));
        });
        for held in [false, true, true] {
            press(w, c, "enter", held);
            assert_eq!(app.read(c).panel, Panel::Markers);
            assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, None);
            assert!(
                app.read(c)
                    .viewport
                    .as_ref()
                    .unwrap()
                    .borrow()
                    .marker_visible()
            );
        }
        release(w, c, "enter");
        w.press("enter", c);
        assert_eq!(app.read(c).composer.reading_threads, [1]);
        w.press("escape", c);
        assert!(app.read(c).diff_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn marker_release_cannot_choose_from_a_replacement_list(cx: &mut TestAppContext) {
    for repaint in [false, true] {
        for choice in [1, 3] {
            replacement_release(cx, repaint, choice);
        }
    }
}

fn replacement_release(cx: &mut TestAppContext, repaint: bool, choice: usize) {
    let (app, cx) = setup(cx);
    cx.simulate_keystrokes("m enter");
    let hit = cx.update(|w, _| w.find(("marker-choice", choice)).bounds().center());
    cx.simulate_mouse_down(hit, MouseButton::Left, Default::default());
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.command(Command::Cancel, w, c);
            a.annotator_results[0].title = "Replacement".into();
            a.merge_annotations();
            assert!(a.open_marker(w, c));
        });
        if repaint {
            w.render_frame(c);
        }
        w.dispatch_event(
            MouseUpEvent {
                position: hit,
                button: MouseButton::Left,
                click_count: 1,
                ..Default::default()
            }
            .to_platform_input(),
            c,
        );
        assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, None);
    });
}

#[gpui_kit::test]
fn marker_choice_uses_the_live_cursor_before_the_first_paint(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        w.press("m", c);
        // Dispatch can redraw a dirty window. Keep the keys in one update.
        app.update(c, |a, c| {
            a.files_visible = false;
            a.files_peek.open = true;
            assert!(a.open_marker(w, c));
            for key in ["end", "up", "space"] {
                a.handle_keys(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    w,
                    c,
                );
            }
            assert!(!a.files_peek.shown());
            assert_eq!(a.marker_panel.as_ref().unwrap().report, Some(1));
        });
        release(w, c, "space");
        w.press("escape", c);
        assert!(app.read(c).diff_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn marker_fallback_preserves_old_context_and_long_numbers(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    let patch = b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n\
        @@ -999998,3 +1000000,3 @@\n first\n-old\n+new\n last\n";
    cx.update(|w, c| {
        let mut review = opened("a.rs", "new");
        let patch = parse_patch(patch, Default::default()).unwrap();
        review.snapshot = Snapshot::new("a.rs".into(), patch, None, vec![]);
        app.update(c, |a, c| {
            a.install(review, vec![], c);
            a.annotate_cancel.cancel();
            a.files_visible = true;
            a.inspector_visible = true;
            a.preferred_widths.files = 405.;
            a.preferred_widths.overview = 280.;
            a.annotator_results = vec![finding(Side::Left, 999998, 999998, Severity::Note)];
            a.merge_annotations();
            a.command(Command::Split, w, c);
            a.command(Command::ZoomIn, w, c);
            a.command(Command::ZoomIn, w, c);
            a.diff_focus.focus(w, c);
        });
        w.press("m", c);
        app.update(c, |a, c| {
            let mut v = a.viewport.as_ref().unwrap().borrow_mut();
            assert!(!v.split && v.marker_visible());
            let end = &v.selection.as_ref().unwrap().end;
            assert_eq!((end.side, end.line), (Side::Left, 999998));
            assert!(
                v.marker_label()
                    .unwrap()
                    .contains("Left · line 999998 / Right · line 1000000")
            );
            v.insert_context(0, true, 999997, 999999, vec!["above".into()]);
            v.insert_context(0, false, 1000001, 1000003, vec!["below".into()]);
            c.notify();
        });
        w.render_frame(c);
    });
    for (width, split) in [(1360., true), (900., false)] {
        cx.simulate_resize(size(px(width), px(620.)));
        let hit = cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            let v = a.viewport.as_ref().unwrap().borrow();
            assert_eq!(v.split, split);
            assert_eq!(v.expanded.get(&0), Some(&(1, 1)));
            assert_eq!(v.marker_targets(), [Target::Report(0)]);
            let frame = v.last.as_ref().unwrap();
            let target = frame.markers.iter().find(|h| h.selected).unwrap();
            assert!(target.bounds.right() < frame.bounds.left() + a.diff_pane_width(w));
            assert!(
                frame
                    .rows
                    .iter()
                    .flat_map(|r| &r.row.cells)
                    .all(|cell| cell.width >= v.minimum_lane_width(!split, w))
            );
            target.bounds.center()
        });
        cx.simulate_click(hit, Default::default());
        cx.update(|w, c| {
            w.render_frame(c);
            let menu = app.read(c).marker_panel.as_ref().unwrap();
            assert_eq!(menu.choices[0], Target::Report(0));
            assert_eq!(menu.choices[1], Target::NewComment(Side::Left, 999998));
            assert_eq!(menu.choices.len(), if split { 2 } else { 3 });
            w.press("enter", c);
            assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, Some(0));
            assert!(!app.read(c).status.contains("1 item"));
            w.press("escape", c);
        });
    }
}
