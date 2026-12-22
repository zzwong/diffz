//! Project attachments onto the cells the file actually displays. Source sides
//! stay separate until a unified context row explicitly joins two coordinates.
use super::*;
use crate::design::{MARKER_WIDTH, Marker, severity_label};
use diffz_core::{
    annotation::{Anchor, Annotation, Severity},
    plural::count,
    review_details::{ThreadIndex, ThreadLocation, review_summary},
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
    preview: Option<Preview>,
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

#[derive(Clone)]
enum Preview {
    Thread(usize, usize),
    Finding(usize),
}

#[derive(Clone)]
struct Summary {
    author: Option<SharedString>,
    title: SharedString,
    reply_author: Option<SharedString>,
    detail: SharedString,
}

impl Preview {
    fn text(&self, snapshot: &Snapshot, annotations: &[Annotation]) -> Summary {
        match self {
            Self::Thread(root, last) => {
                let first = &snapshot.comments[*root];
                let reply = &snapshot.comments[*last];
                let title =
                    review_summary(&first.body, 100).unwrap_or_else(|| "Review thread".into());
                let body = review_summary(&reply.body, 260)
                    .unwrap_or_else(|| "Open thread to read the message".into());
                Summary {
                    author: Some(first.author.clone().into()),
                    title: title.into(),
                    reply_author: (root != last).then(|| reply.author.clone().into()),
                    detail: body.into(),
                }
            }
            Self::Finding(index) => {
                let finding = &annotations[*index];
                let title = crate::review_panels::preview(&finding.title, 100);
                let detail = finding
                    .body
                    .as_deref()
                    .and_then(|text| review_summary(text, 260))
                    .unwrap_or_else(|| crate::review_panels::preview(&finding.title, 260));
                Summary {
                    author: None,
                    title: format!("{} · {title}", severity_label(finding.severity)).into(),
                    reply_author: None,
                    detail: detail.into(),
                }
            }
        }
    }
}

pub(crate) struct InlineReview {
    pub point: SourcePoint,
    pub author: Option<SharedString>,
    pub title: SharedString,
    pub reply_author: Option<SharedString>,
    pub detail: SharedString,
    pub expanded: bool,
    pub bounds: Bounds<Pixels>,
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
    previews: HashMap<Position, (Source, Preview)>,
    summaries: HashMap<Position, Summary>,
    expanded: HashSet<Source>,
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
    fn stop_sources(&self, rows: &SourceRows) -> HashSet<Source> {
        self.items
            .iter()
            .filter_map(|a| {
                let line = if matches!(a.kind, Kind::Report(..)) && a.start != a.end {
                    rows.previous(a.side, a.end).filter(|n| *n >= a.start)?
                } else {
                    a.end
                };
                Some((a.side, line))
            })
            .collect()
    }
    pub(super) fn project(&mut self, rows: &SourceRows) {
        self.stops.clear();
        self.positions.clear();
        self.previews.clear();
        self.summaries.clear();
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
        // Only endpoints can create a stop. Unified context endpoints on
        // either side can refer to the same painted position.
        let mut positions: Vec<_> = ends
            .iter()
            .filter_map(|&(side, line)| {
                let (i, painted) = rows.position(side, line)?;
                Some((i, painted == Side::Right))
            })
            .collect();
        positions.sort_unstable();
        positions.dedup();
        for position @ (i, is_right) in positions {
            let side = if is_right { Side::Right } else { Side::Left };
            let Some(number) = rows.number(side, i) else {
                continue;
            };
            let source = (side, number);
            let other = if !rows.split && is_right {
                rows.number(Side::Left, i).map(|n| (Side::Left, n))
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
        // The two sides of unified context share a single disclosure. Keep
        // distinct split endpoints and never repeat a range on every line.
        for item in &self.items {
            let Some(preview) = &item.preview else {
                continue;
            };
            let source = (item.side, item.end);
            if let Some(&position) = self.positions.get(&source) {
                self.previews
                    .entry(position)
                    .or_insert_with(|| (source, preview.clone()));
            }
        }
    }

    fn card_height(&self, source: Source) -> Pixels {
        crate::design::review_height(self.expanded.contains(&source))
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
                preview: None,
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
                    preview: Some(Preview::Thread(
                        group.root,
                        *group.messages.last().unwrap_or(&group.root),
                    )),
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
                    preview: (n.source == diffz_core::discussion::SOURCE)
                        .then_some(Preview::Finding(i)),
                    kind: Kind::Report(n.severity, n.source == diffz_core::discussion::SOURCE),
                });
            }
        }
        let previous = std::mem::take(&mut self.markers.previews);
        self.markers.items = items;
        self.markers.project(&self.rows);
        self.markers
            .expanded
            .retain(|key| self.markers.positions.contains_key(key));
        if previous.len() != self.markers.previews.len()
            || previous
                .keys()
                .any(|k| !self.markers.previews.contains_key(k))
        {
            self.anchor_visible_selection();
            let affected: HashSet<_> = previous
                .keys()
                .chain(self.markers.previews.keys())
                .map(|k| k.0)
                .collect();
            for index in affected {
                self.refresh_inline_height(index);
            }
        }
        if let Some(frame) = &mut self.last {
            frame.markers.clear();
        }
    }

    pub(super) fn inline_height(&self, row: usize) -> f32 {
        if self.markers.previews.is_empty() || px(self.width) < crate::design::FLOATING_MIN_WIDTH {
            return 0.;
        }
        [false, true]
            .into_iter()
            .filter_map(|right| {
                self.markers
                    .previews
                    .get(&(row, right))
                    .map(|(source, _)| f32::from(self.markers.card_height(*source)))
            })
            .sum()
    }

    /// Even unmeasured source rows have a known amount of review content.
    pub(super) fn reset_height_index(&mut self) {
        let estimate = self.font_size * 1.4 + PAD * 2.;
        self.height_index = HeightIndex::new(self.rows.len(), estimate);
        if px(self.width) >= crate::design::FLOATING_MIN_WIDTH {
            for &(index, _) in self.markers.previews.keys() {
                let _ = self
                    .height_index
                    .update(index, estimate + self.inline_height(index));
            }
        }
    }

    fn refresh_inline_height(&mut self, index: usize) {
        let base = self
            .cache
            .get(&index)
            .map_or(self.font_size * 1.4 + PAD * 2., |row| row.height);
        let _ = self
            .height_index
            .update(index, base + self.inline_height(index));
    }

    pub(crate) fn owns_preview(&self, point: &SourcePoint) -> bool {
        point.snapshot == self.snapshot.id
            && point.file == self.file
            && self
                .markers
                .positions
                .get(&(point.side, point.line))
                .is_some_and(|pos| self.markers.previews.contains_key(pos))
    }

    pub(crate) fn toggle_inline(&mut self, point: &SourcePoint) {
        let source = (point.side, point.line);
        if !self.markers.expanded.insert(source) {
            self.markers.expanded.remove(&source);
        }
        if let Some(&(row, _)) = self.markers.positions.get(&source) {
            self.refresh_inline_height(row);
        }
    }

    // The caller supplies the same immutable annotation list used to project the stops.
    // Parse only cards intersecting this frame and reuse their text while scrolling.
    pub(crate) fn inline_reviews(
        &mut self,
        frame: &Frame,
        annotations: &[Annotation],
    ) -> Vec<InlineReview> {
        let mut cards = vec![];
        if self.markers.previews.is_empty() || px(self.width) < crate::design::FLOATING_MIN_WIDTH {
            return cards;
        }
        let clip = self.review_clip(frame);
        for row in &frame.rows {
            let mut y = frame.bounds.top() + px(row.y + row.row.height);
            for right in [false, true] {
                let position = (row.index, right);
                let Some((source, summary)) = self.markers.previews.get(&position) else {
                    continue;
                };
                let height = self.markers.card_height(*source);
                let width = clip.size.width;
                let bounds = Bounds::new(point(frame.bounds.left(), y), size(width, height));
                y += height;
                if !bounds.intersects(&clip) {
                    continue;
                }
                let stop = self.markers.get(position).unwrap();
                let count = stop.tally.marker().count;
                let multiple = (count > 1).then(|| stop.tally.describe());
                let Summary {
                    mut title,
                    mut detail,
                    mut author,
                    mut reply_author,
                } = self
                    .markers
                    .summaries
                    .entry(position)
                    .or_insert_with(|| summary.text(&self.snapshot, annotations))
                    .clone();
                let expanded = self.markers.expanded.contains(source);
                if let Some(description) = multiple {
                    title = description.into();
                    let by = reply_author
                        .take()
                        .or(author.take())
                        .map(|name| format!("{name} · "))
                        .unwrap_or_default();
                    detail = format!("Showing 1 of {count} · {by}{detail}").into();
                } else if expanded && author.is_some() && reply_author.is_none() {
                    // A lone comment moves to the two-line area instead of repeating itself.
                    title = "Comment".into();
                }
                let title = if self.split {
                    format!("{} · {title}", source.0.span(source.1, source.1)).into()
                } else {
                    title
                };
                cards.push(InlineReview {
                    point: self.point_at(*source),
                    author,
                    title,
                    reply_author,
                    detail,
                    expanded,
                    bounds,
                });
            }
        }
        cards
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
        self.rows
            .position(p.side, p.line)
            .map(|(i, side)| (i, side == Side::Right))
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
        self.rows.number(side, index)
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

    pub(crate) fn review_clip(&self, frame: &Frame) -> Bounds<Pixels> {
        let mut clip = frame.bounds;
        if let Some(width) = self.marker_width {
            clip.size.width = clip.size.width.min(width);
        }
        if self.scrollbars_visible && self.max_horizontal > 0. {
            clip.size.height = (clip.size.height - px(BAR)).max(px(0.));
        }
        if self.scrollbars_visible && self.height_index.total() > self.height {
            clip.size.width = (clip.size.width - px(BAR)).max(px(0.));
        }
        clip
    }

    pub(super) fn marker_hits(&self, frame: &Frame) -> Vec<MarkerHit> {
        let mut hits = vec![];
        if self.markers.stops.is_empty() {
            return hits;
        }
        let selected = self.selected_position();
        let clip = self.review_clip(frame);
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
