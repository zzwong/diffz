//! Native viewport with variable row heights anchored to source locations.
//! Row numbers can change; a source point and viewport offset survive remeasurement.
//! GPUI measures and paints text. Prefix height estimates serve the scrollbar only.
mod highlights;
pub(crate) use highlights::{Highlights, PREVIEW_LIMIT, TOKEN_LIMIT};
mod layout;
mod markers;
mod navigation;
pub(crate) use markers::{InlineReview, Target};
mod paint;
mod rows;
use crate::{
    native_text::{NativeLine, label_width, paint_label},
    theme::{Ink, Skin, Tone},
};
use diffz_core::{
    anchor::ViewportAnchor,
    domain::*,
    height_index::HeightIndex,
    lens::noise::Reason,
    patch::RowKind,
    presentation::{self, Cell, DisplayRow},
    syntax::Span,
};
use gpui_kit::*;
pub(crate) use rows::RowIndex;
pub use rows::SourceRows;
use std::{collections::HashMap, ops::Range, sync::Arc};

const PAD: f32 = 1.0;
/// Space between the last glyph of a line and the end-of-file note.
const NOTE_GAP: f32 = 12.0;
/// Distance from a cell's left edge to its line numbers.
const NUMBER_INSET: f32 = 8.0;
pub(crate) const BAR: f32 = 12.0;
const THUMB_ALPHA: f32 = 0.5;

/// The scrollbar thumb of the source and rich views: the muted ink, half faded over whatever
/// the diff paints beneath it.
pub(crate) fn thumb_color(skin: Skin) -> Hsla {
    skin.muted.opacity(THUMB_ALPHA)
}

/// Top offset and height of a vertical scrollbar thumb inside a track of `view_height`,
/// for `content_height` of content scrolled `scrolled` pixels down. Shared by the source
/// view and the rich view so both bars read the same.
pub(crate) fn vertical_thumb(view_height: f32, content_height: f32, scrolled: f32) -> (f32, f32) {
    let total = content_height.max(view_height);
    let thumb = (view_height * view_height / total.max(1.0)).clamp(24.0, view_height.max(24.0));
    let top = if total > view_height {
        (scrolled / (total - view_height)).clamp(0.0, 1.0) * (view_height - thumb).max(0.0)
    } else {
        0.0
    };
    (top, thumb)
}
#[derive(Clone)]
pub struct MeasuredCell {
    pub cell: Cell,
    pub side: Side,
    pub x: f32,
    pub width: f32,
    pub gutter: f32,
    pub native: std::result::Result<Arc<NativeLine>, String>,
    /// Width the end-of-file note takes after the text, gap included; `None` when the
    /// line ends normally.
    pub note: Option<f32>,
}
#[derive(Clone)]
pub struct MeasuredRow {
    pub cells: Vec<MeasuredCell>,
    pub label: Option<String>,
    pub height: f32,
    pub unified: bool,
    pub old_number: Option<u32>,
    /// Height of the context-expansion band beneath a hunk header; zero means it is empty.
    pub band: f32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextRequest {
    /// Request up to ten hidden lines immediately above the hunk.
    Above,
    /// Request up to ten hidden lines immediately below the hunk.
    Below,
    /// Request all hidden lines between this hunk and its predecessor or file start.
    All,
}
impl ContextRequest {
    pub fn above(self) -> bool {
        !matches!(self, Self::Below)
    }
}
/// Clickable context-band text for a hunk, located in viewport coordinates.
#[derive(Clone)]
pub struct ContextControl {
    pub row: usize,
    pub request: ContextRequest,
    pub label: String,
    pub x: Range<f32>,
}
const CONTEXT_BAND: f32 = 24.0;
const CONTEXT_STEP: u32 = 10;
const CONTEXT_BUDGET: u32 = 1000;
#[derive(Clone)]
pub struct PositionedRow {
    pub index: usize,
    pub y: f32,
    pub row: Arc<MeasuredRow>,
}
#[derive(Clone)]
pub struct Frame {
    pub horizontal_track: Bounds<Pixels>,
    pub horizontal_thumb: Bounds<Pixels>,
    pub bounds: Bounds<Pixels>,
    pub rows: Vec<PositionedRow>,
    pub horizontal: f32,
    pub thumb: Bounds<Pixels>,
    pub context_controls: Vec<ContextControl>,
    pub(crate) markers: Vec<markers::MarkerHit>,
}
#[derive(Clone, Copy, Default)]
struct Cursor {
    row: usize,
    offset: f32,
}
impl Cursor {
    fn needs_bottom_fill(self, end_y: f32, height: f32) -> bool {
        end_y < height && (self.row > 0 || self.offset > 0.)
    }
}
pub type Decorations = HashMap<(Side, u32), Vec<Span>>;
/// The worker can finish while GPUI lays out the first frame. The painter
/// and the normal UI completion callback both check this slot without waiting.
pub(crate) struct PendingHighlight {
    cancel: Arc<std::sync::atomic::AtomicUsize>,
    preview: std::sync::OnceLock<Arc<Highlights>>,
    spans: std::sync::OnceLock<Arc<Highlights>>,
}

impl PendingHighlight {
    pub(crate) fn preview(&self, spans: &Decorations) {
        if let Some(colors) = Highlights::pack(spans, PREVIEW_LIMIT) {
            let _ = self.preview.set(colors);
        }
    }

    pub(crate) fn publish(&self, spans: Decorations) {
        let _ = self.spans.set(Arc::new(Highlights::Full(spans)));
    }
}

/// What the gutter says about the release of one changed line in a compare.
#[derive(Clone, Debug, PartialEq)]
pub struct ReleaseMark {
    /// The release whose color marks the line; `None` when it cannot be told.
    pub release: Option<usize>,
    /// Shown while the line is hovered: the tag and commit, or what is known of a removal.
    pub label: String,
    /// Faded because the view is narrowed to another release.
    pub dim: bool,
}

pub(crate) struct ReleaseMarks {
    pub path: String,
    pub focus: Option<usize>,
    pub removed: Option<ReleaseMark>,
    pub blame: std::rc::Weak<diffz_core::review_details::BlameRead>,
}

impl Viewport {
    pub fn release_mark(&self, side: Side, line: u32) -> Option<ReleaseMark> {
        self.releases.as_ref()?;
        let (index, _) = self.rows.position(side, line)?;
        let (rows, offset) = self.rows.source(&self.snapshot, side, index)?;
        self.line_release(rows.get(offset)?.kind, line, true)
    }

    fn line_release(&self, kind: RowKind, line: u32, label: bool) -> Option<ReleaseMark> {
        let marks = self.releases.as_ref()?;
        match kind {
            RowKind::Context => return None,
            RowKind::Removed => {
                let removed = marks.removed.as_ref()?;
                return Some(ReleaseMark {
                    release: removed.release,
                    dim: removed.dim,
                    label: if label {
                        removed.label.clone()
                    } else {
                        String::new()
                    },
                });
            }
            RowKind::Added => {}
        }
        let blame = marks.blame.upgrade()?;
        let b = diffz_core::review_details::blamed(&blame, &marks.path, line)?;
        let release = self.snapshot.overview.releases.get(b.release)?;
        let label = if label {
            let head = self
                .snapshot
                .remote
                .as_ref()
                .and_then(|t| t.compare.as_ref())
                .map_or("head", |c| c.head.as_str());
            format!(
                "Changed in {} · {}",
                release.name(head),
                &b.commit[..b.commit.len().min(7)]
            )
        } else {
            String::new()
        };
        Some(ReleaseMark {
            release: Some(b.release),
            label,
            dim: marks.focus.is_some_and(|f| f != b.release),
        })
    }
}
/// Horizontal padding that keeps a revealed match away from the text boundary.
const REVEAL_MARGIN: f32 = 24.0;
/// Find the smallest change to `current` that places `x1..x2` in the visible-width
/// window. If the range is wider than the window, preserve its starting edge.
fn reveal_horizontal(current: f32, x1: f32, x2: f32, visible: f32) -> f32 {
    let mut h = current.max(0.0);
    if x2 + REVEAL_MARGIN > h + visible {
        h = x2 + REVEAL_MARGIN - visible;
    }
    if x1 - REVEAL_MARGIN < h {
        h = x1 - REVEAL_MARGIN;
    }
    h.max(0.0)
}
pub struct Viewport {
    pub snapshot: Arc<Snapshot>,
    pub file: FileId,
    pub rows: SourceRows,
    pub split: bool,
    pub wrap: bool,
    pub font_size: f32,
    pub family: String,
    pub selection: Option<SourceSelection>,
    pub active_search: Option<SourceSelection>,
    // A lens or draft selects real text for copy and commenting, but points
    // to whole lines. Only paint the row treatment while that range is intact.
    linked_lines: Option<SourceSelection>,
    pub(crate) decorations: Arc<Highlights>,
    pending_highlight: Option<Arc<PendingHighlight>>,
    pub anchor: Option<ViewportAnchor>,
    pub last: Option<Frame>,
    pub expanded: HashMap<usize, (u32, u32)>,
    pub(crate) moved: std::collections::HashSet<(Side, u32)>,
    folded_expansion: Option<HashMap<usize, (u32, u32)>>,
    pub scoped: bool,
    pub(crate) markers: markers::MarkerIndex,
    pub(crate) marker_width: Option<Pixels>,
    pub(crate) marker_focus: bool,
    pub scrollbars_visible: bool,
    pub horizontal: f32,
    pub max_horizontal: f32,
    cursor: Cursor,
    hunk_target: Option<usize>,
    width: f32,
    height: f32,
    dirty: bool,
    pending_anchor: bool,
    pending_scroll: f32,
    cache: HashMap<usize, Arc<MeasuredRow>>,
    cache_bytes: usize,
    pub hovered: Option<SourcePoint>,
    pub(crate) releases: Option<ReleaseMarks>,
    pub hover_cursor: CursorStyle,
    /// Edge being pulled to turn the file (`0` for none) and how far, 0 to 1.
    pub pull: (i8, f32),
    height_index: HeightIndex,
    digits: usize,
    gutter: f32,
    stacked_numbers: bool,
    /// Byte range on the anchored line to reveal horizontally; `restore_anchor` clears it.
    focus: Option<Range<usize>>,
    /// `reveal` or a click on a fold notice had to clear folds to show a hidden line.
    folds_cleared: bool,
}
impl Viewport {
    // An active preview and the next file share the same payload budget.
    pub(crate) fn prediction_budget(&self) -> usize {
        if self.pending_highlight.is_some() {
            TOKEN_LIMIT - PREVIEW_LIMIT
        } else {
            TOKEN_LIMIT
        }
    }

    // Never expose provisional colors to the lookahead or save them on a reversal.
    fn paint_colors(&self) -> &Arc<Highlights> {
        self.pending_highlight
            .as_ref()
            .filter(|p| p.cancel.load(std::sync::atomic::Ordering::Relaxed) == 0)
            .and_then(|p| p.preview.get())
            .unwrap_or(&self.decorations)
    }

    pub(crate) fn begin_highlight(
        &mut self,
        cancel: Arc<std::sync::atomic::AtomicUsize>,
    ) -> Arc<PendingHighlight> {
        let pending = Arc::new(PendingHighlight {
            cancel,
            preview: Default::default(),
            spans: Default::default(),
        });
        self.pending_highlight = Some(pending.clone());
        pending
    }

    /// Only the first consumer installs the result. If paint wins, the
    /// completion callback has no reason to schedule another frame.
    pub(crate) fn install_highlight(&mut self) -> bool {
        let Some(pending) = &self.pending_highlight else {
            return false;
        };
        if pending.cancel.load(std::sync::atomic::Ordering::Relaxed) != 0 {
            self.pending_highlight = None;
            return false;
        }
        let Some(spans) = pending.spans.get() else {
            return false;
        };
        self.decorations = spans.clone();
        self.pending_highlight = None;
        true
    }

    pub fn new(
        snapshot: Arc<Snapshot>,
        file: FileId,
        split: bool,
        wrap: bool,
        font_size: f32,
        family: String,
        anchor: Option<ViewportAnchor>,
    ) -> Self {
        let rows = SourceRows::new(&snapshot, &file, split);
        Self::from_rows(snapshot, file, rows, wrap, font_size, family, anchor)
    }

    pub(crate) fn from_rows(
        snapshot: Arc<Snapshot>,
        file: FileId,
        rows: SourceRows,
        wrap: bool,
        font_size: f32,
        family: String,
        anchor: Option<ViewportAnchor>,
    ) -> Self {
        let split = rows.split;
        let digits = rows.digits();
        Self {
            expanded: HashMap::new(),
            folded_expansion: None,
            moved: Default::default(),
            scoped: false,
            markers: Default::default(),
            marker_width: None,
            marker_focus: false,
            digits,
            gutter: 0.,
            stacked_numbers: false,
            height_index: HeightIndex::new(rows.len(), 28.0),
            snapshot,
            file,
            rows,
            split,
            wrap,
            font_size,
            family,
            selection: None,
            active_search: None,
            linked_lines: None,
            decorations: Arc::new(Highlights::Full(HashMap::new())),
            pending_highlight: None,
            anchor,
            last: None,
            horizontal: 0.0,
            scrollbars_visible: false,
            max_horizontal: 0.0,
            cursor: Cursor::default(),
            hunk_target: None,
            width: 0.0,
            height: 0.0,
            dirty: true,
            pending_anchor: false,
            focus: None,
            folds_cleared: false,
            pending_scroll: 0.0,
            cache: HashMap::new(),
            cache_bytes: 0,
            hovered: None,
            releases: None,
            hover_cursor: CursorStyle::Arrow,
            pull: (0, 0.),
        }
    }
    pub fn draft_selection(&self) -> Option<SourceSelection> {
        self.selection.clone()
    }
    pub fn select_at(&mut self, position: Point<Pixels>) -> Option<SourcePoint> {
        self.linked_lines = None;
        self.hunk_target = None;
        if self.rows.is_whole() && self.whole_notice_hit(position) {
            self.clear_folds();
            self.selection = None;
            return None;
        }
        let point = self.hit(position);
        self.selection = point.as_ref().map(|point| SourceSelection {
            start: point.clone(),
            end: point.clone(),
        });
        point
    }
    fn whole_notice_hit(&self, position: Point<Pixels>) -> bool {
        let Some(frame) = &self.last else {
            return false;
        };
        if !frame.bounds.contains(&position)
            || self.hit_scrollbar(position).is_some()
            || self.hit_horizontal_scrollbar(position).is_some()
        {
            return false;
        }
        let y = f32::from(position.y - frame.bounds.top());
        frame
            .rows
            .iter()
            .any(|p| y >= p.y && y < p.y + p.row.height)
    }
    /// The moved line whose gutter arrow sits under `position`. The action column at the
    /// right of the gutter belongs to the arrow; the source text does not.
    pub(crate) fn moved_at(&self, position: Point<Pixels>) -> Option<(Side, u32)> {
        let point = self.hit(position)?;
        if !self.moved.contains(&(point.side, point.line)) {
            return None;
        }
        let frame = self.last.as_ref()?;
        let x = f32::from(position.x - frame.bounds.left());
        frame
            .rows
            .iter()
            .flat_map(|p| p.row.cells.iter())
            .any(|cell| {
                cell.side == point.side
                    && cell.cell.number == point.line
                    && cell.width >= cell.gutter
                    && cell.moved_band().contains(&x)
            })
            .then_some((point.side, point.line))
    }

    /// The comment `+` trigger under `position`, when the line is hovered and accepts a
    /// draft. A moved row keeps its gutter arrow visible by placing `+` in the marker column.
    pub(crate) fn comment_plus_hit(&self, position: Point<Pixels>) -> Option<SourcePoint> {
        if self.scoped {
            return None;
        }
        let point = self.hit(position)?;
        if self.marked(point.side, point.line) {
            return None;
        }
        if !self
            .hovered
            .as_ref()
            .is_some_and(|p| p.side == point.side && p.line == point.line)
        {
            return None;
        }
        let frame = self.last.as_ref()?;
        let x = f32::from(position.x - frame.bounds.left());
        let moved = self.moved.contains(&(point.side, point.line));
        frame
            .rows
            .iter()
            .filter(|r| self.original_row(r.index))
            .flat_map(|r| &r.row.cells)
            .any(|cell| {
                if cell.side != point.side
                    || cell.cell.number != point.line
                    || cell.width < cell.gutter
                {
                    return false;
                }
                let center = cell.comment_plus_center(moved);
                x >= center - 10. && x < center + 10.
            })
            .then_some(point)
    }

    pub fn configure(&mut self, split: bool, wrap: bool, font_size: f32) {
        if split != self.split {
            self.expanded.clear();
            self.folded_expansion = None;
            self.rows.clear_context();
        }
        self.reflow(split, wrap, font_size);
    }

    pub(crate) fn set_folds(&mut self, whole: bool, hunks: &[usize]) {
        let was_whole = self.rows.is_whole();
        if !self.rows.set_folds(whole, hunks) {
            return;
        }
        self.folds_cleared = false;
        let whole = self.rows.is_whole();
        if whole && !was_whole {
            self.folded_expansion = Some(std::mem::take(&mut self.expanded));
        } else if !whole && was_whole {
            self.expanded = self.folded_expansion.take().unwrap_or_default();
        }
        self.reset_fold_geometry();
    }

    /// Supply the noise lens's reasons for the current folds so labels explain why
    /// a file or hunk is hidden. Folds themselves are applied by `set_folds`.
    pub(crate) fn set_fold_info(&mut self, whole: Option<Reason>, hunks: &[(usize, Reason)]) {
        if self.rows.set_fold_info(whole, hunks) {
            self.reset_fold_geometry();
        }
    }

    fn clear_folds(&mut self) -> bool {
        let was_whole = self.rows.is_whole();
        if !self.rows.set_folds(false, &[]) {
            return false;
        }
        self.rows.set_fold_info(None, &[]);
        if was_whole {
            self.expanded = self.folded_expansion.take().unwrap_or_default();
        }
        self.reset_fold_geometry();
        self.folds_cleared = true;
        true
    }

    pub(crate) fn take_folds_cleared(&mut self) -> bool {
        std::mem::take(&mut self.folds_cleared)
    }

    /// Which fold Enter or Right would reveal at the current keyboard position.
    pub(crate) fn fold_target(&self) -> Option<Option<usize>> {
        if self.rows.is_whole() {
            return Some(None);
        }
        let row = self.hunk_target?;
        let h = self.rows.folded_hunk_at(row)?;
        let active_selection = self.selection.as_ref().is_some_and(|s| {
            s.start.snapshot == self.snapshot.id
                && s.start.file == self.file
                && self.rows.position(s.start.side, s.start.line).is_some()
        });
        (!active_selection).then_some(Some(h))
    }

    fn reset_fold_geometry(&mut self) {
        self.last = None;
        self.dirty = true;
        self.hunk_target = None;
        self.cache.clear();
        self.cache_bytes = 0;
        self.max_horizontal = 0.0;
        self.markers.project(&self.rows);
        self.reset_height_index();
    }

    pub(crate) fn fit_split(&mut self, split: bool) {
        // Layout changes the displayed cells, never the source selection.
        self.reflow(split, self.wrap, self.font_size);
    }

    fn reflow(&mut self, split: bool, wrap: bool, font_size: f32) {
        let font_size = font_size.clamp(10.0, 30.0);
        if self.split == split && self.wrap == wrap && (self.font_size - font_size).abs() < 0.01 {
            return;
        }
        self.anchor_visible_selection();
        if split != self.split {
            self.hunk_target = None;
            self.rows.set_split(split);
            self.markers.project(&self.rows);
        }
        if wrap && !self.wrap {
            self.horizontal = 0.0;
        }
        self.split = split;
        self.wrap = wrap;
        self.font_size = font_size;
        self.dirty = true;
        self.last = None;
    }
    pub fn scroll(&mut self, dx: f32, dy: f32) {
        if dy != 0. {
            self.hunk_target = None;
        }
        if dx.is_finite() {
            self.horizontal = (self.horizontal + dx).clamp(0.0, self.max_horizontal.max(0.0));
        }
        if dy.is_finite() {
            self.pending_scroll = (self.pending_scroll + dy).clamp(-1_000_000.0, 1_000_000.0);
        }
    }
    pub fn jump_fraction(&mut self, fraction: f32) {
        self.hunk_target = None;
        let (row, offset) = self
            .height_index
            .locate(fraction.clamp(0.0, 1.0) * (self.height_index.total() - self.height).max(0.0));
        self.cursor = Cursor { row, offset };
        self.anchor = None;
        self.pending_scroll = 0.0;
    }
    pub fn reveal(&mut self, point: SourcePoint) {
        self.hunk_target = None;
        self.focus = None;
        if point.snapshot != self.snapshot.id || point.file != self.file {
            return;
        }
        if self.rows.position(point.side, point.line).is_none() {
            self.clear_folds();
        }
        self.anchor = Some(ViewportAnchor {
            point,
            viewport_y: self.font_size * 3.0,
            horizontal: self.horizontal,
        });
        self.pending_anchor = true;
        self.pending_scroll = 0.0;
    }
    /// Reveal `start` and scroll horizontally until its byte range fits.
    pub fn reveal_range(&mut self, start: SourcePoint, end_byte: usize) {
        let range = start.byte_column..end_byte.max(start.byte_column);
        self.reveal(start);
        if self.anchor.is_some() {
            self.focus = Some(range);
        }
    }
    /// Start a newly selected file at its first hunk, ignoring any saved anchor.
    pub fn jump_first_hunk(&mut self) {
        self.hunk_target = self.rows.headers().first().copied();
        self.cursor = self
            .hunk_target
            .map_or_else(Cursor::default, |row| Cursor { row, offset: 0. });
        self.anchor = None;
        self.pending_anchor = false;
        self.pending_scroll = 0.;
        self.focus = None;
    }
    pub fn next_hunk(&mut self, forward: bool) -> Option<(usize, usize)> {
        let current = self.hunk_target.unwrap_or(self.cursor.row);
        let index = if forward {
            self.rows.headers().partition_point(|&row| row <= current)
        } else {
            self.rows
                .headers()
                .partition_point(|&row| row < current)
                .checked_sub(1)?
        };
        let target = *self.rows.headers().get(index)?;
        self.hunk_target = Some(target);
        self.cursor = Cursor {
            row: target,
            offset: 0.,
        };
        self.anchor = None;
        self.pending_scroll = 0.;
        Some((index + 1, self.rows.headers().len()))
    }
    pub fn hit(&self, position: Point<Pixels>) -> Option<SourcePoint> {
        let frame = self.last.as_ref()?;
        if !frame.bounds.contains(&position)
            || self.hit_scrollbar(position).is_some()
            || self.hit_horizontal_scrollbar(position).is_some()
        {
            return None;
        }
        let x = f32::from(position.x - frame.bounds.left());
        let y = f32::from(position.y - frame.bounds.top());
        for p in &frame.rows {
            if y < p.y || y >= p.y + p.row.height {
                continue;
            }
            for cell in &p.row.cells {
                if x < cell.x || x >= cell.x + cell.width {
                    continue;
                }
                let line = cell.native.as_ref().ok()?;
                let cy = y - p.y - PAD;
                let numbers = self.stacked_numbers && x < cell.number_end();
                let height = if numbers {
                    line.line_height
                        * if cell.cell.kind == RowKind::Context {
                            2.
                        } else {
                            1.
                        }
                } else {
                    line.height
                };
                if cy < 0.0 || cy >= height {
                    return None;
                }
                let byte = if numbers {
                    0
                } else if x < cell.x + cell.gutter {
                    line.source_at_fragment((cy / line.line_height) as usize)
                } else {
                    line.hit(x - cell.x - cell.gutter + frame.horizontal, cy)?
                };
                return Some(SourcePoint {
                    snapshot: self.snapshot.id.clone(),
                    file: self.file.clone(),
                    side: cell.side,
                    line: cell.cell.number,
                    byte_column: byte,
                });
            }
        }
        None
    }
    pub fn line_number_hit(
        &self,
        position: Point<Pixels>,
        window: &mut Window,
    ) -> Option<SourcePoint> {
        let mut point = self.hit(position)?;
        let frame = self.last.as_ref()?;
        let x = f32::from(position.x - frame.bounds.left());
        let row = frame.rows.iter().find(|r| {
            position.y >= frame.bounds.top() + px(r.y)
                && position.y < frame.bounds.top() + px(r.y + r.row.height)
        })?;
        let cell = row
            .row
            .cells
            .iter()
            .find(|c| c.side == point.side && c.cell.number == point.line)?;
        if x >= cell.number_end() {
            return None;
        }
        if self.stacked_numbers {
            let y = f32::from(position.y - frame.bounds.top()) - row.y - PAD;
            if cell.cell.kind == RowKind::Context && y < cell.native.as_ref().ok()?.line_height {
                point.side = Side::Left;
                point.line = row.row.old_number?;
            }
        } else if row.row.unified {
            let old_end = cell.x
                + 8.
                + label_width(
                    &"0".repeat(self.digits + 1),
                    self.font_size,
                    &self.family,
                    window,
                );
            if x < old_end {
                point.side = Side::Left;
                point.line = row.row.old_number?;
            } else if cell.side != Side::Right {
                return None;
            }
        }
        point.byte_column = 0;
        Some(point)
    }
    pub fn select_source_line(&mut self, point: SourcePoint) {
        let line = point.line;
        self.select_lines(point, line);
        self.linked_lines = None;
    }

    fn linked_lines(&self) -> Option<&SourceSelection> {
        let selection = self.selection.as_ref()?;
        self.linked_lines
            .as_ref()
            .filter(|target| target.start == selection.start && target.end == selection.end)
    }

    pub(crate) fn select_search_match(&mut self, selection: SourceSelection) {
        self.linked_lines = None;
        self.active_search = Some(selection.clone());
        self.selection = Some(selection);
    }

    pub(crate) fn select_linked_lines(&mut self, point: SourcePoint, last: u32) {
        self.select_lines(point, last);
        self.linked_lines = self.selection.clone();
        self.active_search = None;
    }

    /// Include the text of the last line, even for a multi-line selection.
    fn select_lines(&mut self, point: SourcePoint, last: u32) {
        let mut end = point.clone();
        end.line = last;
        end.byte_column = self
            .snapshot
            .file(&self.file)
            .and_then(|f| f.line(point.side, last))
            .map_or(0, |r| r.text().len());
        self.selection = Some(SourceSelection { start: point, end });
        self.hunk_target = None;
    }
    pub fn hit_horizontal_scrollbar(&self, position: Point<Pixels>) -> Option<f32> {
        let f = self.last.as_ref()?;
        if self.scrollbars_visible
            && self.max_horizontal > 0.0
            && f.horizontal_track.contains(&position)
        {
            Some(
                (f32::from(position.x - f.horizontal_track.left())
                    / f32::from(f.horizontal_track.size.width).max(1.0))
                .clamp(0.0, 1.0),
            )
        } else {
            None
        }
    }
    pub fn hit_scrollbar(&self, position: Point<Pixels>) -> Option<f32> {
        let f = self.last.as_ref()?;
        if self.scrollbars_visible
            && self.height_index.total() > self.height
            && f.bounds.contains(&position)
            && position.x >= f.bounds.right() - px(BAR)
        {
            Some(
                (f32::from(position.y - f.bounds.top()) / f32::from(f.bounds.size.height).max(1.0))
                    .clamp(0.0, 1.0),
            )
        } else {
            None
        }
    }
    /// Offset of the end-of-file note from the origin of the cell's text: after the last
    /// fragment, on its line, so the note never enters the gutter or adds a row.
    fn note_offset(&self, cell: &MeasuredCell) -> Option<(f32, f32)> {
        cell.note?;
        let line = cell.native.as_ref().ok()?;
        let last = line.fragments.last()?;
        let centred =
            (line.line_height - crate::design::diff_label_size(self.font_size) * 1.4) / 2.0;
        Some((f32::from(last.layout.width) + NOTE_GAP, last.y + centred))
    }
    /// The line numbers painted in a cell's gutter.
    fn number_label(&self, row: &MeasuredRow, cell: &MeasuredCell) -> String {
        if row.unified && !self.stacked_numbers {
            format!(
                "{:>d$} {:>d$}",
                row.old_number.map(|n| n.to_string()).unwrap_or_default(),
                if cell.side == Side::Right {
                    cell.cell.number.to_string()
                } else {
                    String::new()
                },
                d = self.digits
            )
        } else {
            cell.cell.number.to_string()
        }
    }
    fn selection_range(
        &self,
        cell: &MeasuredCell,
        unified: bool,
        old_number: Option<u32>,
    ) -> Option<Range<usize>> {
        let s = self.selection.as_ref()?;
        if s.start.snapshot != self.snapshot.id || s.start.file != self.file {
            return None;
        }
        let line = if s.start.side == cell.side {
            cell.cell.number
        } else if unified && s.start.side == Side::Left && cell.cell.kind == RowKind::Context {
            old_number?
        } else {
            return None;
        };
        let (a, b) = if (s.start.line, s.start.byte_column) <= (s.end.line, s.end.byte_column) {
            (&s.start, &s.end)
        } else {
            (&s.end, &s.start)
        };
        if line < a.line || line > b.line {
            return None;
        }
        let lo = if line == a.line { a.byte_column } else { 0 };
        let hi = if line == b.line {
            b.byte_column
        } else {
            cell.cell.text.len()
        };
        (lo < hi).then_some(lo..hi)
    }
}

impl MeasuredCell {
    fn number_end(&self) -> f32 {
        self.x + self.gutter - 25. - crate::design::MARKER_WIDTH
    }
    /// Center X of the hover comment `+` trigger. A moved row keeps its gutter arrow in
    /// the action column, so its trigger uses the free marker column.
    pub(crate) fn comment_plus_center(&self, moved: bool) -> f32 {
        self.x + self.gutter - if moved { 47. } else { 14. }
    }
    /// Center X of the moved-block gutter arrow.
    pub(crate) fn moved_arrow_center(&self) -> f32 {
        self.x + self.gutter - 16.
    }
    /// The clickable X range at the right of the gutter that belongs to the moved arrow.
    pub(crate) fn moved_band(&self) -> Range<f32> {
        self.x + self.gutter - 25. ..self.x + self.gutter
    }
}

impl MeasuredRow {
    fn estimated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self
                .cells
                .iter()
                .map(|c| {
                    c.cell.text.len()
                        + c.cell.intra.capacity() * size_of::<Range<usize>>()
                        + c.native.as_ref().map_or(0, |n| n.estimated_bytes())
                })
                .sum::<usize>()
    }
}

#[derive(Clone, Copy)]
pub enum Motion {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    First,
    Last,
}

#[cfg(test)]
mod note_test;

#[cfg(test)]
mod hunk_navigation_tests {
    use super::{Cursor, Viewport};
    use diffz_core::domain::Snapshot;
    use std::sync::Arc;
    #[test]
    fn hunk_navigation_advances_even_when_layout_clamps_the_top_row() {
        let snapshot = Arc::new(Snapshot::new(
            "test".into(),
            diffz_core::patch::parse_patch(
                b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n one\n@@ -4 +4 @@\n two\n@@ -8 +8 @@\n three\n",
                Default::default(),
            )
            .unwrap(),
            None,
            vec![],
        ));
        let file = snapshot.patch.files[0].id.clone();
        let mut v = Viewport::new(snapshot, file, false, false, 14., "Menlo".into(), None);
        assert_eq!(v.rows.headers(), [0, 2, 4]);
        assert_eq!(v.next_hunk(true), Some((2, 3)));
        v.cursor = Cursor::default(); // A short file remains scrolled to the top.
        assert_eq!(v.next_hunk(true), Some((3, 3)));
        v.cursor = Cursor::default();
        assert_eq!(v.next_hunk(true), None);
        assert_eq!(v.next_hunk(false), Some((2, 3)));
        v.cursor = Cursor::default();
        assert_eq!(v.next_hunk(false), Some((1, 3)));
        assert_eq!(v.next_hunk(false), None);
        v.scroll(0., 20.);
        assert_eq!(v.next_hunk(true), Some((2, 3)));
    }
}

#[cfg(test)]
mod moved_hit_tests {
    use super::Viewport;
    use diffz_core::{
        domain::{Side, Snapshot},
        patch::parse_patch,
    };
    use gpui_kit::{
        AnyWindowHandle, AppContext, Bounds, Empty, TestAppContext, WindowOptions, point, px, size,
    };
    use std::sync::Arc;

    const PATCH: &[u8] = b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -10,2 +20,2 @@ section\n-old\n+new\n keep\n";

    fn window(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(gpui_kit::init);
        crate::test_support::open_window(cx, WindowOptions::default(), |_, cx| cx.new(|_| Empty)).0
    }

    fn viewport(split: bool) -> Viewport {
        let snapshot = Arc::new(Snapshot::new(
            "moved-hit".into(),
            parse_patch(PATCH, Default::default()).unwrap(),
            None,
            vec![],
        ));
        let file = snapshot.patch.files[0].id.clone();
        Viewport::new(snapshot, file, split, false, 14., "Menlo".into(), None)
    }

    #[gpui_kit::test]
    fn moved_at_matches_only_the_gutter_of_a_moved_line(cx: &mut TestAppContext) {
        let handle = window(cx);
        cx.update_window(handle, |_, window, _| {
            for split in [false, true] {
                let mut v = viewport(split);
                v.configure(split, false, 14.);
                v.moved.insert((Side::Left, 10));
                v.moved.insert((Side::Right, 20));
                let bounds = Bounds::new(point(px(10.), px(20.)), size(px(900.), px(400.)));
                let frame = v.frame(bounds, window);
                for (side, line) in [(Side::Left, 10), (Side::Right, 20)] {
                    let (row, cell) = frame
                        .rows
                        .iter()
                        .find_map(|p| {
                            p.row
                                .cells
                                .iter()
                                .find(|c| c.side == side && c.cell.number == line)
                                .map(|c| (p, c))
                        })
                        .unwrap_or_else(|| panic!("missing {side:?} {line} in split {split}"));
                    let gutter =
                        frame.bounds.origin + point(px(cell.moved_arrow_center()), px(row.y + 6.));
                    assert_eq!(v.moved_at(gutter), Some((side, line)), "split {split}");
                    let text =
                        frame.bounds.origin + point(px(cell.x + cell.gutter + 12.), px(row.y + 6.));
                    assert_eq!(v.moved_at(text), None, "source text, split {split}");
                }
                let (row, cell) = frame
                    .rows
                    .iter()
                    .find_map(|p| {
                        p.row
                            .cells
                            .iter()
                            .find(|c| !v.moved.contains(&(c.side, c.cell.number)))
                            .map(|c| (p, c))
                    })
                    .expect("a non-moved line");
                let gutter =
                    frame.bounds.origin + point(px(cell.moved_arrow_center()), px(row.y + 6.));
                assert_eq!(v.moved_at(gutter), None, "non-moved row, split {split}");
            }
        })
        .unwrap();
    }
}

#[cfg(test)]
mod first_hunk_reset_tests {
    use super::{Cursor, Highlights, Viewport};
    use diffz_core::{
        anchor::ViewportAnchor,
        domain::{Side, Snapshot, SourcePoint},
        patch::parse_patch,
    };
    use std::sync::Arc;

    fn viewport_with_hunks() -> Viewport {
        let snapshot = Arc::new(
            Snapshot::new(
                "test".into(),
                parse_patch(
                    b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n@@ -5,1 +5,1 @@\n-old2\n+new2\n",
                    Default::default(),
                )
                .unwrap(),
                None,
                vec![],
            ),
        );
        let file = snapshot.patch.files[0].id.clone();
        Viewport::new(snapshot, file, false, false, 14., "Menlo".into(), None)
    }

    #[test]
    fn folds_preserve_source_coordinates_and_reveal_hidden_search_targets() {
        let mut v = viewport_with_hunks();
        for split in [true, false] {
            v.configure(split, true, 14.);
            let initial = v.rows.len();
            v.set_folds(false, &[0]);
            assert!(v.rows.len() < initial);
            assert!(v.rows.position(Side::Right, 1).is_none());
            assert!(v.rows.position(Side::Right, 5).is_some());
            assert_eq!(v.rows.headers().len(), 2);
            v.set_folds(true, &[]);
            assert_eq!(v.rows.len(), 1);
            let point = SourcePoint {
                snapshot: v.snapshot.id.clone(),
                file: v.file.clone(),
                side: Side::Right,
                line: 1,
                byte_column: 0,
            };
            v.reveal_range(point, 1);
            assert_eq!(v.rows.len(), initial);
            assert!(v.rows.position(Side::Right, 1).is_some());
        }
    }

    #[test]
    fn provisional_colors_are_for_paint_only_and_share_the_budget() {
        use diffz_core::syntax::{Span, Token};
        let mut v = viewport_with_hunks();
        let data = [(
            (Side::Right, 1),
            vec![Span {
                bytes: 0..2,
                token: Token::Keyword,
            }],
        )]
        .into();
        let token = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let early = v.begin_highlight(token.clone());
        assert_eq!(
            v.prediction_budget() + super::PREVIEW_LIMIT,
            super::TOKEN_LIMIT
        );
        early.preview(&data);
        assert_eq!(v.paint_colors().line(Side::Right, 1).count(), 1);
        assert_eq!(v.decorations.line(Side::Right, 1).count(), 0);
        assert!(!v.install_highlight());
        token.store(1, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(v.paint_colors().line(Side::Right, 1).count(), 0);
        let current = v.begin_highlight(Default::default());
        early.publish(data.clone());
        assert!(!v.install_highlight());
        current.preview(&data);
        current.publish(Default::default());
        assert!(v.install_highlight());
        assert_eq!(v.paint_colors().line(Side::Right, 1).count(), 0);
        assert_eq!(v.prediction_budget(), super::TOKEN_LIMIT);
    }

    #[test]
    fn highlighting_is_installed_once_whether_early_or_late() {
        let mut v = viewport_with_hunks();
        let job = v.begin_highlight(Default::default());
        assert!(!v.install_highlight());
        job.publish([((Side::Right, 1), vec![])].into());
        assert!(v.install_highlight());
        assert!(
            matches!(&*v.decorations, Highlights::Full(data) if data.contains_key(&(Side::Right, 1)))
        );
        assert!(!v.install_highlight());
        v.begin_highlight(Default::default())
            .publish(Default::default());
        assert!(v.install_highlight());
        assert!(matches!(&*v.decorations, Highlights::Full(data) if data.is_empty()));
        assert!(!v.install_highlight());
    }

    #[test]
    fn cancelled_and_superseded_jobs_cannot_install_colors() {
        let mut v = viewport_with_hunks();
        let stale = v.begin_highlight(Default::default());
        let cancel = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let current = v.begin_highlight(cancel.clone());
        stale.publish([((Side::Left, 1), vec![])].into());
        assert!(!v.install_highlight());
        current.publish([((Side::Right, 1), vec![])].into());
        cancel.store(1, std::sync::atomic::Ordering::Relaxed);
        assert!(!v.install_highlight());
        assert!(matches!(&*v.decorations, Highlights::Full(data) if data.is_empty()));
    }

    #[test]
    fn reset_jumps_to_first_hunk_and_discards_stale_anchor_state() {
        let mut v = viewport_with_hunks();
        let first = v.rows.headers()[0];
        let second = v.rows.headers()[1];
        v.cursor = Cursor {
            row: second,
            offset: 19.,
        };
        v.hunk_target = Some(second);
        v.anchor = Some(ViewportAnchor {
            point: SourcePoint {
                snapshot: v.snapshot.id.clone(),
                file: v.file.clone(),
                side: Side::Right,
                line: 5,
                byte_column: 0,
            },
            viewport_y: 42.,
            horizontal: 77.,
        });
        v.pending_anchor = true;
        v.pending_scroll = 123.;

        v.jump_first_hunk();

        assert_eq!(v.cursor.row, first);
        assert_eq!(v.cursor.offset, 0.);
        assert_eq!(v.hunk_target, Some(first));
        assert!(v.anchor.is_none());
        assert!(!v.pending_anchor);
        assert_eq!(v.pending_scroll, 0.);
    }

    #[test]
    fn reset_falls_back_to_the_top_when_no_hunk_exists() {
        let mut v = viewport_with_hunks();
        v.rows = Default::default();
        v.cursor = Cursor {
            row: 12,
            offset: 9.,
        };
        v.hunk_target = Some(12);
        v.anchor = Some(ViewportAnchor {
            point: SourcePoint {
                snapshot: v.snapshot.id.clone(),
                file: v.file.clone(),
                side: Side::Right,
                line: 1,
                byte_column: 0,
            },
            viewport_y: 42.,
            horizontal: 77.,
        });
        v.pending_anchor = true;
        v.pending_scroll = 123.;

        v.jump_first_hunk();

        assert_eq!(v.cursor.row, 0);
        assert_eq!(v.cursor.offset, 0.);
        assert!(v.hunk_target.is_none());
        assert!(v.anchor.is_none());
        assert!(!v.pending_anchor);
        assert_eq!(v.pending_scroll, 0.);
    }
}

#[cfg(test)]
mod thumb_tests {
    use super::vertical_thumb;
    #[test]
    fn the_thumb_shrinks_with_the_content_and_travels_the_whole_track() {
        assert_eq!(vertical_thumb(600., 1_200., 0.), (0., 300.));
        assert_eq!(vertical_thumb(600., 1_200., 600.), (300., 300.));
        assert_eq!(vertical_thumb(600., 1_200., 300.), (150., 300.));
    }

    #[test]
    fn content_that_fits_parks_a_full_height_thumb_at_the_top() {
        assert_eq!(vertical_thumb(600., 200., 0.), (0., 600.));
        assert_eq!(vertical_thumb(600., 600., 900.), (0., 600.));
    }

    #[test]
    fn a_very_long_file_keeps_a_grabbable_thumb() {
        let (top, height) = vertical_thumb(600., 1_000_000., 1_000_000.);
        assert_eq!(height, 24.);
        assert_eq!(top, 576.);
    }
}

#[cfg(test)]
mod short_scroll_tests {
    use super::Cursor;
    #[test]
    fn fractional_scroll_on_first_row_is_clamped_when_file_fits() {
        for offset in [0.5, 2., 8., 18.] {
            let cursor = Cursor { row: 0, offset };
            assert!(cursor.needs_bottom_fill(180. - offset, 600.));
        }
        assert!(!Cursor::default().needs_bottom_fill(180., 600.));
        assert!(!Cursor { row: 0, offset: 8. }.needs_bottom_fill(800., 600.));
    }
}

#[cfg(test)]
mod context_tests {
    use super::{ContextRequest, Viewport};
    use diffz_core::{domain::Snapshot, patch::parse_patch};
    use std::sync::Arc;
    fn viewport(patch: &[u8]) -> Viewport {
        let snapshot = Arc::new(Snapshot::new(
            "test".into(),
            parse_patch(patch, Default::default()).unwrap(),
            None,
            vec![],
        ));
        let file = snapshot.patch.files[0].id.clone();
        Viewport::new(snapshot, file, false, false, 14., "Menlo".into(), None)
    }
    // Isolated context-control CPU cost, excluding native layout and rendering.
    // Run with: cargo test -p diffz-ui --release --lib benchmark_context_controls -- --ignored --nocapture
    #[test]
    #[ignore]
    fn benchmark_context_controls() {
        use std::{hint::black_box, time::Instant};
        let mut patch = String::from(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,100000 +1,100000 @@\n",
        );
        patch.push_str(&" context\n".repeat(100000));
        patch.push_str("@@ -110000,1 +110000,1 @@\n-old\n+new\n");
        let v = viewport(patch.as_bytes());
        let started = Instant::now();
        let iterations = 1000;
        for _ in 0..iterations {
            black_box(v.context_labels(black_box(100001)));
        }
        println!(
            "context_controls_benchmark rows={} iterations={iterations} ns_per_lookup={:.0}",
            v.rows.len(),
            started.elapsed().as_nanos() as f64 / iterations as f64
        );
    }

    #[test]
    fn context_controls_follow_hunk_rows_after_split_and_expansion() {
        let mut v = viewport(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -20,1 +20,1 @@\n-old\n+new\n@@ -35,1 +35,1 @@\n-old2\n+new2\n");
        for split in [false, true, false] {
            v.configure(split, false, 14.0);
            v.insert_context(0, true, 17, 17, vec!["context".into(); 3]);
            let second = v.rows.headers()[1];
            assert!(matches!(
                v.rows.get(&v.snapshot, second),
                Some(diffz_core::presentation::DisplayRow::Hunk {
                    source_line: 35,
                    ..
                })
            ));
            assert_eq!(
                v.plan_for_row(second, ContextRequest::Above),
                Some((1, 25, 25, 10))
            );
            assert_eq!(
                v.plan_for_row(second + 1, ContextRequest::All),
                Some((1, 21, 21, 14))
            );
            v.hunk_target = Some(second);
            assert_eq!(v.next_hunk(false), Some((1, 2)));
            assert_eq!(v.next_hunk(true), Some((2, 2)));
        }
    }

    #[test]
    fn revealing_a_source_keeps_geometry_cached_until_resize() {
        use super::MeasuredRow;
        use diffz_core::domain::{Side, SourcePoint};
        let mut v = viewport(
            b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n",
        );
        v.width = 800.0;
        v.dirty = false;
        let measured = Arc::new(MeasuredRow {
            cells: vec![],
            label: Some("measured".into()),
            height: 60.0,
            unified: true,
            old_number: None,
            band: 0.0,
        });
        v.cache.insert(0, measured.clone());
        v.cache_bytes = measured.estimated_bytes();
        v.height_index.update(0, 60.0).unwrap();
        v.max_horizontal = 123.0;
        v.reveal(SourcePoint {
            snapshot: v.snapshot.id.clone(),
            file: v.file.clone(),
            side: Side::Right,
            line: 1,
            byte_column: 0,
        });
        assert!(!v.prepare_geometry(800.0));
        assert!(Arc::ptr_eq(v.cache.get(&0).unwrap(), &measured));
        assert_eq!(v.cache_bytes, measured.estimated_bytes());
        assert_eq!(v.height_index.prefix(1), 60.0);
        assert_eq!(v.max_horizontal, 123.0);
        assert!(v.prepare_geometry(801.0));
        assert!(v.cache.is_empty());
        assert_eq!(v.cache_bytes, 0);
        assert_eq!(v.max_horizontal, 0.0);
    }

    #[test]
    fn controls_are_line_aware() {
        // An additions-only file hides no context above or below.
        let v = viewport(
            b"diff --git a/a.rs b/a.rs\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,3 @@\n+a\n+b\n+c\n",
        );
        assert!(v.context_labels(0).is_empty());
        // At the file start, the upper gap is empty and the lower gap may be unknown.
        let v = viewport(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n ctx\n");
        assert_eq!(v.context_plan(ContextRequest::Above), None);
        assert_eq!(v.context_plan(ContextRequest::All), None);
        assert_eq!(v.context_plan(ContextRequest::Below), Some((0, 3, 3, 10)));
        assert_eq!(
            v.context_labels(0),
            vec![(ContextRequest::Below, "↓ Show 10 below".to_owned())]
        );
        // Short gaps display their count and do not need a separate "all" action.
        let v = viewport(
            b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -4,1 +4,1 @@\n-old\n+new\n",
        );
        assert_eq!(v.context_plan(ContextRequest::Above), Some((0, 1, 1, 3)));
        assert_eq!(v.context_plan(ContextRequest::All), None);
    }
    #[test]
    fn show_all_fills_the_gap_above() {
        let mut v = viewport(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -20,1 +20,1 @@\n-old\n+new\n@@ -35,1 +35,1 @@\n-old2\n+new2\n");
        assert_eq!(v.context_plan(ContextRequest::All), Some((0, 1, 1, 19)));
        let labels: Vec<_> = v.context_labels(0).into_iter().map(|(r, _)| r).collect();
        assert_eq!(
            labels,
            vec![
                ContextRequest::Above,
                ContextRequest::All,
                ContextRequest::Below
            ]
        );
        v.insert_context(
            0,
            true,
            1,
            1,
            (1..20).map(|i| format!("line {i}")).collect(),
        );
        assert_eq!(v.context_plan(ContextRequest::Above), None);
        assert_eq!(v.context_plan(ContextRequest::All), None);
        let second_header = v.rows.headers()[1];
        v.hunk_target = Some(second_header);
        assert_eq!(v.context_plan(ContextRequest::All), Some((1, 21, 21, 14)));
        assert_eq!(v.context_plan(ContextRequest::Above), Some((1, 25, 25, 10)));
    }
    #[test]
    fn expansion_preserves_coordinates_and_stops_at_neighbor() {
        let mut v = viewport(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -20,1 +20,1 @@\n-old\n+new\n@@ -35,1 +35,1 @@\n-old2\n+new2\n");
        assert_eq!(v.context_plan(ContextRequest::Above), Some((0, 10, 10, 10)));
        v.insert_context(
            0,
            true,
            10,
            10,
            (10..20).map(|i| format!("line {i}")).collect(),
        );
        assert_eq!(v.context_plan(ContextRequest::Above), Some((0, 1, 1, 9)));
        assert_eq!(v.context_plan(ContextRequest::Below), Some((0, 21, 21, 10)));
        v.insert_context(
            0,
            false,
            21,
            21,
            (21..31).map(|i| format!("line {i}")).collect(),
        );
        assert_eq!(v.context_plan(ContextRequest::Below), Some((0, 31, 31, 4)));
        v.insert_context(
            0,
            false,
            31,
            31,
            (31..35).map(|i| format!("line {i}")).collect(),
        );
        assert_eq!(v.context_plan(ContextRequest::Below), None);
        assert!(
            v.snapshot.patch.files[0]
                .line(diffz_core::domain::Side::Right, 10)
                .is_none()
        );
        v.configure(true, false, 14.);
        assert!(v.expanded.is_empty());
    }
}

#[cfg(test)]
mod fold_tests {
    use super::{Reason, Viewport};
    use diffz_core::{
        domain::{Side, Snapshot, SourcePoint},
        patch::parse_patch,
        presentation,
    };
    use std::sync::Arc;

    const PATCH: &[u8] = b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@ first\n-old\n+new\n ctx\n@@ -10,2 +10,2 @@ second\n-old2\n+new2\n ctx2\n";

    fn viewport(split: bool) -> Viewport {
        let snapshot = Arc::new(Snapshot::new(
            "fold".into(),
            parse_patch(PATCH, Default::default()).unwrap(),
            None,
            vec![],
        ));
        let file = snapshot.patch.files[0].id.clone();
        Viewport::new(snapshot, file, split, false, 14., "Menlo".into(), None)
    }

    fn point(v: &Viewport, side: Side, line: u32) -> SourcePoint {
        SourcePoint {
            snapshot: v.snapshot.id.clone(),
            file: v.file.clone(),
            side,
            line,
            byte_column: 0,
        }
    }

    fn hunk_label(v: &Viewport, index: usize) -> String {
        match v.rows.get(&v.snapshot, index).unwrap() {
            presentation::DisplayRow::Hunk { label, .. } => label,
            other => panic!("expected hunk header, got {other:?}"),
        }
    }

    #[test]
    fn two_folded_hunks_keep_coordinates_and_suffix() {
        for split in [false, true] {
            let mut v = viewport(split);
            let full = v.rows.len();
            assert_eq!(full, if split { 6 } else { 8 });
            v.set_folds(false, &[0, 1]);
            assert_eq!(v.rows.len(), 2);
            assert_eq!(v.rows.headers(), [0, 1]);
            let first = hunk_label(&v, 0);
            let second = hunk_label(&v, 1);
            assert!(first.starts_with("@@ -1,2 +1,2 @@ first"));
            assert!(first.ends_with(" · Whitespace only · Folded"));
            assert!(second.starts_with("@@ -10,2 +10,2 @@ second"));
            assert!(second.ends_with(" · Whitespace only · Folded"));
            assert!(v.rows.get(&v.snapshot, 2).is_none());
            assert_eq!(v.rows.position(Side::Left, 1), None);
            assert_eq!(v.rows.position(Side::Right, 10), None);

            v.set_folds(false, &[0]);
            assert!(hunk_label(&v, 0).ends_with(" · Whitespace only · Folded"));
            assert!(!hunk_label(&v, 1).contains("Whitespace only"));
            let (row, painted) = v.rows.position(Side::Left, 10).unwrap();
            assert_eq!(row, 2);
            assert_eq!(painted, Side::Left);
            assert_eq!(v.rows.number(Side::Left, row), Some(10));
            assert_eq!(v.rows.text(&v.snapshot, Side::Left, 10), Some("old2"));
            assert_eq!(v.rows.len(), full - if split { 2 } else { 3 });
        }
    }

    #[test]
    fn reveal_range_clears_folds_and_does_not_reapply() {
        for (whole, hunks) in [(true, &[][..]), (false, &[0, 1][..])] {
            let mut v = viewport(false);
            v.set_folds(whole, hunks);
            assert!(v.rows.len() < 8);
            if whole {
                assert_eq!(v.rows.len(), 1);
                assert_eq!(
                    v.rows.get(&v.snapshot, 0),
                    Some(presentation::DisplayRow::Notice(
                        "Folded file · +2 −2 · Show Lines".into()
                    ))
                );
            }
            let hidden = point(&v, Side::Left, 10);
            v.reveal_range(hidden.clone(), 4);
            assert_eq!(v.rows.len(), 8);
            assert_eq!(v.rows.headers(), [0, 4]);
            assert!(!v.rows.is_whole());
            assert_eq!(v.rows.position(Side::Left, 10), Some((5, Side::Left)));
            assert!(!hunk_label(&v, 0).contains("Whitespace only"));
            assert!(!hunk_label(&v, 4).contains("Whitespace only"));
            assert_eq!(v.anchor.as_ref().map(|a| &a.point), Some(&hidden));
            // Layout changes after a reveal never bring the folds back.
            v.configure(true, true, 16.0);
            assert_eq!(v.rows.len(), 6);
            assert_eq!(v.rows.headers(), [0, 3]);
            assert!(!hunk_label(&v, 0).contains("Whitespace only"));
            v.configure(false, false, 14.0);
            assert_eq!(v.rows.len(), 8);
            assert_eq!(v.rows.headers(), [0, 4]);
            assert!(!hunk_label(&v, 0).contains("Whitespace only"));
        }
    }

    #[test]
    fn folded_file_notice_names_reason_counts_and_reports_target() {
        let snapshot = Arc::new(Snapshot::new(
            "fold".into(),
            parse_patch(
                b"diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-old\n+new\n",
                Default::default(),
            )
            .unwrap(),
            None,
            vec![],
        ));
        let file = snapshot.patch.files[0].id.clone();
        let mut v = Viewport::new(snapshot, file, false, false, 14., "Menlo".into(), None);
        v.set_folds(true, &[]);
        v.set_fold_info(Some(Reason::Lockfile), &[]);
        assert_eq!(
            v.rows.get(&v.snapshot, 0),
            Some(presentation::DisplayRow::Notice(
                "Lockfile · +1 −1 · Show Lines".into()
            ))
        );
        assert_eq!(v.fold_target(), Some(None));
        v.reveal(point(&v, Side::Right, 1));
        assert_eq!(v.rows.len(), 3);
        assert!(v.take_folds_cleared());
        assert!(!v.take_folds_cleared());
    }

    #[test]
    fn re_wrapped_hunk_is_labelled_through_fold_info() {
        let mut v = viewport(false);
        v.set_fold_info(None, &[(0, Reason::Rewrapped)]);
        assert!(hunk_label(&v, 0).ends_with(" · Re-wrapped"));
    }

    #[test]
    fn without_folds_rows_are_unchanged() {
        for split in [false, true] {
            let mut v = viewport(split);
            let expected = presentation::rows(&v.snapshot.patch.files[0], split);
            v.dirty = false;
            v.set_folds(false, &[]);
            assert!(!v.dirty);
            assert_eq!(v.rows.len(), expected.len());
            let headers: &[usize] = if split { &[0, 3] } else { &[0, 4] };
            assert_eq!(v.rows.headers(), headers);
            for (i, row) in expected.iter().enumerate() {
                assert_eq!(&v.rows.get(&v.snapshot, i).unwrap(), row);
            }
            assert!(
                !expected
                    .iter()
                    .any(|row| matches!(row, presentation::DisplayRow::Notice(_)))
            );
            for &h in v.rows.headers() {
                if let presentation::DisplayRow::Hunk { label, .. } =
                    v.rows.get(&v.snapshot, h).unwrap()
                {
                    assert!(!label.contains("Whitespace only"));
                }
            }
        }
    }

    #[test]
    fn folds_survive_expansion_split_and_wrap() {
        let mut v = viewport(false);
        v.insert_context(1, true, 9, 9, vec!["hidden".into()]);
        assert_eq!(v.rows.len(), 9);
        assert!(v.expanded.contains_key(&1));
        v.set_folds(false, &[0]);
        assert_eq!(v.rows.len(), 6);
        assert_eq!(v.rows.headers(), [0, 1]);
        assert!(hunk_label(&v, 0).ends_with(" · Whitespace only · Folded"));
        assert!(!hunk_label(&v, 1).contains("Whitespace only"));
        assert_eq!(v.rows.position(Side::Right, 9), Some((2, Side::Right)));
        v.configure(true, true, 18.0);
        // Switching layouts drops expanded context but keeps the hunk fold.
        assert!(v.expanded.is_empty());
        assert_eq!(v.rows.len(), 4);
        assert_eq!(v.rows.headers(), [0, 1]);
        assert!(hunk_label(&v, 0).ends_with(" · Whitespace only · Folded"));
        assert_eq!(v.rows.position(Side::Left, 10), Some((2, Side::Left)));

        let mut whole = viewport(false);
        whole.insert_context(1, true, 9, 9, vec!["hidden".into()]);
        let with_context = whole.rows.len();
        whole.set_folds(true, &[]);
        assert_eq!(whole.rows.len(), 1);
        assert_eq!(
            whole.rows.get(&whole.snapshot, 0),
            Some(presentation::DisplayRow::Notice(
                "Folded file · +2 −2 · Show Lines".into()
            ))
        );
        assert!(whole.rows.headers().is_empty());
        assert!(whole.expanded.is_empty());
        whole.set_folds(false, &[]);
        assert_eq!(whole.rows.len(), with_context);
        assert!(whole.expanded.contains_key(&1));
    }
}

#[cfg(test)]
mod reveal_horizontal_tests {
    use super::reveal_horizontal;
    #[test]
    fn match_already_visible_keeps_scroll() {
        assert_eq!(reveal_horizontal(0.0, 100.0, 140.0, 800.0), 0.0);
        assert_eq!(reveal_horizontal(300.0, 400.0, 440.0, 800.0), 300.0);
    }
    #[test]
    fn match_past_right_edge_scrolls_right_with_margin() {
        assert_eq!(
            reveal_horizontal(0.0, 2000.0, 2050.0, 800.0),
            2050.0 + 24.0 - 800.0
        );
    }
    #[test]
    fn match_before_left_edge_scrolls_left_with_margin() {
        assert_eq!(reveal_horizontal(1500.0, 100.0, 140.0, 800.0), 76.0);
        assert_eq!(reveal_horizontal(1500.0, 10.0, 40.0, 800.0), 0.0);
    }
    #[test]
    fn match_wider_than_window_shows_its_start() {
        assert_eq!(reveal_horizontal(0.0, 1000.0, 3000.0, 800.0), 976.0);
    }
}
