//! Project attachments onto the cells the file actually displays. Source sides
//! stay separate until a unified context row explicitly joins two coordinates.
use super::*;
use crate::design::{MARKER_WIDTH, Marker, severity_label};
use diffz_core::{
    annotation::{Anchor, Annotation, Severity},
    plural::count,
    review_details::{ThreadIndex, ThreadLocation},
};
use std::collections::{BTreeMap, HashSet};

type Source = (Side, u32);
type Position = (usize, bool); // row, then left before right

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Thread(u64),
    Together(Vec<u64>),
    Draft(DraftId),
    Report(usize),
    NewComment(Side, u32),
}

struct Attachment {
    target: Target,
    side: Side,
    start: u32,
    end: u32,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Thread,
    Draft,
    Report(Severity, bool),
}

#[derive(Clone, Copy, Default)]
struct Tally {
    threads: usize,
    drafts: usize,
    findings: usize,
    annotations: usize,
    levels: [usize; 4],
}

impl Tally {
    fn change(&mut self, kind: Kind, add: bool) {
        let adjust = |n: &mut usize| if add { *n += 1 } else { *n -= 1 };
        match kind {
            Kind::Thread => adjust(&mut self.threads),
            Kind::Draft => adjust(&mut self.drafts),
            Kind::Report(level, finding) => {
                adjust(&mut self.levels[level as usize]);
                adjust(if finding {
                    &mut self.findings
                } else {
                    &mut self.annotations
                });
            }
        }
    }
    fn combine(mut self, other: Self) -> Self {
        self.threads += other.threads;
        self.drafts += other.drafts;
        self.findings += other.findings;
        self.annotations += other.annotations;
        for (n, m) in self.levels.iter_mut().zip(other.levels) {
            *n += m;
        }
        self
    }
    fn marker(self) -> Marker {
        use Severity::*;
        Marker {
            conversation: self.threads + self.drafts > 0,
            severity: [Error, Warning, Info, Note]
                .into_iter()
                .find(|s| self.levels[*s as usize] != 0),
            count: self.threads + self.drafts + self.findings + self.annotations,
        }
    }
    fn describe(self) -> String {
        let mut parts = vec![];
        for (n, singular, plural) in [
            (self.threads, "conversation", "conversations"),
            (self.drafts, "draft", "drafts"),
            (self.findings, "finding", "findings"),
            (self.annotations, "annotation", "annotations"),
        ] {
            if n > 0 {
                parts.push(count(n, singular, plural));
            }
        }
        if let Some(level) = self.marker().severity {
            parts.push(severity_label(level).into());
        }
        parts.join(", ")
    }
}

struct Stop {
    position: Position,
    source: Source,
    other: Option<Source>,
    tally: Tally,
}

impl Stop {
    fn label(&self) -> String {
        let (side, n) = self.source;
        let mut place = side.span(n, n);
        if let Some((other, line)) = self.other {
            let second = other.span(line, line);
            place = if side == Side::Left {
                format!("{place} / {second}")
            } else {
                format!("{second} / {place}")
            };
        }
        format!(
            "{place} · {} · {}.",
            count(self.tally.marker().count, "item", "items"),
            self.tally.describe()
        )
    }
}

#[derive(Default)]
pub(crate) struct MarkerIndex {
    items: Vec<Attachment>,
    positions: HashMap<Source, Position>,
    stops: Vec<Stop>,
}

fn source_line(row: &DisplayRow, side: Side) -> Option<u32> {
    match (row, side) {
        (
            DisplayRow::Line {
                unified: true,
                old_number,
                ..
            },
            Side::Left,
        ) => *old_number,
        _ => Some(row.cell(side)?.number),
    }
}

impl MarkerIndex {
    // Store two events per range, not one copy per covered line. A provider
    // range can span a large unloaded gap or overlap many other ranges.
    fn totals(&self, side: Side) -> BTreeMap<u32, Tally> {
        let mut events = vec![];
        for a in self.items.iter().filter(|a| a.side == side) {
            events.push((a.start, a.kind, true));
            if let Some(after) = a.end.checked_add(1) {
                events.push((after, a.kind, false));
            }
        }
        events.sort_unstable_by_key(|e| e.0);
        let mut totals = BTreeMap::new();
        let mut tally = Tally::default();
        for (line, kind, add) in events {
            tally.change(kind, add);
            totals.insert(line, tally);
        }
        totals
    }
    fn stop_sources(&self, rows: &[DisplayRow]) -> HashSet<Source> {
        let (mut left, mut right) = (None, None);
        let mut stops = HashSet::new();
        for a in &self.items {
            if !matches!(a.kind, Kind::Report(..)) || a.start == a.end {
                stops.insert((a.side, a.end));
                continue;
            }
            // A report can cross several unloaded gaps. Index each needed side
            // once and move only the stop, never the range used for counts or Enter.
            let side = if a.side == Side::Left {
                &mut left
            } else {
                &mut right
            };
            let lines = side.get_or_insert_with(|| {
                let mut lines: Vec<_> = rows
                    .iter()
                    .filter_map(|row| source_line(row, a.side))
                    .collect();
                lines.sort_unstable();
                lines
            });
            let end = lines.partition_point(|&n| n <= a.end);
            if let Some(&line) = lines[..end].last()
                && line >= a.start
            {
                stops.insert((a.side, line));
            }
        }
        stops
    }
    pub(super) fn project(&mut self, rows: &[DisplayRow]) {
        self.stops.clear();
        self.positions.clear();
        if self.items.is_empty() {
            return;
        }
        // At a stop count every range covering either displayed coordinate,
        // including ranges that end elsewhere.
        let ends = self.stop_sources(rows);
        let left = self.totals(Side::Left);
        let right = self.totals(Side::Right);
        let at = |(side, n)| {
            let totals = if side == Side::Left { &left } else { &right };
            totals
                .range(..=n)
                .next_back()
                .map(|(_, t)| *t)
                .unwrap_or_default()
        };
        for (i, row) in rows.iter().enumerate() {
            let DisplayRow::Line {
                left,
                right,
                unified,
                old_number,
            } = row
            else {
                continue;
            };
            for (side, cell) in [(Side::Left, left), (Side::Right, right)] {
                let Some(cell) = cell else { continue };
                let position = (i, side == Side::Right);
                let source = (side, cell.number);
                let other = if *unified && cell.kind == RowKind::Context {
                    old_number.map(|n| (Side::Left, n))
                } else {
                    None
                };
                self.positions.insert(source, position);
                if let Some(old) = other {
                    self.positions.insert(old, position);
                }
                // Use a side that still has a stop when returning to split.
                let (source, other) = if ends.contains(&source) {
                    (source, other)
                } else if let Some(old) = other.filter(|old| ends.contains(old)) {
                    (old, Some(source))
                } else {
                    continue;
                };
                let mut tally = at(source);
                if let Some(other) = other {
                    tally = tally.combine(at(other));
                }
                self.stops.push(Stop {
                    position,
                    source,
                    other,
                    tally,
                });
            }
        }
    }
    fn get(&self, position: Position) -> Option<&Stop> {
        self.stops
            .binary_search_by_key(&position, |s| s.position)
            .ok()
            .map(|i| &self.stops[i])
    }
    #[cfg(test)]
    pub(crate) fn severity(&self, source: Source) -> Option<Severity> {
        self.get(*self.positions.get(&source)?)?
            .tally
            .marker()
            .severity
    }
    #[cfg(test)]
    pub(crate) fn thread_lines(&self) -> std::collections::HashSet<Source> {
        self.items
            .iter()
            .filter(|a| {
                matches!(a.target, Target::Thread(_))
                    && self
                        .positions
                        .get(&(a.side, a.end))
                        .and_then(|&p| self.get(p))
                        .is_some_and(|s| s.tally.threads > 0)
            })
            .map(|a| (a.side, a.end))
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct MarkerHit {
    pub bounds: Bounds<Pixels>,
    pub source: Source,
    pub marker: Marker,
    pub selected: bool,
    pub cell: (usize, Side),
}

impl Viewport {
    pub(crate) fn update_markers(
        &mut self,
        threads: &ThreadIndex,
        drafts: &[Draft],
        annotations: &[Annotation],
    ) {
        let mut items = vec![];
        for d in drafts.iter().filter(|d| {
            !d.published && !d.file_level && d.file == self.file && d.snapshot == self.snapshot.id
        }) {
            items.push(Attachment {
                target: Target::Draft(d.id.clone()),
                side: d.side,
                start: d.line,
                end: d.line,
                kind: Kind::Draft,
            });
        }
        for group in threads.groups() {
            let root = self.snapshot.comments[group.root].root_id;
            if let ThreadLocation::Line(p) = threads.location(root)
                && p.file == self.file
            {
                items.push(Attachment {
                    target: Target::Thread(root),
                    side: p.side,
                    start: self.snapshot.comments[group.root]
                        .start_line
                        .unwrap_or(p.line),
                    end: p.line,
                    kind: Kind::Thread,
                });
            }
        }
        let path = self.snapshot.file(&self.file).map(|f| f.display_path());
        for (i, n) in annotations.iter().enumerate() {
            if let Anchor::Lines {
                path: p,
                side,
                start,
                end,
            } = &n.anchor
                && Some(p) == path.as_ref()
                && start <= end
            {
                items.push(Attachment {
                    target: Target::Report(i),
                    side: *side,
                    start: *start,
                    end: *end,
                    kind: Kind::Report(n.severity, n.source == diffz_core::discussion::SOURCE),
                });
            }
        }
        self.markers.items = items;
        self.markers.project(&self.rows);
        if let Some(frame) = &mut self.last {
            frame.markers.clear();
        }
    }

    pub(super) fn indexed_source(&self, side: Side, line: u32) -> Option<(usize, Side)> {
        self.markers
            .positions
            .get(&(side, line))
            .map(|&(i, right)| (i, if right { Side::Right } else { Side::Left }))
    }
    pub(crate) fn has_markers(&self) -> bool {
        !self.markers.stops.is_empty()
    }
    pub(super) fn marked(&self, side: Side, line: u32) -> bool {
        self.markers
            .positions
            .get(&(side, line))
            .is_some_and(|&p| self.markers.get(p).is_some())
    }
    fn selected_position(&self) -> Option<Position> {
        let p = &self.selection.as_ref()?.end;
        if p.file != self.file || p.snapshot != self.snapshot.id {
            return None;
        }
        self.markers.positions.get(&(p.side, p.line)).copied()
    }
    pub(crate) fn selected_marker(&self) -> bool {
        self.selected_position()
            .and_then(|p| self.markers.get(p))
            .is_some()
    }
    pub(crate) fn selects_marker(&self, point: &SourcePoint) -> bool {
        self.selected_position().is_some_and(|pos| {
            self.markers
                .get(pos)
                .is_some_and(|s| s.source == (point.side, point.line))
        })
    }
    pub(crate) fn marker_label(&self) -> Option<String> {
        Some(self.markers.get(self.selected_position()?)?.label())
    }
    fn marker_line(&self, side: Side) -> Option<u32> {
        let (index, right) = self.selected_position()?;
        if self.split && right != (side == Side::Right) {
            return None;
        }
        source_line(&self.rows[index], side)
    }
    pub(crate) fn marker_targets(&self) -> Vec<Target> {
        let left = self.marker_line(Side::Left);
        let right = self.marker_line(Side::Right);
        self.markers
            .items
            .iter()
            .filter_map(|a| {
                let n = if a.side == Side::Left { left } else { right }?;
                (a.start..=a.end).contains(&n).then(|| a.target.clone())
            })
            .collect()
    }
    pub(crate) fn comment_choices(&self) -> impl Iterator<Item = Target> + '_ {
        [Side::Left, Side::Right].into_iter().filter_map(|side| {
            let line = self.marker_line(side)?;
            self.snapshot
                .file(&self.file)?
                .eligible(side, line, line)
                .then_some(Target::NewComment(side, line))
        })
    }
    pub(crate) fn reveal_marker_opener(&mut self) -> bool {
        let Some(selection) = &self.selection else {
            return false;
        };
        let point = &selection.end;
        let visible = if self.selected_marker() {
            self.marker_visible()
        } else {
            self.last.as_ref().is_some_and(|frame| {
                self.source_row_bounds(frame, point).is_some_and(|row| {
                    row.top() >= frame.bounds.top()
                        && row.top() + px(self.font_size * 1.4) <= frame.bounds.bottom()
                })
            })
        };
        if !visible {
            self.reveal(SourcePoint {
                byte_column: 0,
                ..point.clone()
            });
        }
        !visible
    }
    fn point_at(&self, (side, line): Source) -> SourcePoint {
        SourcePoint {
            snapshot: self.snapshot.id.clone(),
            file: self.file.clone(),
            side,
            line,
            byte_column: 0,
        }
    }
    pub(crate) fn step_marker(&mut self, forward: bool) -> Option<String> {
        let stops = &self.markers.stops;
        if stops.is_empty() {
            return None;
        }
        let selected = self.selected_position();
        let i = stops.partition_point(|s| match selected {
            Some(p) => s.position < p || (forward && s.position == p),
            None => s.position.0 < self.cursor.row,
        });
        let stop = &stops[if forward {
            i % stops.len()
        } else {
            i.checked_sub(1).unwrap_or(stops.len() - 1)
        }];
        let label = stop.label();
        let end = self.point_at(stop.source);
        self.selection = Some(SourceSelection {
            start: end.clone(),
            end: end.clone(),
        });
        self.active_search = None;
        self.reveal(end);
        Some(label)
    }

    pub(super) fn marker_hits(&self, frame: &Frame) -> Vec<MarkerHit> {
        let mut hits = vec![];
        if self.markers.stops.is_empty() {
            return hits;
        }
        let selected = self.selected_position();
        let mut clip = frame.bounds;
        if let Some(width) = self.marker_width {
            clip.size.width = clip.size.width.min(width);
        }
        if self.scrollbars_visible && self.max_horizontal > 0. {
            clip.size.height -= px(BAR);
        }
        if self.scrollbars_visible && self.height_index.total() > self.height {
            clip.size.width -= px(BAR);
        }
        for p in &frame.rows {
            for c in &p.row.cells {
                let position = (p.index, c.side == Side::Right);
                let Some(stop) = self.markers.get(position) else {
                    continue;
                };
                let Ok(line) = &c.native else { continue };
                let bounds = Bounds::new(
                    frame.bounds.origin
                        + point(px(c.x + c.gutter - MARKER_WIDTH - 24.), px(p.y + PAD)),
                    size(px(MARKER_WIDTH), px(line.line_height)),
                );
                if c.width >= c.gutter && bounds.intersect(&clip) == bounds {
                    hits.push(MarkerHit {
                        bounds,
                        cell: (p.index, c.side),
                        source: stop.source,
                        marker: stop.tally.marker(),
                        selected: selected == Some(position),
                    });
                }
            }
        }
        hits
    }
    pub(crate) fn marker_hint_current(&self, end: Option<&SourcePoint>) -> bool {
        self.selection.as_ref().map(|s| &s.end) == end
            && (!self.has_markers() || self.pending_anchor || self.marker_visible())
    }
    pub(crate) fn marker_visible(&self) -> bool {
        let Some(stop) = self.selected_position().and_then(|p| self.markers.get(p)) else {
            return false;
        };
        self.last
            .as_ref()
            .is_some_and(|f| f.markers.iter().any(|h| h.source == stop.source))
    }
    pub(crate) fn marker_hit(&self, position: Point<Pixels>) -> Option<SourcePoint> {
        let hit = self
            .last
            .as_ref()?
            .markers
            .iter()
            .find(|h| h.bounds.contains(&position))?;
        Some(self.point_at(hit.source))
    }
}
