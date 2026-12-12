use super::*;

impl Viewport {
    fn gutter_width(&self, unified: bool, window: &mut Window) -> f32 {
        // Include the separating space in the measured number columns at every zoom.
        let columns = if unified {
            self.digits * 2 + 1
        } else {
            self.digits
        };
        label_width(&"9".repeat(columns), self.font_size, &self.family, window)
            + NUMBER_INSET
            + 4.
            + crate::design::MARKER_WIDTH
            + 24.
    }

    pub(crate) fn minimum_lane_width(&self, unified: bool, window: &mut Window) -> f32 {
        // Keep at least two four-column tab stops of source beyond the gutter.
        (self.gutter_width(unified, window)
            + label_width("00000000", self.font_size, &self.family, window)
            + BAR)
            .ceil()
    }

    // A narrower window changes columns, not which context the reader loaded.
    // Restore the fetched rows before reindexing the new projection once.
    pub(super) fn restore_context(&self, rows: &mut Vec<DisplayRow>, split: bool) {
        let headers = hunk_rows(rows);
        let mut source = std::mem::take(rows).into_iter();
        let mut copied = 0;
        for (h, &header) in headers.iter().enumerate() {
            let Some(&(before, after)) = self.expanded.get(&h) else {
                continue;
            };
            let end = headers.get(h + 1).copied().unwrap_or(source.len() + copied);
            let old_end = self
                .hunk_rows
                .get(h + 1)
                .copied()
                .unwrap_or(self.rows.len());
            for (at, start, count) in [
                (header + 1, self.hunk_rows[h] + 1, before),
                (end, old_end - after as usize, after),
            ] {
                rows.extend(source.by_ref().take(at - copied));
                copied = at;
                for row in &self.rows[start..start + count as usize] {
                    if let DisplayRow::Line {
                        old_number: Some(old),
                        right: Some(new),
                        ..
                    } = row
                    {
                        rows.push(DisplayRow::Line {
                            left: split.then(|| Cell {
                                number: *old,
                                ..new.clone()
                            }),
                            right: Some(new.clone()),
                            old_number: Some(*old),
                            unified: !split,
                        });
                    }
                }
            }
        }
        rows.extend(source);
    }

    fn measure(&mut self, index: usize, window: &mut Window) -> Arc<MeasuredRow> {
        if let Some(row) = self.cache.get(&index) {
            return row.clone();
        }
        let Some(source) = self.rows.get(index).cloned() else {
            return Arc::new(MeasuredRow {
                cells: vec![],
                label: None,
                height: 28.0,
                unified: true,
                old_number: None,
                band: 0.0,
            });
        };
        let lh = (self.font_size * 1.4).ceil();
        let measured = match source {
            DisplayRow::Hunk { label, .. } => {
                let band = if self.context_labels(index).is_empty() {
                    0.0
                } else {
                    CONTEXT_BAND
                };
                MeasuredRow {
                    cells: vec![],
                    label: Some(label),
                    height: lh + 4.0 + band,
                    unified: true,
                    old_number: None,
                    band,
                }
            }
            DisplayRow::Notice(label) => MeasuredRow {
                cells: vec![],
                label: Some(label),
                height: lh + 4.0,
                unified: true,
                old_number: None,
                band: 0.0,
            },
            DisplayRow::Line {
                left,
                right,
                unified,
                old_number,
            } => {
                let col = if unified {
                    self.width
                } else {
                    (self.width - 1.0) / 2.0
                };
                let gutter = self.gutter;
                let mut cells = vec![];
                let mut height = if self.stacked_numbers && old_number.is_some() && right.is_some()
                {
                    2. * lh
                } else {
                    lh
                };
                for (side, cell) in [(Side::Left, left), (Side::Right, right)] {
                    if let Some(cell) = cell {
                        let note = (cell.ending == LineEnding::None).then(|| {
                            label_width(
                                cell.ending.label(),
                                crate::design::diff_label_size(self.font_size),
                                &self.family,
                                window,
                            ) + NOTE_GAP
                        });
                        // Wrapping is decided by the text alone, so a line ends where its
                        // neighbours do. The note rides after the last row and clips at the
                        // column edge like any long line when it does not fit.
                        let avail = col - gutter - BAR;
                        let native = NativeLine::shape(
                            &cell.text,
                            avail.max(1.0),
                            self.font_size,
                            lh,
                            self.wrap,
                            &self.family,
                            window,
                        )
                        .map(Arc::new)
                        .map_err(|e| e.0);
                        if let Ok(n) = &native {
                            height = height.max(n.height);
                            // Only an unwrapped line scrolls sideways, so only its note may need it.
                            let beyond = if self.wrap { 0.0 } else { note.unwrap_or(0.0) };
                            self.max_horizontal =
                                self.max_horizontal.max((n.width + beyond - avail).max(0.0));
                        }
                        let x = if side == Side::Right && !unified {
                            col + 1.0
                        } else {
                            0.0
                        };
                        cells.push(MeasuredCell {
                            cell,
                            side,
                            x,
                            width: col,
                            gutter,
                            native,
                            note,
                        });
                    }
                }
                MeasuredRow {
                    cells,
                    label: None,
                    height: height + PAD * 2.0,
                    unified,
                    old_number,
                    band: 0.0,
                }
            }
        };
        let row = Arc::new(measured);
        let _ = self.height_index.update(index, row.height);
        let bytes = row.estimated_bytes();
        const CACHE_BUDGET: usize = 8 * 1024 * 1024;
        while !self.cache.is_empty()
            && (self.cache_bytes.saturating_add(bytes) > CACHE_BUDGET || self.cache.len() >= 128)
        {
            let farthest = *self
                .cache
                .keys()
                .max_by_key(|i| i.abs_diff(self.cursor.row))
                .unwrap();
            if let Some(old) = self.cache.remove(&farthest) {
                self.cache_bytes = self.cache_bytes.saturating_sub(old.estimated_bytes());
            }
        }
        if bytes <= CACHE_BUDGET {
            self.cache_bytes += bytes;
            self.cache.insert(index, row.clone());
        }
        row
    }
    fn normalize(&mut self, window: &mut Window) {
        if self.rows.is_empty() {
            self.cursor = Cursor::default();
            return;
        }
        self.cursor.row = self.cursor.row.min(self.rows.len() - 1);
        while self.cursor.offset < 0.0 && self.cursor.row > 0 {
            self.cursor.row -= 1;
            self.cursor.offset += self.measure(self.cursor.row, window).height;
        }
        self.cursor.offset = self.cursor.offset.max(0.0);
        let mut steps = 0;
        loop {
            let h = self.measure(self.cursor.row, window).height;
            if self.cursor.offset < h {
                break;
            }
            if self.cursor.row + 1 >= self.rows.len() {
                self.cursor.offset = (h - 1.0).max(0.0);
                break;
            }
            self.cursor.offset -= h;
            self.cursor.row += 1;
            steps += 1;
            if steps >= 5000 {
                self.pending_scroll += self.cursor.offset;
                self.cursor.offset = 0.0;
                break;
            }
        }
    }
    fn restore_anchor(&mut self, window: &mut Window) {
        let Some(anchor) = self.anchor.clone() else {
            return;
        };
        if anchor.point.snapshot != self.snapshot.id || anchor.point.file != self.file {
            return;
        }
        let (mut side, mut number) = (anchor.point.side, anchor.point.line);
        // Unified context paints one cell. LEFT coordinates map to the row's RIGHT
        // coordinates, while saved drafts and selections keep their original values.
        let indexed = self.indexed_source(side, number);
        if let Some((_, displayed)) = indexed {
            side = displayed;
        } else if !self.split
            && side == Side::Left
            && let Some(row) = self
                .snapshot
                .file(&self.file)
                .and_then(|f| f.line(side, number))
            && row.kind == RowKind::Context
            && let Some(new) = row.new_line
        {
            side = Side::Right;
            number = new;
        }
        if let Some(index) = indexed
            .map(|(i, _)| i)
            .or_else(|| DisplayRow::find_source(&self.rows, side, number))
        {
            let row = self.measure(index, window);
            if let Some(cell) = row.cells.iter().find(|c| c.side == side)
                && let Ok(line) = &cell.native
            {
                let f = line.fragment_for_source(anchor.point.byte_column);
                self.cursor = Cursor {
                    row: index,
                    offset: PAD + f as f32 * line.line_height - anchor.viewport_y,
                };
                self.horizontal = anchor.horizontal.max(0.0);
                if let Some(focus) = self.focus.take()
                    && let Some(rect) = line.rectangles(focus).into_iter().next()
                {
                    let x1 = f32::from(rect.left());
                    let x2 = f32::from(rect.right());
                    self.horizontal =
                        reveal_horizontal(self.horizontal, x1, x2, cell.width - cell.gutter - 4.0)
                            .min(self.max_horizontal.max(0.0));
                }
            }
        }
    }
    pub(super) fn prepare_geometry(&mut self, width: f32) -> bool {
        if self.dirty || (width - self.width).abs() > 0.1 {
            self.width = width;
            self.cache.clear();
            self.cache_bytes = 0;
            self.height_index = HeightIndex::new(self.rows.len(), self.font_size * 1.4 + PAD * 2.0);
            self.max_horizontal = 0.0;
            return true;
        }
        false
    }
    pub fn frame(&mut self, bounds: Bounds<Pixels>, window: &mut Window) -> Frame {
        let width = f32::from(bounds.size.width).max(1.0);
        if self.marker_focus
            && !self.pending_anchor
            && self.pending_scroll == 0.
            && self
                .last
                .as_ref()
                .is_some_and(|f| f.bounds.size != bounds.size)
            && self.marker_visible()
            && let Some(s) = &self.selection
        {
            let mut p = s.end.clone();
            p.byte_column = 0;
            self.reveal(p);
        }
        self.height = f32::from(bounds.size.height);
        let geometry_changed = self.prepare_geometry(width);
        if geometry_changed {
            // Keep the marker and the first tab stop clear. Every row uses the
            // same number layout, even if only one side has a line there.
            self.gutter = self.gutter_width(!self.split, window);
            self.stacked_numbers = !self.split
                && width
                    < self.gutter + BAR + label_width("0000", self.font_size, &self.family, window);
            if self.stacked_numbers {
                self.gutter = self.gutter_width(false, window);
            }
        }
        if geometry_changed || self.pending_anchor {
            self.restore_anchor(window);
            self.pending_anchor = false;
            self.dirty = false;
        }
        self.cursor.offset += std::mem::take(&mut self.pending_scroll);
        self.normalize(window);
        let mut rows = vec![];
        // Fill the lower edge in a second pass while ordinary remeasurement keeps the top anchor.
        for pass in 0..2 {
            rows.clear();
            let mut y = -self.cursor.offset;
            let mut i = self.cursor.row;
            while y < self.height && i < self.rows.len() {
                let row = self.measure(i, window);
                let h = row.height;
                rows.push(PositionedRow { index: i, y, row });
                y += h;
                i += 1;
            }
            if pass == 0 && i == self.rows.len() && self.cursor.needs_bottom_fill(y, self.height) {
                self.cursor.offset -= self.height - y;
                self.normalize(window);
                continue;
            }
            break;
        }
        let mut anchor = None;
        'outer: for p in &rows {
            for cell in &p.row.cells {
                let Ok(line) = &cell.native else {
                    continue;
                };
                let from = (-p.y - PAD).max(0.0);
                if from >= line.height {
                    continue;
                }
                let ix = (from / line.line_height).floor() as usize;
                anchor = Some(ViewportAnchor {
                    point: SourcePoint {
                        snapshot: self.snapshot.id.clone(),
                        file: self.file.clone(),
                        side: cell.side,
                        line: cell.cell.number,
                        byte_column: line.source_at_fragment(ix),
                    },
                    viewport_y: p.y + PAD + ix as f32 * line.line_height,
                    horizontal: self.horizontal,
                });
                break 'outer;
            }
        }
        self.anchor = anchor;
        let mut context_controls = vec![];
        for p in rows.iter().filter(|p| p.row.band > 0.0) {
            let mut x = 16.0;
            for (request, label) in self.context_labels(p.index) {
                let w = label_width(
                    &label,
                    crate::design::Role::Caption.size(),
                    &self.family,
                    window,
                );
                context_controls.push(ContextControl {
                    row: p.index,
                    request,
                    label,
                    x: x..x + w,
                });
                x += w + 28.0;
            }
        }
        let absolute = self.height_index.prefix(self.cursor.row) + self.cursor.offset;
        let (thumb_y, thumb_h) = vertical_thumb(self.height, self.height_index.total(), absolute);
        let horizontal_track = Bounds::new(
            point(bounds.left(), bounds.bottom() - px(BAR)),
            size(px(width), px(BAR)),
        );
        let hwidth =
            (width * width / (width + self.max_horizontal).max(1.0)).clamp(20.0, width.max(20.0));
        let hx = if self.max_horizontal > 0.0 {
            self.horizontal / self.max_horizontal * (width - hwidth).max(0.0)
        } else {
            0.0
        };
        let horizontal_thumb = Bounds::new(
            point(bounds.left() + px(hx), bounds.bottom() - px(BAR - 2.0)),
            size(px(hwidth), px(BAR - 4.0)),
        );
        let mut frame = Frame {
            markers: vec![],
            horizontal_track,
            horizontal_thumb,
            bounds,
            rows,
            horizontal: self.horizontal,
            thumb: Bounds::new(
                point(bounds.right() - px(BAR - 2.0), bounds.top() + px(thumb_y)),
                size(px(BAR - 4.0), px(thumb_h)),
            ),
            context_controls,
        };
        frame.markers = self.marker_hits(&frame);
        self.last = Some(frame.clone());
        frame
    }
}
