use super::*;
use diffz_core::patch::FileChange;

/// Below this panel width two 130 px preview cards and their connector no longer have
/// comfortable room side by side, so the movement view stacks them.
const NARROW_WIDTH: f32 = 360.;

struct Preview {
    widths: Vec<f32>,
    start: usize,
    count: usize,
}

fn preview(file: &FileChange, point: &SourcePoint, len: u32) -> Preview {
    let mut widths = Vec::new();
    let mut start = 0;
    let mut count = 0;
    let end = point.line.saturating_add(len);
    let first = point.line.saturating_sub(3);
    let last = end.saturating_add(3);
    for h in &file.hunks {
        let (base, n) = match point.side {
            Side::Left => (h.old_start, h.old_count),
            Side::Right => (h.new_start, h.new_count),
        };
        if base >= last || base.saturating_add(n) <= first {
            continue;
        }
        for row in h.rows.iter() {
            let Some(line) = row.number(point.side) else {
                continue;
            };
            if line >= last {
                break;
            }
            if line < first {
                continue;
            }
            if line < point.line {
                start += 1
            } else if line < end {
                if len > 8 && !(line - point.line).is_multiple_of(len.div_ceil(8)) {
                    continue;
                }
                count += 1;
            }
            widths.push(row.text().chars().take(80).count() as f32);
        }
    }
    Preview {
        widths,
        start,
        count,
    }
}

impl Workbench {
    pub(super) fn movement(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active = self.active.as_ref()?;
        let report = self.lens_reports.iter().find(|r| r.spec.id == "moves")?;
        let Mark::Move(from, to, len) = report.marks.get(self.lenses.selected)? else {
            return None;
        };
        let skin = self.skin();
        let narrow = self.overview_width < NARROW_WIDTH;
        let mut panels = Vec::new();
        let mut centers = Vec::new();
        for (rev, side, p) in [
            (true, "From · old lines", from),
            (false, "To · new lines", to),
        ] {
            let f = &active.snapshot.patch.files[active.stats.files.get(&p.file)?.index];
            let view = preview(f, p, *len);
            let title = format!("{}  {}–{}", f.display_path(), p.line, p.line + len - 1);
            let current = self.lenses.reverse == rev;
            let offset = (14. - view.widths.len() as f32) * 3.;
            centers.push(offset + 6. * view.start as f32 + 3. * view.count as f32);
            let bars = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    for (i, w) in view.widths.iter().enumerate() {
                        let moved = (view.start..view.start + view.count).contains(&i);
                        let y = bounds.top() + px(offset + 6. * i as f32 + 3.);
                        let x = bounds.left() + px(8.);
                        let mut stroke = PathBuilder::stroke(px(3.));
                        stroke.move_to(point(x, y));
                        stroke.line_to(point(
                            x + (bounds.size.width - px(16.)) * (0.04 + *w * 0.012),
                            y,
                        ));
                        if let Ok(path) = stroke.build() {
                            window.paint_path(path, if moved { skin.accent } else { skin.border })
                        }
                    }
                },
            )
            .w_full()
            .h(px(84.));
            panels.push(
                div()
                    .id(side)
                    .test_support()
                    .v_flex()
                    .min_w_0()
                    .when(!narrow, |d| d.flex_1())
                    .rounded(RADIUS_MD)
                    .border_1()
                    .border_color(if current { skin.accent } else { skin.border })
                    .cursor_pointer()
                    .hover(move |s| s.bg(skin.raised))
                    .child(
                        div()
                            .px(SPACE_8)
                            .h(px(22.))
                            .truncate()
                            .ty(Ty::Caption)
                            .text_color(skin.muted)
                            .child(side),
                    )
                    .child(div().px(SPACE_8).h(px(22.)).truncate().child(title))
                    .child(bars)
                    .on_click(cx.listener(move |a, _, _, cx| {
                        a.lenses.reverse = rev;
                        a.select_result(a.lenses.selected, false, None, cx)
                    })),
            );
        }
        let wire = if narrow {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let x = bounds.left() + bounds.size.width * 0.5;
                    let top = bounds.top();
                    let bottom = bounds.bottom() - px(2.);
                    let mut path = PathBuilder::stroke(px(2.));
                    path.move_to(point(x, top));
                    path.line_to(point(x, bottom));
                    path.move_to(point(x - px(5.), bottom - px(6.)));
                    path.line_to(point(x, bottom));
                    path.line_to(point(x + px(5.), bottom - px(6.)));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, skin.accent)
                    }
                },
            )
            .w_full()
            .h(px(18.))
            .into_any_element()
        } else {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let x = bounds.left() + SPACE_8;
                    let end = bounds.right() - SPACE_8;
                    let mid = bounds.left() + bounds.size.width * 0.5;
                    let a = bounds.top() + px(45. + centers[0]);
                    let b = bounds.top() + px(45. + centers[1]);
                    let mut path = PathBuilder::stroke(px(2.));
                    path.move_to(point(x, a));
                    path.cubic_bezier_to(point(end, b), point(mid, a), point(mid, b));
                    path.move_to(point(end - px(8.), b - px(5.)));
                    path.line_to(point(end, b));
                    path.line_to(point(end - px(8.), b + px(5.)));
                    if let Ok(path) = path.build() {
                        window.paint_path(path, skin.accent)
                    }
                },
            )
            .w(relative(0.15))
            .h(px(130.))
            .into_any_element()
        };
        let to_panel = panels.pop()?;
        let from_panel = panels.pop()?;
        let pair = if narrow {
            div()
                .v_flex()
                .gap(SPACE_4)
                .flex_shrink_0()
                .items_stretch()
                .child(from_panel)
                .child(wire)
                .child(to_panel)
        } else {
            div()
                .h_flex()
                .flex_shrink_0()
                .items_stretch()
                .child(from_panel)
                .child(wire)
                .child(to_panel)
        };
        Some(pair.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Installation, Panel, Workbench};
    use core::prelude::v1::test;
    use diffz_core::{
        domain::*,
        export::ContextExport,
        lens::noise::Reason,
        provider::{
            Cancellation, OpenRequest, Opened, RecentSession, SavedView, ServiceError,
            WorkbenchServices,
        },
        registry::Registry,
        review::*,
    };
    use gpui_kit::{
        Context, Entity, Pixels, TestAppContext, VisualTestContext, point, px, size,
        test::TestWindowExt,
    };
    use std::{path::PathBuf, sync::Arc};

    const MOVE_PATCH: &str = r#"diff --git a/src/source.rs b/src/source.rs
--- a/src/source.rs
+++ b/src/source.rs
@@ -41,7 +41,1 @@
 keep_before();
-alpha();
-beta();
-gamma();
-delta();
-epsilon();
-zeta();
diff --git a/src/destination.rs b/src/destination.rs
--- a/src/destination.rs
+++ b/src/destination.rs
@@ -27,1 +27,8 @@
 keep_before();
+alpha();
+beta();
+gamma();
+delta();
+epsilon();
+zeta();
+tail();
"#;

    struct Services;
    impl WorkbenchServices for Services {
        fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
            panic!("unexpected open")
        }
        fn save_draft(&self, draft: Draft) -> Result<u64, ServiceError> {
            Ok(draft.version)
        }
        fn discard_draft(&self, _: DraftId, _: u64) -> Result<(), ServiceError> {
            Ok(())
        }
        fn save_view(&self, _: &SnapshotId, _: SavedView) -> Result<(), ServiceError> {
            Ok(())
        }
        fn recent(&self) -> Result<Vec<RecentSession>, ServiceError> {
            Ok(vec![])
        }
        fn prepare(
            &self,
            _: &SnapshotId,
            _: Vec<Draft>,
            _: Verdict,
            _: String,
        ) -> Result<PreparedReview, ServiceError> {
            panic!("unexpected prepare")
        }
        fn publish(&self, _: PreparedReview) -> Result<OutboxEntry, ServiceError> {
            panic!("unexpected publish")
        }
        fn outbox(&self) -> Result<Vec<OutboxEntry>, ServiceError> {
            Ok(vec![])
        }
        fn reconcile(&self, _: OperationId) -> Result<OutboxEntry, ServiceError> {
            panic!("unexpected reconcile")
        }
        fn export(&self, _: ContextExport, _: PathBuf) -> Result<(), ServiceError> {
            panic!("unexpected export")
        }
        fn writes_enabled(&self) -> bool {
            false
        }
        fn fresh_id(&self) -> String {
            "test-draft".into()
        }
    }

    fn workbench(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
        cx.update(gpui_kit::init);
        let (app, visual) = cx.add_window_view(|window, cx| {
            Workbench::new(
                Arc::new(Services),
                Arc::new(Registry::builtin()),
                None,
                None,
                window,
                cx,
            )
        });
        visual.simulate_resize(size(px(1280.), px(900.)));
        (app, visual)
    }

    fn install_patch(app: &mut Workbench, patch: &str, cx: &mut Context<Workbench>) -> Vec<FileId> {
        let report = diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
        let snapshot = Snapshot::new("moves".into(), report, None, vec![]);
        let ids = snapshot.patch.files.iter().map(|f| f.id.clone()).collect();
        let opened = Opened {
            snapshot,
            drafts: vec![],
            view: SavedView::default(),
        };
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install_review(opened, reports, Installation::Fresh, cx);
        ids
    }

    fn install_moves(app: &mut Workbench, cx: &mut Context<Workbench>) -> (FileId, FileId) {
        let ids = install_patch(app, MOVE_PATCH, cx);
        (ids[0].clone(), ids[1].clone())
    }

    fn gutter_point(app: &Workbench, side: Side, line: u32) -> Point<Pixels> {
        let v = app.viewport.as_ref().unwrap().borrow();
        let frame = v.last.as_ref().unwrap();
        let (positioned, cell) = frame
            .rows
            .iter()
            .find_map(|p| {
                p.row
                    .cells
                    .iter()
                    .find(|c| c.side == side && c.cell.number == line)
                    .map(|c| (p, c))
            })
            .unwrap_or_else(|| panic!("no cell for {side:?} {line}"));
        frame.bounds.origin + point(px(cell.moved_arrow_center()), px(positioned.y + 6.))
    }

    fn plus_point(app: &Workbench, side: Side, line: u32) -> Point<Pixels> {
        let v = app.viewport.as_ref().unwrap().borrow();
        let frame = v.last.as_ref().unwrap();
        let (positioned, cell) = frame
            .rows
            .iter()
            .find_map(|p| {
                p.row
                    .cells
                    .iter()
                    .find(|c| c.side == side && c.cell.number == line)
                    .map(|c| (p, c))
            })
            .unwrap_or_else(|| panic!("no cell for {side:?} {line}"));
        frame.bounds.origin + point(px(cell.comment_plus_center(true)), px(positioned.y + 6.))
    }

    fn click_gutter(
        visual: &mut VisualTestContext,
        app: &Entity<Workbench>,
        side: Side,
        line: u32,
    ) {
        let point = visual.update(|_, cx| gutter_point(app.read(cx), side, line));
        visual.simulate_mouse_move(point, None, Default::default());
        visual.simulate_click(point, Default::default());
    }

    #[gpui_kit::test]
    fn moving_between_ends_unfolds_destination_and_keeps_old_side_drafts(cx: &mut TestAppContext) {
        let (app, visual) = workbench(cx);
        let (source, destination) = visual.update(|_, cx| {
            app.update(cx, |a, cx| {
                let ids = install_moves(a, cx);
                let moves = a
                    .lens_reports
                    .iter()
                    .find(|r| r.spec.id == "moves")
                    .expect("moves report");
                let Mark::Move(from, to, len) = &moves.marks[0] else {
                    panic!("expected one moved block");
                };
                assert_eq!((&from.file, from.side, from.line), (&ids.0, Side::Left, 42));
                assert_eq!((&to.file, to.side, to.line), (&ids.1, Side::Right, 28));
                assert_eq!(*len, 6);
                a.files_visible = true;
                a.select_file(ids.1.clone(), cx);
                ids
            })
        });
        visual.update(|window, cx| window.render_frame(cx));

        click_gutter(visual, &app, Side::Right, 28);
        visual.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            let v = a.viewport.as_ref().unwrap().borrow();
            assert_eq!(v.file, source);
            let selection = v.selection.as_ref().expect("selected moved source range");
            assert_eq!(
                (
                    selection.start.side,
                    selection.start.line,
                    selection.end.side,
                    selection.end.line
                ),
                (Side::Left, 42, Side::Left, 47)
            );
            assert!(a.lenses.page == "moves" && a.lenses.reverse);
            assert!(v.moved.contains(&(Side::Left, 42)));
        });

        visual.update(|window, cx| {
            app.update(cx, |a, cx| {
                let file = a.active.as_ref().unwrap().snapshot.file(&source).unwrap();
                assert!(file.eligible(Side::Left, 42, 47));
                a.command(crate::commands::Command::Comment, window, cx);
            });
            window.render_frame(cx);
        });
        visual.simulate_keystrokes("o l d");
        visual.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            assert_eq!(a.panel, Panel::Line);
            let draft = a
                .active
                .as_ref()
                .unwrap()
                .drafts
                .iter()
                .find(|d| d.file == source)
                .expect("old-side draft");
            assert_eq!(
                (draft.side, draft.start_line, draft.line),
                (Side::Left, 42, 47)
            );
            assert_eq!(draft.body, "old");
        });
        visual.simulate_keystrokes("escape");

        click_gutter(visual, &app, Side::Left, 42);
        visual.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            let v = a.viewport.as_ref().unwrap().borrow();
            assert_eq!(v.file, destination);
            let selection = v
                .selection
                .as_ref()
                .expect("selected moved destination range");
            assert_eq!(
                (
                    selection.start.side,
                    selection.start.line,
                    selection.end.side,
                    selection.end.line
                ),
                (Side::Right, 28, Side::Right, 33)
            );
            assert!(a.lenses.page == "moves" && !a.lenses.reverse);
        });

        // Fold the destination, leave it for the source, then jump there again.
        visual.update(|window, cx| {
            app.update(cx, |a, cx| {
                a.lenses
                    .folds
                    .insert(destination.clone(), vec![(None, Reason::Generated)]);
                a.lenses.expanded.remove(&(destination.clone(), None));
                a.apply_folds();
                a.sync_fold_info();
                let v = a.viewport.as_ref().unwrap().borrow();
                assert_eq!(v.file, destination);
                assert_eq!(v.rows.len(), 1);
                drop(v);
                a.select_file(source.clone(), cx);
            });
            window.render_frame(cx);
        });
        click_gutter(visual, &app, Side::Left, 42);
        visual.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            assert_eq!(a.viewport.as_ref().unwrap().borrow().file, destination);
            assert!(!a.folded(&destination, None));
            assert!(a.viewport.as_ref().unwrap().borrow().rows.len() > 1);
        });
    }

    #[gpui_kit::test]
    fn gutter_click_switches_both_ends_of_an_intra_file_move(cx: &mut TestAppContext) {
        const PATCH: &str = r#"diff --git a/src/moved.rs b/src/moved.rs
--- a/src/moved.rs
+++ b/src/moved.rs
@@ -10,3 +9,0 @@
-first();
-second();
-third();
@@ -40,0 +43,3 @@
+first();
+second();
+third();
"#;
        let (app, visual) = workbench(cx);
        visual.update(|_, cx| {
            app.update(cx, |a, cx| {
                install_patch(a, PATCH, cx);
            });
        });
        visual.update(|window, cx| window.render_frame(cx));
        click_gutter(visual, &app, Side::Right, 43);
        visual.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            let v = a.viewport.as_ref().unwrap().borrow();
            let selection = v.selection.as_ref().expect("selected old move end");
            assert_eq!(
                (
                    selection.start.side,
                    selection.start.line,
                    selection.end.line
                ),
                (Side::Left, 10, 12)
            );
            assert!(a.lenses.reverse);
        });
        click_gutter(visual, &app, Side::Left, 10);
        visual.update(|window, cx| {
            window.render_frame(cx);
            let a = app.read(cx);
            let v = a.viewport.as_ref().unwrap().borrow();
            let selection = v.selection.as_ref().expect("selected new move end");
            assert_eq!(
                (
                    selection.start.side,
                    selection.start.line,
                    selection.end.line
                ),
                (Side::Right, 43, 45)
            );
            assert!(!a.lenses.reverse);
        });
    }

    #[gpui_kit::test]
    fn hovered_moved_line_plus_opens_draft_while_gutter_arrow_jumps(cx: &mut TestAppContext) {
        let (app, visual) = workbench(cx);
        let (source, destination) = visual.update(|_, cx| {
            app.update(cx, |a, cx| {
                let ids = install_moves(a, cx);
                a.files_visible = false;
                a.select_file(ids.1.clone(), cx);
                ids
            })
        });
        visual.update(|window, cx| window.render_frame(cx));

        // The hover `+` in the marker column opens a draft without jumping ends.
        let plus = visual.update(|_, cx| plus_point(app.read(cx), Side::Right, 28));
        visual.simulate_mouse_move(plus, None, Default::default());
        visual.simulate_click(plus, Default::default());
        visual.update(|window, cx| window.render_frame(cx));
        visual.update(|_, cx| {
            let a = app.read(cx);
            assert_eq!(a.panel, Panel::Line, "{}", a.status);
            assert!(a.composer.from_gutter);
            let context = a.line_context.as_ref().expect("draft context");
            assert_eq!(
                (
                    context.start.file.clone(),
                    context.start.side,
                    context.start.line
                ),
                (destination.clone(), Side::Right, 28)
            );
            assert_eq!(a.viewport.as_ref().unwrap().borrow().file, destination);
            assert_ne!(a.lenses.page, "moves");
        });
        visual.update(|window, cx| {
            window.press("escape", cx);
            window.render_frame(cx);
        });

        // The gutter arrow at the right of the same moved row jumps to the other end
        // without opening a draft.
        click_gutter(visual, &app, Side::Right, 28);
        visual.update(|window, cx| window.render_frame(cx));
        visual.update(|_, cx| {
            let a = app.read(cx);
            let v = a.viewport.as_ref().unwrap().borrow();
            assert_eq!(v.file, source);
            let selection = v.selection.as_ref().expect("selected moved source range");
            assert_eq!(
                (
                    selection.start.side,
                    selection.start.line,
                    selection.end.line
                ),
                (Side::Left, 42, 47)
            );
            assert_eq!(a.panel, Panel::None);
            assert!(a.line_context.is_none());
            assert!(a.lenses.page == "moves");
        });
    }

    #[gpui_kit::test]
    fn moved_rows_paint_in_split_and_unified_without_changing_row_height(cx: &mut TestAppContext) {
        let (app, visual) = workbench(cx);
        let (source, destination) = visual.update(|_, cx| {
            app.update(cx, |a, cx| {
                let ids = install_moves(a, cx);
                a.files_visible = false;
                ids
            })
        });
        for split in [false, true] {
            for (file, line, regular) in [(&destination, 28, 34), (&source, 42, 41)] {
                visual.update(|window, cx| {
                    app.update(cx, |a, cx| {
                        a.settings.split = split;
                        a.select_file(file.clone(), cx);
                        cx.notify();
                    });
                    window.render_frame(cx);
                });
                visual.update(|window, cx| {
                    window.render_frame(cx);
                    let a = app.read(cx);
                    let v = a.viewport.as_ref().unwrap().borrow();
                    assert_eq!(v.split, split);
                    let frame = v.last.as_ref().expect("painted frame");
                    let height = |n: u32| {
                        frame
                            .rows
                            .iter()
                            .find_map(|p| {
                                p.row
                                    .cells
                                    .iter()
                                    .find(|c| c.cell.number == n)
                                    .map(|_| p.row.height)
                            })
                            .unwrap_or_else(|| panic!("missing line {n} in split {split}"))
                    };
                    let moved = height(line);
                    assert_eq!(moved, height(regular));
                    assert_eq!(moved, (v.font_size * 1.4).ceil() + 2.0);
                });
            }
        }
    }

    #[gpui_kit::test]
    fn source_link_toggles_between_move_endpoints(cx: &mut TestAppContext) {
        let (app, visual) = workbench(cx);
        visual.simulate_resize(size(px(1400.), px(900.)));
        visual.update(|w, cx| {
            app.update(cx, |a, cx| {
                install_moves(a, cx);
                a.show_lenses(w, cx);
                a.navigate_lens("moves", cx);
            });
            w.render_frame(cx);
            for side in [Side::Left, Side::Right] {
                w.click("move-source", cx);
                w.render_frame(cx);
                let view = app.read(cx).viewport.as_ref().unwrap().borrow();
                let range = view.selection.as_ref().unwrap();
                assert_eq!(range.start.side, side);
                assert!(range.end.byte_column > 0);
            }
        });
    }

    #[gpui_kit::test]
    fn movement_preview_stacks_narrow_and_sits_beside_when_wide_in_both_skins(
        cx: &mut TestAppContext,
    ) {
        let (app, visual) = workbench(cx);
        visual.update(|window, cx| {
            app.update(cx, |a, cx| {
                install_moves(a, cx);
                a.files_visible = false;
                a.show_lenses(window, cx);
                a.navigate_lens("moves", cx);
            });
            window.render_frame(cx);
        });
        for dark in [true, false] {
            for (width, narrow) in [(NARROW_WIDTH - 1., true), (NARROW_WIDTH, false)] {
                visual.update(|window, cx| {
                    app.update(cx, |a, _| {
                        a.dark = dark;
                        a.preferred_widths.overview = width;
                    });
                    window.render_frame(cx);
                    let from = window.find("From · old lines").bounds();
                    let to = window.find("To · new lines").bounds();
                    if narrow {
                        assert!(
                            from.bottom() < to.top(),
                            "dark {dark} width {width}: {from:?} above {to:?}"
                        );
                    } else {
                        assert!(
                            from.right() < to.left(),
                            "dark {dark} width {width}: {from:?} beside {to:?}"
                        );
                        assert!((from.top() - to.top()).abs() < px(2.));
                    }
                });
            }
        }
    }
}
