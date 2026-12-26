use super::*;
use crate::app::rich_ownership_test::{opened, rooted_workbench};
use core::prelude::v1::test;
use diffz_core::{discussion::SOURCE, patch::parse_patch};
use gpui_kit::test::TestWindowExt;

mod arrival;
mod interaction;
mod ranges;
mod reflow;

fn finding(side: Side, start: u32, end: u32, severity: Severity) -> Annotation {
    Annotation {
        anchor: Anchor::Lines {
            path: "a.rs".into(),
            side,
            start,
            end,
        },
        severity,
        source: SOURCE.into(),
        title: format!("Check {start}"),
        body: Some("Check the return value.".into()),
    }
}

fn review() -> Opened {
    let mut review = opened("a.rs", "new");
    let patch = format!(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -10,4 +20,5 @@\n first\n-old\n+{}\n+extra\n after\n last\n",
        "word ".repeat(120)
    );
    review.snapshot = Snapshot::new(
        "Line review".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    );
    for id in [1, 2] {
        review.snapshot.comments.push(ThreadComment {
            id,
            root_id: 1,
            path: "a.rs".into(),
            side: Some(Side::Right),
            line: Some(21),
            start_line: None,
            start_side: None,
            gitlab_refs: None,
            file_level: None,
            body: "What changed?".into(),
            author: "Demo".into(),
            commit_id: String::new(),
            created_at: None,
        });
    }
    review
}

fn setup(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(review(), vec![], c);
            a.annotate_cancel.cancel();
            a.annotator_results = vec![
                finding(Side::Right, 21, 21, Severity::Error),
                finding(Side::Right, 21, 21, Severity::Note),
            ];
            a.merge_annotations();
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
    });
    (app, cx)
}

#[gpui_kit::test]
fn marker_caret_is_not_an_exportable_selection(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.simulate_keystrokes("m");
    cx.update(|_, c| {
        assert_eq!(
            app.read(c).command_blocked(Command::Export),
            Some("Select source text first.")
        );
    });
}

#[gpui_kit::test]
fn marker_pointer_keyboard_and_accessibility_describe_the_same_three_items(
    cx: &mut TestAppContext,
) {
    let (app, cx) = setup(cx);
    for split in [false, true] {
        let hit = cx.update(|w, c| {
            if split {
                app.update(c, |a, c| a.command(Command::Split, w, c));
            }
            w.render_frame(c);
            w.press("m", c);
            w.render_frame(c);
            app.update(c, |a, c| {
                let control = a.source_control(c);
                let mut node = accesskit::Node::new(control.a11y_role().unwrap());
                control.write_a11y_info(&mut node);
                let label = node.description().unwrap();
                assert!(
                    label.contains("Right · line 21 · 3 items · 1 conversation, 2 findings, Error"),
                    "{label}"
                );
                assert!(node.supports_action(accesskit::Action::Click));
                assert!(node.keyboard_shortcut().unwrap().contains("Shift+M"));
                let mut v = a.viewport.as_ref().unwrap().borrow_mut();
                assert_eq!(v.split, split);
                let frame = v.last.clone().unwrap();
                let cards = v.inline_reviews(&frame, &a.annotations);
                assert_eq!(cards.len(), 1);
                assert!(cards[0].detail.starts_with("Showing 1 of 3"));
                let hits = &v.last.as_ref().unwrap().markers;
                assert_eq!(hits.len(), 1);
                let hit = hits[0];
                assert!(hit.selected && hit.marker.conversation);
                assert_eq!(hit.marker.count, 3);
                assert_eq!(hit.marker.severity, Some(Severity::Error));
                assert_eq!(
                    v.comment_hit(hit.bounds.center()).as_ref(),
                    Some(&v.selection.as_ref().unwrap().end)
                );
                hit.bounds.center()
            })
        });
        for pointer in [false, true] {
            if pointer {
                cx.simulate_click(hit, Default::default());
            } else {
                cx.simulate_keystrokes("enter");
            }
            cx.update(|w, c| {
                w.render_frame(c);
                let a = app.read(c);
                let menu = a.marker_panel.as_ref().unwrap();
                assert_eq!(
                    menu.choices,
                    [
                        Target::Thread(1),
                        Target::Report(0),
                        Target::Report(1),
                        Target::NewComment(Side::Right, 21)
                    ]
                );
                assert!(a.panel_focus.is_focused(w));
                assert!(w.find(("marker-choice", 2usize)).visible());
                w.press("m", c);
                w.press("down", c);
                w.render_frame(c);
                w.press("enter", c);
                w.render_frame(c);
                assert!(app.read(c).marker_panel.as_ref().unwrap().visible(0));
                assert!(w.try_find(("marker-choice", 0usize)).is_none());
                assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, Some(0));
                w.press("escape", c);
                w.render_frame(c);
                let a = app.read(c);
                assert!(a.diff_focus.is_focused(w));
                assert_eq!(a.panel, Panel::None);
                assert!(a.active.as_ref().unwrap().drafts.is_empty());
                assert_eq!(
                    a.viewport
                        .as_ref()
                        .unwrap()
                        .borrow()
                        .selection
                        .as_ref()
                        .unwrap()
                        .end
                        .line,
                    21
                );
            });
        }
    }
}

#[gpui_kit::test]
fn marker_keyboard_opens_one_report_and_skips_the_other_split_lane(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.annotator_results = vec![finding(Side::Left, 11, 11, Severity::Warning)];
            a.merge_annotations();
            a.inspector_visible = true;
            a.preferred_widths.overview = 280.;
            a.command(Command::Split, w, c);
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        w.press("m", c);
        w.render_frame(c);
        w.press("enter", c);
        w.render_frame(c);
        assert_eq!(
            app.read(c).marker_panel.as_ref().unwrap().choices,
            [Target::Report(0), Target::NewComment(Side::Left, 11)]
        );
        w.press("enter", c);
        assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, Some(0));
        w.press("escape", c);
        w.render_frame(c);
        w.press("shift-m", c);
        w.render_frame(c);
        w.press("enter", c);
        w.render_frame(c);
        let a = app.read(c);
        assert_eq!(a.panel, Panel::Line);
        assert_eq!(a.composer.reading_threads, [1]);
        assert_eq!(a.line_context.as_ref().unwrap().end.side, Side::Right);
        assert!(a.active.as_ref().unwrap().drafts.is_empty());
    });
}

#[gpui_kit::test]
fn marker_order_context_folding_and_wrap_hit_bounds(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        app.update(c, |a, _| {
            use Side::*;
            a.annotator_results = vec![
                finding(Left, 11, 12, Severity::Warning),
                finding(Right, 23, 23, Severity::Error),
                finding(Right, 19, 19, Severity::Note),
            ];
            a.merge_annotations();
            let mut v = a.viewport.as_ref().unwrap().borrow_mut();
            let step = |v: &mut Viewport, forward| {
                v.step_marker(forward).unwrap();
                let p = &v.selection.as_ref().unwrap().end;
                (p.side, p.line)
            };
            assert_eq!(v.markers.severity((Left, 11)), None);
            assert_eq!(step(&mut v, true), (Right, 21));
            assert_eq!(step(&mut v, true), (Right, 23));
            assert_eq!(v.marker_targets(), [Target::Report(0), Target::Report(1)]);
            let mut old = v.selection.as_ref().unwrap().end.clone();
            old.side = Left;
            old.line = 12;
            v.select_source_line(old);
            assert_eq!(v.marker_targets(), [Target::Report(0), Target::Report(1)]);
            assert_eq!(step(&mut v, true), (Right, 21));
            v.insert_context(0, true, 9, 19, vec!["hidden".into()]);
            assert_eq!(step(&mut v, false), (Right, 19));
            v.configure(true, true, 14.);
            assert!(v.marker_targets().is_empty());
            for expected in [(Right, 21), (Left, 12), (Right, 23), (Right, 21)] {
                assert_eq!(step(&mut v, true), expected);
            }
            assert_eq!(step(&mut v, false), (Right, 23));
            assert_eq!(v.marker_targets(), [Target::Report(1)]);
            step(&mut v, false);
            step(&mut v, false);
            let bounds = Bounds::new(point(px(40.), px(60.)), size(px(520.), px(420.)));
            let frame = v.frame(bounds, w);
            let hit = frame.markers.iter().find(|h| h.selected).unwrap();
            assert_eq!(hit.source, (Right, 21));
            assert!(hit.bounds.left() > bounds.center().x);
            let center = hit.bounds.center();
            assert_eq!(v.marker_hit(center).unwrap().line, 21);
            assert!(
                v.marker_hit(center + point(px(0.), hit.bounds.size.height))
                    .is_none()
            );
            assert!(
                v.comment_hit(center + point(px(0.), hit.bounds.size.height))
                    .is_none()
            );
            v.marker_width = Some(hit.bounds.right() - bounds.left() - px(1.));
            v.frame(bounds, w);
            assert!(v.marker_hit(center).is_none());
            assert!(!v.marker_visible());
            v.marker_width = None;
            v.scroll(0., 80.);
            v.frame(bounds, w);
            assert!(!v.marker_visible());
        })
    });
}

#[gpui_kit::test]
fn marker_range_interior_stays_readable_and_enter_uses_the_moving_end(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        let mut opened = review();
        let root = &mut opened.snapshot.comments[0];
        root.start_line = Some(20);
        root.start_side = Some(Side::Right);
        app.update(c, |a, c| {
            a.install(opened, vec![], c);
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        w.press("m", c);
        w.render_frame(c);
        w.press("shift-up", c);
        w.render_frame(c);
        w.press("enter", c);
        w.render_frame(c);
        assert_eq!(app.read(c).composer.reading_threads, [1]);
        assert_eq!(app.read(c).line_context.as_ref().unwrap().end.line, 20);
        w.press("escape", c);
        w.render_frame(c);
        let v = app.read(c).viewport.as_ref().unwrap().borrow();
        let s = v.selection.as_ref().unwrap();
        assert_eq!((s.start.line, s.end.line), (21, 20));
        assert_eq!(v.last.as_ref().unwrap().markers.len(), 1);
    });
}

#[gpui_kit::test]
fn marker_list_opens_the_scrolled_out_cursor_or_the_clipped_row_clicked(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.annotator_results = vec![finding(Side::Right, 21, 21, Severity::Warning); 24];
            a.merge_annotations();
            c.notify();
        });
        w.render_frame(c);
        w.press("m", c);
        w.render_frame(c);
        assert!(
            app.read(c)
                .status
                .contains("25 items · 1 conversation, 24 findings")
        );
        w.press("enter", c);
        w.render_frame(c);
        w.press("end", c);
        w.render_frame(c);
        assert!(app.read(c).marker_panel.as_ref().unwrap().visible(25));
        w.press("up", c);
        assert!(app.read(c).marker_panel.as_ref().unwrap().visible(24));
    });
    cx.simulate_resize(size(px(800.), px(490.)));
    cx.update(|w, c| {
        w.render_frame(c);
        let menu = app.read(c).marker_panel.as_ref().unwrap();
        assert!(menu.visible(24));
        menu.scroll.set_offset(Default::default());
        w.render_frame(c);
        assert!(!app.read(c).marker_panel.as_ref().unwrap().visible(24));
        w.press("enter", c);
        w.render_frame(c);
        assert_eq!(app.read(c).marker_panel.as_ref().unwrap().report, Some(23));
        w.press("escape", c);
        assert!(app.read(c).diff_focus.is_focused(w));
    });
    for index in [2, 25] {
        let hit = cx.update(|w, c| {
            w.press("enter", c);
            let menu = app.read(c).marker_panel.as_ref().unwrap();
            let row = menu.scroll.bounds_for_item(index).unwrap();
            let edge = if index == 2 {
                menu.scroll.bounds().top()
            } else {
                menu.scroll.bounds().bottom()
            };
            menu.scroll.set_offset(point(px(0.), edge - row.center().y));
            w.render_frame(c);
            let menu = app.read(c).marker_panel.as_ref().unwrap();
            assert!(!menu.visible(index));
            point(row.center().x, edge + px(if index == 2 { 6. } else { -6. }))
        });
        cx.simulate_click(hit, Default::default());
        cx.update(|w, c| {
            let a = app.read(c);
            if index == 2 {
                assert_eq!(a.marker_panel.as_ref().unwrap().report, Some(1));
            } else {
                assert!(a.composer.draft_input.read(c).focus_handle(c).is_focused(w));
                assert_eq!(a.line_context.as_ref().unwrap().end.line, 21);
            }
            w.press("escape", c);
            let a = app.read(c);
            assert!(a.diff_focus.is_focused(w));
            assert!(a.viewport.as_ref().unwrap().borrow().marker_visible());
            assert!(a.active.as_ref().unwrap().drafts.is_empty());
        });
    }
}

#[gpui_kit::test]
fn marker_replacement_invalidates_the_picker_and_fields_keep_m(cx: &mut TestAppContext) {
    let (app, cx) = setup(cx);
    cx.update(|w, c| {
        w.press("m", c);
        w.render_frame(c);
        w.press("enter", c);
        w.render_frame(c);
        assert_eq!(app.read(c).panel, Panel::Markers);
        app.update(c, |a, c| {
            a.annotator_results.clear();
            a.merge_annotations();
            c.notify();
        });
        w.render_frame(c);
        assert_eq!(app.read(c).panel, Panel::None);
        assert!(app.read(c).diff_focus.is_focused(w));
        app.update(c, |a, c| {
            a.install(opened("other.rs", "clean"), vec![], c);
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
        w.press("shift-m", c);
        assert_eq!(app.read(c).status, "No marked lines in this file.");
        app.update(c, |a, c| a.command(Command::Find, w, c));
        w.render_frame(c);
    });
    cx.simulate_keystrokes("m");
    cx.update(|_, c| assert_eq!(app.read(c).find_input.read(c).value().as_ref(), "m"));
}
