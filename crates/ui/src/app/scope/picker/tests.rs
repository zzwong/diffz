use super::*;
use crate::{
    app::rich_ownership_test::{opened, rooted_workbench},
    commands::Command,
};
use core::prelude::v1::test;
use gpui_kit::test::{TestEventExt, TestWindowExt};

impl ScopeState {
    pub(in crate::app) fn assert_pointer(&self, index: usize, offset: usize) {
        let Page::Pointer {
            index: at,
            offset: start,
            evidence,
        } = &self.picker.page
        else {
            panic!("expected a pointer disclosure");
        };
        assert_eq!((*at, *start), (index, offset));
        assert!(Arc::ptr_eq(
            evidence,
            self.picker.evidence.as_ref().unwrap()
        ));
        assert!(
            self.picker.visible(1),
            "painted {:?}, row {:?}, offset {:?}",
            self.picker.painted.get(),
            self.picker.scroll.bounds_for_item(2),
            self.picker.scroll.offset()
        );
        if offset != 0 {
            assert!(
                self.picker
                    .pointer
                    .as_ref()
                    .unwrap()
                    .lines
                    .join("")
                    .contains(r"\x09\x0a\x5c\xff")
            );
        }
    }
    #[track_caller]
    pub(in crate::app) fn assert_save_visible(&self) {
        let picker = &self.picker;
        assert_eq!(picker.cursor, 1);
        assert!(
            picker.visible(picker.cursor),
            "save group outside the scroll mask"
        );
        assert!(picker.press.get().is_none());
    }
    pub(in crate::app) fn pointer_target(&self) -> Point<Pixels> {
        let bounds = self.picker.painted.get().unwrap();
        point(bounds.center().x, bounds.bottom() - design::SPACE_20)
    }
    pub(in crate::app) fn assert_done_disabled(&self) {
        let last = self.picker.rows.last().unwrap();
        assert_eq!(last.label, "Mark Review Done…");
        assert!(last.pick.is_none());
    }
    pub(in crate::app) fn assert_refusal(&self, reason: Unavailable) {
        assert_eq!(self.picker.error, Some(reason.to_string()));
        assert!(self.picker.message.is_none());
        assert!(self.picker.visible(0));
    }
}

fn oid(i: usize) -> Oid {
    Oid::parse(&format!("{i:010x}{}", "b".repeat(30))).unwrap()
}

fn graph(count: usize) -> ScopeOptions {
    ScopeOptions {
        base: oid(0),
        head: oid(count),
        since: Err(Unavailable::NoCompletion),
        commits: Ok((1..=count)
            .map(|i| ScopeCommit {
                oid: oid(i),
                subject: format!("Change {i}"),
                parents: vec![oid(i - 1)],
            })
            .collect()),
        local: None,
    }
}

#[test]
fn git_failures_leave_everything_available_and_explain_the_failed_request() {
    for reason in [Unavailable::GitVersion, Unavailable::Read] {
        let mut picker = Picker::default();
        picker.loaded(Err(reason), false);
        assert!(picker.rows[0].pick == Some(Pick::Compare(ReviewScope::Everything)));
        assert_eq!(picker.rows.len(), 3);
        for row in &picker.rows[1..] {
            assert!(row.pick.is_none());
            assert_eq!(row.detail, reason.to_string());
        }
        picker.failed(reason);
        assert_eq!(picker.error, Some(reason.to_string()));
    }
    for reason in [
        Unavailable::ComparisonMismatch,
        Unavailable::HiddenSubmodule,
        Unavailable::HiddenSinceCompletion,
        Unavailable::Unverified,
    ] {
        let mut picker = Picker::default();
        picker.failed(reason);
        picker.loaded(Ok(local_graph()), false);
        assert_eq!(picker.error, Some(reason.to_string()));
        assert_eq!(picker.message, None);
        assert!(picker.rows[0].pick == Some(Pick::Compare(ReviewScope::Everything)));
    }
}

#[test]
fn an_empty_disclosure_offers_a_new_check_not_an_acknowledgment() {
    let mut picker = Picker::default();
    let opts = local_graph();
    let empty = LocalDisclosure {
        source: SnapshotId("demo".into()),
        root: "demo".into(),
        base: opts.base.clone(),
        head: opts.head.clone(),
        expected: None,
        tips: vec![],
        missing_tips: vec![],
        changes: vec![],
    };
    picker.refused(Arc::new(empty), opts);
    assert!(picker.page == Page::Main && picker.evidence.is_none());
    assert_eq!(picker.error, Some(Unavailable::Unverified.to_string()));
    assert!(matches!(
        picker.rows.last().unwrap().pick,
        Some(Pick::Page(Page::Confirm(LocalAction::Done { .. })))
    ));
}

#[test]
fn endpoint_subjects_escape_controls_without_disguising_literal_escapes() {
    let padding = " ".repeat(160);
    for mut options in [graph(4), local_graph()] {
        let commits = options.commits.as_mut().unwrap();
        commits[0].subject =
            "Café e\u{301} 東京 'fix' \u{202e}x\u{202c}\u{2066}y\u{2069}\\u{202e}".into();
        commits[1].subject =
            "\0\t\n\u{7f}\u{85}\u{61c}\u{200b}\u{200e}\u{2028}\u{2060}\u{feff}".into();
        commits[2].subject = format!("{padding}Keep the heading");
        commits[3].subject = format!("Update{padding}the\u{2003}file  ");
        let mut picker = Picker::default();
        picker.loaded(Ok(options), false);
        for page in [Page::From, Page::To(oid(1))] {
            picker.page(page);
            assert_eq!(
                picker.rows[2].label,
                r"Café é 東京 'fix' \u{202e}x\u{202c}\u{2066}y\u{2069}\\u{202e}"
            );
            assert_eq!(
                picker.rows[3].label,
                r"\u{0}\u{9}\u{a}\u{7f}\u{85}\u{61c}\u{200b}\u{200e}\u{2028}\u{2060}\u{feff}"
            );
            assert_eq!(picker.rows[4].label, "Keep the heading");
            assert_eq!(picker.rows[5].label, "Update the file");
        }
    }
}

#[test]
fn an_incomplete_graph_does_not_hide_a_verified_completion() {
    let mut opts = graph(2);
    let event = Completion {
        sequence: 7,
        head: oid(1),
    };
    opts.since = Ok(event.clone());
    opts.commits = Err(Unavailable::Incomplete);
    let mut p = Picker::default();
    p.loaded(Ok(opts), false);
    assert!(p.rows[1].pick == Some(Pick::Compare(ReviewScope::Since(event))));
    assert!(p.rows[2].pick.is_none());
    assert_eq!(p.rows[2].detail, Unavailable::Incomplete.to_string());
}

#[gpui_kit::test]
fn shortcut_sheet_reveals_scope_on_tab_and_resize(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1360.), px(900.)));
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", "a"), vec![], c);
            a.diff_focus.focus(w, c);
        })
    });
    cx.run_until_parked();
    let i = commands::SHEET
        .iter()
        .flat_map(|group| group.rows)
        .position(|row| matches!(row.keys, commands::SheetKeys::Run([Command::Scope])))
        .unwrap();
    cx.update(|w, c| {
        app.update(c, |a, c| a.command(Command::Keys, w, c));
        w.render_frame(c);
        // Close precedes the runnable shortcuts. Fixed hints are not tab stops.
        w.press("tab", c);
        for row in commands::SHEET
            .iter()
            .flat_map(|group| group.rows)
            .take(i + 1)
        {
            if matches!(row.keys, commands::SheetKeys::Run(_)) {
                w.press("tab", c);
            }
        }
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        for key in [None, Some("tab"), Some("shift-tab")] {
            if let Some(key) = key {
                w.press(key, c);
            }
            w.render_frame(c);
            w.render_frame(c);
            let row = w.find(("sheet-row", i + usize::from(key == Some("tab"))));
            assert!(
                row.visible()
                    && row.bounds().bottom() < w.viewport_size().height - design::BAR_HEIGHT
            );
        }
        w.press("enter", c);
        assert!(app.read(c).panel == Panel::Scope);
        w.press("escape", c);
        assert!(app.read(c).diff_focus.is_focused(w));
    });
}

#[gpui_kit::test]
fn hosted_endpoint_needs_an_uninterrupted_visible_press(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1360.), px(900.)));
    cx.update(|w, c| {
        w.activate_window();
        app.update(c, |a, c| {
            let mut review = crate::app::conversation::workbench_tests::entire_review();
            review.snapshot.remote.as_mut().unwrap().provider = ProviderId::GITHUB;
            a.install(review, vec![], c);
            a.diff_focus.focus(w, c);
        })
    });
    cx.run_until_parked();
    cx.update(|w, c| w.render_frame(c));
    let trigger = cx.debug_bounds("review-scope").unwrap();
    cx.simulate_click(trigger.center(), Default::default());
    cx.run_until_parked();
    cx.update(|w, c| {
        app.update(c, |a, c| {
            assert!(a.panel == Panel::Scope);
            a.scope.picker.loaded(Ok(graph(50)), false);
            c.notify();
        });
        w.render_frame(c);
        for key in ["down", "enter", "enter"] {
            w.press(key, c);
        }
        let p = &app.read(c).scope.picker;
        assert!(p.page == Page::To(oid(0)));
        assert_eq!(p.cursor, 51);
        assert!(p.visible(p.cursor));
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        w.render_frame(c);
        let p = &app.read(c).scope.picker;
        assert!(p.visible(p.cursor));
        p.scroll.set_offset(Default::default());
        w.render_frame(c);
        assert!(!app.read(c).scope.picker.visible(51));
        w.press("enter", c);
        let p = &app.read(c).scope.picker;
        assert!(p.visible(51) && p.page == Page::To(oid(0)));
        let list = p.scroll.clone();
        let offset = list.offset();
        w.key_down("enter", false, c);
        assert!(app.read(c).scope.picker.press.get().is_some());
        list.set_offset(Default::default());
        w.render_frame(c);
        list.set_offset(offset);
        w.render_frame(c);
        w.key_down("enter", true, c);
        w.key_up("enter", c);
        let p = &app.read(c).scope.picker;
        assert!(p.visible(51) && p.page == Page::To(oid(0)));
        w.press("escape", c);
        assert!(app.read(c).scope_focus.is_focused(w));
    });
}

fn local_graph() -> ScopeOptions {
    ScopeOptions {
        local: Some(LocalOptions {
            root: "demo".into(),
            linked: None,
            choices: vec![],
        }),
        ..graph(50)
    }
}

#[gpui_kit::test]
fn local_choices_use_the_live_cursor_without_a_paint(cx: &mut TestAppContext) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", "a"), vec![], c);
            a.diff_focus.focus(w, c);
        });
        w.render_frame(c);
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        app.update(c, |a, c| {
            assert_eq!(a.scope_blocker(), None);
            a.open_scope(w, c);
            a.scope.picker.loaded(Ok(local_graph()), false);
            a.resume_scope_navigation(w, c);
            for key in ["down", "enter", "end", "up", "space", "enter"] {
                a.handle_keys(
                    &KeyDownEvent {
                        keystroke: Keystroke::parse(key).unwrap(),
                        is_held: false,
                        prefer_character_input: false,
                    },
                    w,
                    c,
                );
                if key == "space" {
                    assert!(a.scope.picker.page == Page::To(oid(49)));
                }
            }
            assert_eq!(
                a.scope.picker.message.as_deref(),
                Some("Verifying the comparison…")
            );
            a.command(Command::Cancel, w, c);
        });
    });
}

#[gpui_kit::test]
fn a_clipped_from_row_selects_the_endpoint_on_the_first_click(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    let target = cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", "a"), vec![], c);
            a.set_panel(Panel::Scope);
            a.panel_focus.focus(w, c);
            a.scope.picker.loaded(Ok(local_graph()), false);
            a.scope.picker.page(Page::From);
            c.notify();
        });
        w.render_frame(c);
        let scroll = app.read(c).scope.picker.scroll.clone();
        let row = scroll.bounds_for_item(6).unwrap();
        scroll.set_offset(point(px(0.), scroll.bounds().top() - row.top() - px(2.)));
        w.render_frame(c);
        assert!(!app.read(c).scope.picker.visible(5));
        row.center() + scroll.offset()
    });
    cx.simulate_click(target, Default::default());
    cx.update(|_, c| assert!(app.read(c).scope.picker.page == Page::To(oid(4))));
}

#[gpui_kit::test]
fn scoped_tree_opens_a_clipped_file_without_changing_the_full_tree(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    let target = cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", "old"), vec![], c);
            let mut snapshot = opened("a.rs", "first").snapshot;
            for n in 10..50 {
                snapshot
                    .patch
                    .files
                    .extend(opened(&format!("b{n}.rs"), "other").snapshot.patch.files);
            }
            a.display_scope(
                ReviewScope::Range {
                    from: oid(1),
                    to: oid(2),
                },
                oid(1),
                oid(2),
                Arc::new(snapshot),
                w,
                c,
            );
            a.tree().focus.focus(w, c);
            c.notify();
        });
        w.render_frame(c);
        w.press("end", c);
        w.render_frame(c);
        let list = app.read(c).tree().list.clone();
        list.scroll_by(px(-2.));
        w.render_frame(c);
        let tree = app.read(c).tree();
        assert!(!tree.cursor_visible(w));
        list.bounds_for_item(tree.cursor).unwrap().center()
    });
    cx.simulate_click(target, Default::default());
    cx.update(|w, c| {
        let a = app.read(c);
        let v = a.displayed_viewport().unwrap();
        let v = v.borrow();
        assert_eq!(v.snapshot.file(&v.file).unwrap().display_path(), "b49.rs");
        assert!(a.tree().cursor_visible(w));
        assert!(a.diff_focus.is_focused(w));
        assert_eq!(a.browser.cursor, 0);
        assert!(a.view_task.is_none());
    });
}

#[gpui_kit::test]
fn pending_full_saves_block_scope_and_a_cancelled_read_cannot_replace_the_next_picker(
    cx: &mut TestAppContext,
) {
    cx.update(commands::bind);
    let (app, cx) = rooted_workbench(cx);
    cx.update(|w, c| {
        app.update(c, |a, c| {
            a.install(opened("a.rs", "a"), vec![], c);
            a.diff_focus.focus(w, c);
            a.schedule_view_save(c);
            a.command(Command::Scope, w, c);
            assert!(a.panel == Panel::None && a.view_task.is_some());
        })
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let full = a.active.as_ref().unwrap();
            assert_eq!(full.view_ack, full.view.revision);
            a.open_scope(w, c);
            let first = a.scope.cancel.clone();
            a.command(Command::Cancel, w, c);
            assert!(first.cancelled());
            a.open_scope(w, c);
            assert!(!a.scope.cancel.cancelled());
            a.clear_scope();
            a.install(opened("a.rs", "a"), vec![], c);
        })
    });
    cx.run_until_parked();
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(a.panel == Panel::None && !a.scoped());
        assert!(a.scope.picker.rows.is_empty());
    });
}
