use super::*;

impl Viewport {
    /// The source column and the entire display row, including padding and wraps on
    /// either side. Only the frame being laid out knows which rows are on screen.
    pub(crate) fn source_row_bounds(
        &self,
        frame: &Frame,
        source: &SourcePoint,
    ) -> Option<Bounds<Pixels>> {
        if source.snapshot != self.snapshot.id || source.file != self.file || source.line == 0 {
            return None;
        }
        frame.rows.iter().find_map(|p| {
            let cell = p.row.cells.iter().find(|cell| {
                cell.native.is_ok() && p.row.source_number(cell, source.side) == Some(source.line)
            })?;
            Some(Bounds::new(
                point(
                    frame.bounds.left() + px(cell.x),
                    frame.bounds.top() + px(p.y),
                ),
                size(px(cell.width), px(p.row.height)),
            ))
        })
    }

    pub fn move_selection(&mut self, motion: Motion, extend: bool) {
        use unicode_segmentation::UnicodeSegmentation;
        let current = self
            .selection
            .as_ref()
            .map(|s| s.end.clone())
            .or_else(|| self.anchor.as_ref().map(|a| a.point.clone()));
        let side = current.as_ref().map_or(Side::Right, |p| p.side);
        let Some(first) = self.rows.next(side, 0) else {
            return;
        };
        let mut line = current
            .as_ref()
            .map(|p| p.line)
            .filter(|&n| self.rows.position(side, n).is_some())
            .unwrap_or(first);
        let text = |n| self.rows.text(&self.snapshot, side, n).unwrap_or_default();
        let prev = line
            .checked_sub(1)
            .and_then(|n| self.rows.previous(side, n));
        let next = line.checked_add(1).and_then(|n| self.rows.next(side, n));
        let mut column = current
            .as_ref()
            .map_or(0, |p| p.byte_column)
            .min(text(line).len());
        match motion {
            Motion::Up => line = prev.unwrap_or(line),
            Motion::Down => line = next.unwrap_or(line),
            Motion::Home => column = 0,
            Motion::End => column = text(line).len(),
            Motion::First => {
                line = first;
                column = 0;
            }
            Motion::Last => {
                line = self.rows.previous(side, u32::MAX).unwrap_or(line);
                column = text(line).len();
            }
            Motion::Left => {
                if column == 0
                    && let Some(n) = prev
                {
                    line = n;
                    column = text(line).len();
                } else {
                    column = text(line)
                        .grapheme_indices(true)
                        .map(|(i, _)| i)
                        .take_while(|i| *i < column)
                        .last()
                        .unwrap_or(0);
                }
            }
            Motion::Right => {
                if column >= text(line).len()
                    && let Some(n) = next
                {
                    line = n;
                    column = 0;
                } else {
                    column = text(line)
                        .grapheme_indices(true)
                        .map(|(i, _)| i)
                        .find(|i| *i > column)
                        .unwrap_or(text(line).len());
                }
            }
        }
        column = diffz_core::layout::snap_grapheme(text(line), column);
        let end = SourcePoint {
            snapshot: self.snapshot.id.clone(),
            file: self.file.clone(),
            side,
            line,
            byte_column: column,
        };
        let start = if extend {
            self.selection
                .as_ref()
                .map(|s| s.start.clone())
                .or(current)
                .unwrap_or_else(|| end.clone())
        } else {
            end.clone()
        };
        self.linked_lines = None;
        self.selection = Some(SourceSelection {
            start,
            end: end.clone(),
        });
        if self.visible_fragment(&end).is_none() {
            self.reveal(end);
        }
    }

    fn visible_fragment(&self, point: &SourcePoint) -> Option<f32> {
        let frame = self.last.as_ref()?;
        frame.rows.iter().find_map(|p| {
            let cell = p
                .row
                .cells
                .iter()
                .find(|c| p.row.source_number(c, point.side) == Some(point.line))?;
            let line = cell.native.as_ref().ok()?;
            let y =
                p.y + PAD + line.fragment_for_source(point.byte_column) as f32 * line.line_height;
            (y >= 0. && y + line.line_height <= f32::from(frame.bounds.size.height)).then_some(y)
        })
    }

    // Keep the opener in view even while a new comment owns focus. If the
    // reader scrolled away, keep the normal top-of-viewport anchor instead.
    pub(super) fn anchor_visible_selection(&mut self) {
        if self.pending_anchor || self.pending_scroll != 0. {
            return;
        }
        let Some(selection) = &self.selection else {
            return;
        };
        let mut point = selection.end.clone();
        point.byte_column = 0;
        let Some(viewport_y) = self.visible_fragment(&point).or_else(|| {
            point.byte_column = selection.end.byte_column;
            self.visible_fragment(&point)
        }) else {
            return;
        };
        self.anchor = Some(ViewportAnchor {
            point,
            viewport_y,
            horizontal: self.horizontal,
        });
        self.pending_anchor = true;
    }
    pub fn boundary(&self, delta: f32) -> i8 {
        let Some(frame) = &self.last else {
            return 0;
        };
        if delta < 0.
            && frame
                .rows
                .first()
                .is_some_and(|r| r.index == 0 && r.y >= -0.5)
        {
            -1
        } else if delta > 0.
            && frame.rows.last().is_some_and(|r| {
                r.index + 1 == self.rows.len()
                    && r.y + r.row.height + self.inline_height(r.index)
                        <= f32::from(frame.bounds.size.height) + 0.5
            })
        {
            1
        } else {
            0
        }
    }
    pub fn jump_edge(&mut self, end: bool) {
        self.hunk_target = None;
        self.anchor = None;
        self.pending_scroll = 0.;
        self.cursor = if end {
            Cursor {
                row: self.rows.len().saturating_sub(1),
                offset: 1_000_000.,
            }
        } else {
            Cursor::default()
        };
    }
    fn context_control(&self, position: Point<Pixels>) -> Option<(usize, ContextRequest)> {
        let f = self.last.as_ref()?;
        if !f.bounds.contains(&position) {
            return None;
        }
        let x = f32::from(position.x - f.bounds.left());
        let y = f32::from(position.y - f.bounds.top());
        let row = f.rows.iter().find(|r| {
            r.row.band > 0.0 && y >= r.y + r.row.height - r.row.band && y < r.y + r.row.height
        })?;
        f.context_controls
            .iter()
            .find(|c| c.row == row.index && x >= c.x.start - 8.0 && x < c.x.end + 8.0)
            .map(|c| (c.row, c.request))
    }
    pub fn context_hover(&self, position: Point<Pixels>) -> bool {
        self.context_control(position).is_some()
    }
    pub fn context_hit(&mut self, position: Point<Pixels>) -> Option<ContextRequest> {
        let (row, request) = self.context_control(position)?;
        self.hunk_target = Some(row);
        Some(request)
    }
    /// List the controls beneath hunk header `row` in display order.
    pub(super) fn context_labels(&self, row: usize) -> Vec<(ContextRequest, String)> {
        [
            ContextRequest::Above,
            ContextRequest::All,
            ContextRequest::Below,
        ]
        .into_iter()
        .filter_map(|request| {
            let (_, _, _, count) = self.plan_for_row(row, request)?;
            let label = match request {
                ContextRequest::Above => format!("↑ Show {count} above"),
                ContextRequest::All => format!("⇈ Show all {count} above"),
                ContextRequest::Below => format!("↓ Show {count} below"),
            };
            Some((request, label))
        })
        .collect()
    }
    /// Return the target hunk index, old start, new start, and line count.
    pub fn context_plan(&self, request: ContextRequest) -> Option<(usize, u32, u32, u32)> {
        self.plan_for_row(self.hunk_target.unwrap_or(self.cursor.row), request)
    }
    pub(super) fn plan_for_row(
        &self,
        row: usize,
        request: ContextRequest,
    ) -> Option<(usize, u32, u32, u32)> {
        if self.scoped {
            return None;
        }
        let used = self.expanded.values().map(|(a, b)| a + b).sum::<u32>();
        if used >= CONTEXT_BUDGET {
            return None;
        }
        let h = self
            .rows
            .headers()
            .partition_point(|&header| header <= row)
            .saturating_sub(1);
        let file = self.snapshot.file(&self.file)?;
        let current = file.hunks.get(h)?;
        if current.old_count == 0 || current.new_count == 0 {
            return None;
        }
        let (before, after) = self.expanded.get(&h).copied().unwrap_or_default();
        if request.above() {
            let old = current.old_start.checked_sub(before)?;
            let new = current.new_start.checked_sub(before)?;
            let previous_end = h
                .checked_sub(1)
                .and_then(|i| {
                    file.hunks.get(i).map(|p| {
                        p.old_start + p.old_count + self.expanded.get(&i).map_or(0, |x| x.1)
                    })
                })
                .unwrap_or(1);
            let gap = old.saturating_sub(previous_end).min(new.saturating_sub(1));
            let count = match request {
                // Offer "Show all" only when one step would leave hidden content behind.
                ContextRequest::All if gap <= CONTEXT_STEP || gap > CONTEXT_BUDGET - used => {
                    return None;
                }
                ContextRequest::All => gap,
                _ => gap.min(CONTEXT_STEP),
            };
            (count > 0).then_some((h, old - count, new - count, count))
        } else {
            let old = current.old_start + current.old_count + after;
            let new = current.new_start + current.new_count + after;
            let count = file.hunks.get(h + 1).map_or(CONTEXT_STEP, |next| {
                next.old_start
                    .saturating_sub(self.expanded.get(&(h + 1)).map_or(0, |x| x.0))
                    .saturating_sub(old)
                    .min(CONTEXT_STEP)
            });
            (count > 0).then_some((h, old, new, count))
        }
    }
    pub fn insert_context(
        &mut self,
        hunk: usize,
        above: bool,
        old: u32,
        new: u32,
        lines: Vec<String>,
    ) {
        if hunk >= self.rows.headers().len() {
            return;
        }
        let count = lines.len() as u32;
        let rows = lines
            .into_iter()
            .enumerate()
            .map(|(i, text)| {
                diffz_core::patch::PatchRow::new(
                    Some(old + i as u32),
                    Some(new + i as u32),
                    text.into(),
                    LineEnding::Lf,
                    RowKind::Context,
                )
            })
            .collect();
        self.rows.insert(&self.snapshot, hunk, above, rows);
        let entry = self.expanded.entry(hunk).or_default();
        if above {
            entry.0 += count;
        } else {
            entry.1 += count;
        }
        self.markers.project(&self.rows);
        self.last = None;
        self.dirty = true;
        self.hunk_target = None;
    }
    // Expanded context can be read but cannot accept a new draft.
    pub(super) fn original_row(&self, index: usize) -> bool {
        if self.expanded.is_empty() {
            return true;
        }
        let h = self
            .rows
            .headers()
            .partition_point(|&header| header <= index)
            .saturating_sub(1);
        let Some(&(before, after)) = self.expanded.get(&h) else {
            return true;
        };
        let end = self
            .rows
            .headers()
            .get(h + 1)
            .copied()
            .unwrap_or(self.rows.len());
        index > self.rows.headers()[h] + before as usize && index < end - after as usize
    }
    pub fn comment_hit(&self, position: Point<Pixels>) -> Option<SourcePoint> {
        if self.scoped {
            return None;
        }
        let point = self.hit(position)?;
        if self.marked(point.side, point.line) {
            return self.marker_hit(position);
        }
        let frame = self.last.as_ref()?;
        let x = f32::from(position.x - frame.bounds.left());
        frame
            .rows
            .iter()
            .filter(|r| self.original_row(r.index))
            .flat_map(|r| &r.row.cells)
            .find(|c| {
                c.side == point.side
                    && c.cell.number == point.line
                    && c.width >= c.gutter
                    && x >= c.x + c.gutter - 25.
                    && x < c.x + c.gutter
            })
            .map(|_| point)
    }
}

impl MeasuredRow {
    pub(super) fn source_number(&self, cell: &MeasuredCell, side: Side) -> Option<u32> {
        if cell.side == side {
            Some(cell.cell.number)
        } else if self.unified && side == Side::Left && cell.cell.kind == RowKind::Context {
            self.old_number
        } else {
            None
        }
    }
}

#[cfg(test)]
mod selection_navigation_tests {
    use super::{Motion, Viewport};
    use diffz_core::domain::{Side, Snapshot, SourcePoint, SourceSelection};
    use std::sync::Arc;

    const PATCH: &[u8] = concat!(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n",
        "@@ -10,5 +20,6 @@\n before\n-old\n+new\n+extra\n after\n e\u{301}🙂\n tail\n",
    )
    .as_bytes();

    fn viewport(patch: &[u8], split: bool) -> Viewport {
        let snapshot = Arc::new(Snapshot::new(
            "navigation".into(),
            diffz_core::patch::parse_patch(patch, Default::default()).unwrap(),
            None,
            vec![],
        ));
        let file = snapshot.patch.files[0].id.clone();
        Viewport::new(snapshot, file, split, false, 14., "Menlo".into(), None)
    }

    fn select(v: &mut Viewport, side: Side, line: u32, byte_column: usize) {
        let point = SourcePoint {
            snapshot: v.snapshot.id.clone(),
            file: v.file.clone(),
            side,
            line,
            byte_column,
        };
        v.snapshot.validate_point(&point).unwrap();
        v.selection = Some(SourceSelection {
            start: point.clone(),
            end: point,
        });
    }

    fn endpoint(v: &Viewport) -> (Side, u32, usize) {
        let point = &v.selection.as_ref().unwrap().end;
        v.snapshot.validate_point(point).unwrap();
        (point.side, point.line, point.byte_column)
    }

    #[gpui_kit::test]
    fn composer_uses_the_measured_column_and_full_row_only_in_this_frame(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext, Bounds, Empty, WindowOptions, point, px, size};
        cx.update(gpui_kit::init);
        let window = crate::test_support::open_window(cx, WindowOptions::default(), |_, cx| {
            cx.new(|_| Empty)
        })
        .0;
        cx.update_window(window, |_, window, _| {
            let mut v = viewport(PATCH, true);
            v.configure(true, true, 14.);
            let bounds = Bounds::new(point(px(42.), px(80.)), size(px(160.), px(900.)));
            let frame = v.frame(bounds, window);
            select(&mut v, Side::Left, 11, 0);
            let mut p = v.selection.as_ref().unwrap().end.clone();
            let left = v.source_row_bounds(&frame, &p).unwrap();
            p.side = Side::Right;
            assert!(v.source_row_bounds(&frame, &p).is_none());
            p.line = 21;
            let right = v.source_row_bounds(&frame, &p).unwrap();
            assert_eq!(left.top(), right.top());
            assert_eq!(left.bottom(), right.bottom());
            assert!(right.size.height > px(22.), "the cell wraps");
            assert_eq!(right.right(), bounds.right());
            assert!(left.right() < right.left());
            p.line = 22;
            assert_eq!(
                right.bottom(),
                v.source_row_bounds(&frame, &p).unwrap().top()
            );
            p.side = Side::Left;
            assert!(v.source_row_bounds(&frame, &p).is_none());
            p.line = 12;
            v.configure(false, false, 14.);
            let unified = v.frame(bounds, window);
            let old = v.source_row_bounds(&unified, &p).unwrap();
            assert_eq!(old.size.width, bounds.size.width);
            p.side = Side::Right;
            p.line = 23;
            assert_eq!(Some(old), v.source_row_bounds(&unified, &p));
            let mut context = p.clone();
            context.line = 19;
            v.insert_context(0, true, 9, 19, vec!["hidden".into()]);
            let expanded = v.frame(bounds, window);
            assert!(v.source_row_bounds(&expanded, &context).is_some());
            // Switching layouts folds expanded context back into the hunk gap.
            v.configure(true, false, 14.);
            let folded = v.frame(bounds, window);
            assert!(v.source_row_bounds(&folded, &context).is_none());
            assert!(v.source_row_bounds(&folded, &p).is_some());
            let mut outside = bounds;
            outside.size.height = px(30.);
            let short = v.frame(outside, window);
            assert!(v.source_row_bounds(&short, &p).is_none());
            p.file = diffz_core::domain::FileId("other".into());
            assert!(v.source_row_bounds(&unified, &p).is_none());
            p.file = v.file.clone();
            p.snapshot = diffz_core::domain::SnapshotId("other".into());
            assert!(v.source_row_bounds(&unified, &p).is_none());
        })
        .unwrap();
    }

    #[test]
    fn only_linked_ranges_use_the_line_highlight() {
        for split in [false, true] {
            let mut v = viewport(PATCH, split);
            select(&mut v, Side::Right, 21, 0);
            let point = v.selection.as_ref().unwrap().start.clone();
            v.select_linked_lines(point.clone(), 22);
            assert!(v.linked_lines().is_some());
            assert_eq!(endpoint(&v), (Side::Right, 22, 5));
            let range = v.draft_selection().unwrap();
            assert_eq!(range.start, point);
            v.select_search_match(range);
            assert!(v.linked_lines().is_none());
            v.select_linked_lines(point.clone(), 22);
            assert!(v.active_search.is_none());
            v.move_selection(Motion::Home, false);
            assert!(v.linked_lines().is_none());
            v.select_linked_lines(point.clone(), 21);
            v.select_source_line(point);
            assert!(v.linked_lines().is_none());
        }
    }

    #[test]
    fn selection_navigation_visits_context_on_each_source_side() {
        for split in [false, true] {
            for (side, first, last) in [(Side::Left, 10, 14), (Side::Right, 20, 25)] {
                let mut v = viewport(PATCH, split);
                select(&mut v, side, first, 0);
                let mut visited = vec![first];
                for _ in first..last {
                    v.move_selection(Motion::Down, false);
                    visited.push(endpoint(&v).1);
                }
                assert_eq!(visited, (first..=last).collect::<Vec<_>>());
                for expected in (first..last).rev() {
                    v.move_selection(Motion::Up, false);
                    assert_eq!(endpoint(&v), (side, expected, 0));
                }
            }
        }
    }

    #[test]
    fn selection_navigation_keeps_old_context_line_for_home_and_end() {
        let mut v = viewport(PATCH, false);
        select(&mut v, Side::Left, 12, 0);
        // This is the selection made after clicking the old-line gutter.
        v.select_source_line(v.selection.as_ref().unwrap().end.clone());
        v.move_selection(Motion::Home, false);
        assert_eq!(endpoint(&v), (Side::Left, 12, 0));
        v.move_selection(Motion::End, false);
        assert_eq!(endpoint(&v), (Side::Left, 12, 5));
        v.move_selection(Motion::First, false);
        assert_eq!(endpoint(&v), (Side::Left, 10, 0));
        v.move_selection(Motion::Last, false);
        assert_eq!(endpoint(&v), (Side::Left, 14, 4));
    }

    #[test]
    fn selection_navigation_extends_from_removed_text_into_old_context() {
        for split in [false, true] {
            let mut v = viewport(PATCH, split);
            select(&mut v, Side::Left, 11, 0);
            v.move_selection(Motion::Down, true);
            assert_eq!(endpoint(&v), (Side::Left, 12, 0));
            v.move_selection(Motion::End, true);
            let selection = v.selection.as_ref().unwrap();
            assert_eq!(selection.start.line, 11);
            assert_eq!(selection.start.byte_column, 0);
            assert_eq!(v.snapshot.copy_selection(selection).unwrap(), "old\nafter");
        }
    }

    #[test]
    fn selection_navigation_preserves_graphemes_and_context_boundaries() {
        for split in [false, true] {
            let mut v = viewport(PATCH, split);
            select(&mut v, Side::Left, 13, 0);
            for (motion, line, column) in [
                (Motion::Right, 13, 3),
                (Motion::Right, 13, 7),
                (Motion::Right, 14, 0),
                (Motion::Left, 13, 7),
                (Motion::Left, 13, 3),
                (Motion::Left, 13, 0),
                (Motion::Left, 12, 5),
            ] {
                v.move_selection(motion, false);
                assert_eq!(endpoint(&v), (Side::Left, line, column));
            }
        }
    }

    #[test]
    fn selection_navigation_old_context_works_without_removed_rows() {
        let patch = b"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,3 @@\n first\n+added\n last\n";
        let mut v = viewport(patch, false);
        select(&mut v, Side::Left, 1, 0);
        v.move_selection(Motion::Down, false);
        assert_eq!(endpoint(&v), (Side::Left, 2, 0));
        v.move_selection(Motion::End, false);
        assert_eq!(endpoint(&v), (Side::Left, 2, 4));
    }
}
