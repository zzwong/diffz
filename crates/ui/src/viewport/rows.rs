//! A line has the same ordinal on its side in both layouts. Each block
//! records occupied positions and how many lines precede it. This costs
//! 24 bytes per 64 positions, even when every line changes direction.
use super::*;
use diffz_core::{
    lens::noise::Reason,
    patch::{FileChange, PatchRow, PatchRows},
};

#[derive(Default, Clone)]
struct Block {
    bits: [u64; 2],
    before: [u32; 2],
}

#[derive(Default)]
struct Layout {
    blocks: Vec<Block>,
    headers: Vec<usize>,
    len: usize,
}

impl Layout {
    fn put(&mut self, row: usize, kind: RowKind) {
        self.len = self.len.max(row + 1);
        if row / 64 >= self.blocks.len() {
            self.blocks.resize(row / 64 + 1, Block::default());
        }
        let bits = &mut self.blocks[row / 64].bits;
        let bit = 1 << (row % 64);
        if kind != RowKind::Added {
            bits[Side::Left as usize] |= bit;
        }
        if kind != RowKind::Removed {
            bits[Side::Right as usize] |= bit;
        }
    }

    fn finish(&mut self) {
        let mut before = [0, 0];
        for block in &mut self.blocks {
            block.before = before;
            for (total, bits) in before.iter_mut().zip(block.bits) {
                *total += bits.count_ones();
            }
        }
        self.blocks.shrink_to_fit();
    }

    fn ordinal(&self, side: Side, row: usize) -> Option<u32> {
        let block = self.blocks.get(row / 64)?;
        let bits = block.bits[side as usize];
        let bit = 1 << (row % 64);
        (bits & bit != 0).then(|| block.before[side as usize] + (bits & (bit - 1)).count_ones())
    }

    fn position(&self, side: Side, ordinal: u32) -> Option<usize> {
        let s = side as usize;
        let i = self
            .blocks
            .partition_point(|b| b.before[s] <= ordinal)
            .checked_sub(1)?;
        let block = &self.blocks[i];
        let mut bits = block.bits[s];
        // Select within a single word, including on CPUs without BMI2.
        for _ in block.before[s]..ordinal {
            bits &= bits.wrapping_sub(1);
        }
        (bits != 0).then(|| i * 64 + bits.trailing_zeros() as usize)
    }
}

// A hunk contributes one consecutive range per nonempty side. Gaps
// between hunks are absent from the ordinal space.
struct Span {
    hunk: usize,
    first: u32,
    count: u32,
    ordinal: u32,
}

impl Span {
    fn last(&self) -> u32 {
        self.first + (self.count - 1)
    }
}

type Extra = HashMap<(usize, bool), PatchRows>;

#[derive(Default)]
pub(crate) struct RowIndex {
    unified: Layout,
    split: Layout,
    sides: [Vec<Span>; 2],
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) syntax_bytes: usize,
    pub(crate) highlight: Vec<[bool; 2]>,
    pub(crate) has_highlight: bool,
}

impl RowIndex {
    pub(crate) fn new(file: &FileChange) -> Self {
        Self::build(file, &Extra::new())
    }

    fn build(file: &FileChange, extra: &Extra) -> Self {
        let mut index = Self::default();
        if file.hunks.is_empty() {
            return index;
        }
        index.unified.headers.reserve_exact(file.hunks.len());
        index.split.headers.reserve_exact(file.hunks.len());
        index.highlight.reserve_exact(file.hunks.len());
        let notice = usize::from(file.old_mode != file.new_mode);
        index.unified.len = notice;
        index.split.len = notice;
        let mut totals = [0u32; 2];
        for (h, hunk) in file.hunks.iter().enumerate() {
            for layout in [&mut index.unified, &mut index.split] {
                layout.headers.push(layout.len);
                layout.len += 1;
            }
            let before = totals;
            let mut bytes = [0usize; 2];
            let mut first = [None, None];
            let edge = |above| extra.get(&(h, above)).into_iter().flat_map(PatchRows::iter);
            let mut overlap = 0;
            let mut previous = RowKind::Context;
            for row in edge(true).chain(hunk.rows.iter()).chain(edge(false)) {
                for (s, n) in [row.old_line(), row.new_line()].into_iter().enumerate() {
                    if let Some(line) = n {
                        first[s].get_or_insert(line);
                        totals[s] += 1;
                        bytes[s] += row.text().len() + 1;
                    }
                }
                index.unified.put(index.unified.len, row.kind);
                let mut at = index.split.len;
                match row.kind {
                    RowKind::Removed => {
                        index.removed += 1;
                        if previous != RowKind::Removed {
                            overlap = 0;
                        }
                        overlap += 1;
                    }
                    RowKind::Added => {
                        index.added += 1;
                        // Fill the preceding removals from the top.
                        at -= overlap;
                        overlap = overlap.saturating_sub(1);
                    }
                    RowKind::Context => {
                        overlap = 0;
                    }
                }
                index.split.put(at, row.kind);
                previous = row.kind;
            }
            // Prediction charges a newline per line. Highlighting joins
            // lines, so the last newline on each side costs nothing.
            index.syntax_bytes += bytes.iter().sum::<usize>();
            let eligible =
                bytes.map(|n| (1..=diffz_core::registry::HIGHLIGHT_LIMIT + 1).contains(&n));
            index.has_highlight |= eligible.contains(&true);
            index.highlight.push(eligible);
            for (s, start) in first.into_iter().enumerate() {
                if let Some(first) = start {
                    index.sides[s].push(Span {
                        hunk: h,
                        first,
                        ordinal: before[s],
                        count: totals[s] - before[s],
                    });
                }
            }
        }
        for ranges in &mut index.sides {
            ranges.shrink_to_fit();
        }
        index.unified.finish();
        index.split.finish();
        index
    }
}

struct FoldSkip {
    original_start: usize,
    original_end: usize,
    visible_start: usize,
    hidden_after: usize,
}

#[derive(Default)]
struct FoldView {
    active: bool,
    whole: bool,
    len: usize,
    headers: Vec<usize>,
    skips: Vec<FoldSkip>,
}

#[derive(Default)]
struct Folds {
    whole: bool,
    hunks: Vec<usize>,
    view: FoldView,
}

#[derive(Default)]
pub struct SourceRows {
    file: Option<usize>,
    pub(super) split: bool,
    base: Arc<RowIndex>,
    expanded: Option<Box<RowIndex>>,
    extra: Extra,
    folds: Folds,
    whole_reason: Option<Reason>,
    hunk_reasons: HashMap<usize, Reason>,
}

fn reason_label(reason: Reason) -> &'static str {
    match reason {
        Reason::Lockfile => "Lockfile",
        Reason::Generated => "Generated",
        Reason::Whitespace => "Whitespace only",
        Reason::Rewrapped => "Re-wrapped",
    }
}

impl SourceRows {
    pub(crate) fn indexed(file: usize, base: Arc<RowIndex>, split: bool) -> Self {
        Self {
            file: Some(file),
            base,
            split,
            expanded: None,
            extra: Extra::new(),
            folds: Folds::default(),
            whole_reason: None,
            hunk_reasons: HashMap::new(),
        }
    }

    pub(super) fn new(snapshot: &Snapshot, id: &FileId, split: bool) -> Self {
        let Some(i) = snapshot.patch.files.iter().position(|f| &f.id == id) else {
            return Self {
                split,
                ..Self::default()
            };
        };
        Self::indexed(i, Arc::new(RowIndex::new(&snapshot.patch.files[i])), split)
    }

    fn index(&self) -> &RowIndex {
        self.expanded.as_deref().unwrap_or(&self.base)
    }

    fn layout(&self) -> &Layout {
        if self.split {
            &self.index().split
        } else {
            &self.index().unified
        }
    }

    pub fn len(&self) -> usize {
        if self.folds.view.active {
            self.folds.view.len
        } else {
            self.layout().len
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub(super) fn headers(&self) -> &[usize] {
        if self.folds.view.active {
            &self.folds.view.headers
        } else {
            &self.layout().headers
        }
    }

    pub(super) fn is_whole(&self) -> bool {
        self.folds.whole
    }

    pub(super) fn set_fold_info(
        &mut self,
        whole: Option<Reason>,
        hunks: &[(usize, Reason)],
    ) -> bool {
        let next: HashMap<usize, Reason> = hunks.iter().copied().collect();
        if self.whole_reason == whole && self.hunk_reasons == next {
            return false;
        }
        self.whole_reason = whole;
        self.hunk_reasons = next;
        true
    }

    pub(super) fn folded_hunk_at(&self, row: usize) -> Option<usize> {
        if self.folds.whole {
            return None;
        }
        let h = self.headers().binary_search(&row).ok()?;
        self.hunk_folded(h).then_some(h)
    }

    pub(super) fn set_folds(&mut self, whole: bool, hunks: &[usize]) -> bool {
        let count = self.layout().headers.len();
        let mut next: Vec<usize> = if whole {
            Vec::new()
        } else {
            hunks.iter().copied().filter(|&h| h < count).collect()
        };
        next.sort_unstable();
        next.dedup();
        if self.folds.whole == whole && self.folds.hunks == next {
            return false;
        }
        self.folds.whole = whole;
        self.folds.hunks = next;
        self.rebuild_folds();
        true
    }

    pub(super) fn set_split(&mut self, split: bool) {
        if self.split != split {
            self.split = split;
            self.rebuild_folds();
        }
    }

    fn hunk_folded(&self, h: usize) -> bool {
        self.folds.whole || self.folds.hunks.binary_search(&h).is_ok()
    }

    fn rebuild_folds(&mut self) {
        let view = if self.folds.whole {
            FoldView {
                active: true,
                whole: true,
                len: 1,
                headers: Vec::new(),
                skips: Vec::new(),
            }
        } else if self.folds.hunks.is_empty() || self.layout().headers.is_empty() {
            FoldView::default()
        } else {
            let layout = self.layout();
            let len = layout.len;
            let headers = &layout.headers;
            let mut visible_headers = Vec::with_capacity(headers.len());
            let mut skips = Vec::with_capacity(self.folds.hunks.len());
            let mut removed = 0usize;
            for (h, &orig) in headers.iter().enumerate() {
                visible_headers.push(orig - removed);
                if self.folds.hunks.binary_search(&h).is_ok() {
                    let next = headers.get(h + 1).copied().unwrap_or(len);
                    let start = orig + 1;
                    if next > start {
                        let hidden = next - start;
                        let before = removed;
                        removed += hidden;
                        skips.push(FoldSkip {
                            original_start: start,
                            original_end: next,
                            visible_start: start - before,
                            hidden_after: removed,
                        });
                    }
                }
            }
            FoldView {
                active: true,
                whole: false,
                len: len - removed,
                headers: visible_headers,
                skips,
            }
        };
        self.folds.view = view;
    }

    fn to_original(&self, index: usize) -> Option<usize> {
        let view = &self.folds.view;
        if view.whole {
            return None;
        }
        if !view.active {
            return Some(index);
        }
        if index >= view.len {
            return None;
        }
        let after = view
            .skips
            .partition_point(|skip| skip.visible_start <= index);
        let hidden = if after == 0 {
            0
        } else {
            view.skips[after - 1].hidden_after
        };
        Some(index + hidden)
    }

    fn to_visible(&self, row: usize) -> Option<usize> {
        let view = &self.folds.view;
        if view.whole {
            return None;
        }
        if !view.active {
            return Some(row);
        }
        let before = view.skips.partition_point(|skip| skip.original_end <= row);
        if let Some(skip) = view.skips.get(before)
            && row >= skip.original_start
        {
            return None;
        }
        let hidden = if before == 0 {
            0
        } else {
            view.skips[before - 1].hidden_after
        };
        Some(row - hidden)
    }

    fn file<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a FileChange> {
        snapshot.patch.files.get(self.file?)
    }

    pub(super) fn digits(&self) -> usize {
        self.index()
            .sides
            .iter()
            .filter_map(|s| s.last())
            .map(Span::last)
            .max()
            .unwrap_or(1)
            .to_string()
            .len()
            .max(3)
    }

    pub(super) fn insert(
        &mut self,
        snapshot: &Snapshot,
        h: usize,
        above: bool,
        lines: Vec<PatchRow>,
    ) {
        let extra = self.extra.entry((h, above)).or_default();
        let at = if above { 0 } else { extra.len() };
        extra.make_mut().splice(at..at, lines);
        self.expanded = self
            .file(snapshot)
            .map(|f| Box::new(RowIndex::build(f, &self.extra)));
        self.rebuild_folds();
    }

    pub(super) fn clear_context(&mut self) {
        self.extra.clear();
        self.expanded = None;
        self.rebuild_folds();
    }

    fn number_at(&self, side: Side, index: usize) -> Option<u32> {
        let n = self.layout().ordinal(side, index)?;
        let spans = &self.index().sides[side as usize];
        let span = spans[..spans.partition_point(|s| s.ordinal <= n)].last()?;
        Some(span.first + (n - span.ordinal))
    }

    pub(super) fn number(&self, side: Side, index: usize) -> Option<u32> {
        let index = self.to_original(index)?;
        self.number_at(side, index)
    }

    pub(super) fn previous(&self, side: Side, line: u32) -> Option<u32> {
        if self.folds.whole {
            return None;
        }
        let spans = &self.index().sides[side as usize];
        spans[..spans.partition_point(|r| r.first <= line)]
            .iter()
            .rev()
            .find(|r| !self.hunk_folded(r.hunk))
            .map(|r| line.min(r.last()))
    }

    pub(super) fn next(&self, side: Side, line: u32) -> Option<u32> {
        if self.folds.whole {
            return None;
        }
        let spans = &self.index().sides[side as usize];
        let start = spans.partition_point(|r| r.last() < line);
        spans[start..]
            .iter()
            .find(|r| !self.hunk_folded(r.hunk))
            .map(|r| line.max(r.first))
    }

    pub(super) fn position(&self, side: Side, line: u32) -> Option<(usize, Side)> {
        if self.folds.whole {
            return None;
        }
        let spans = &self.index().sides[side as usize];
        let r = spans[..spans.partition_point(|r| r.first <= line)].last()?;
        if line > r.last() || self.hunk_folded(r.hunk) {
            return None;
        }
        let row = self.layout().position(side, r.ordinal + (line - r.first))?;
        let visible = self.to_visible(row)?;
        let painted = if !self.split && self.number_at(Side::Right, row).is_some() {
            Side::Right
        } else {
            side
        };
        Some((visible, painted))
    }

    pub(super) fn source<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        side: Side,
        index: usize,
    ) -> Option<(&'a PatchRows, usize)> {
        let index = self.to_original(index)?;
        self.source_at(snapshot, side, index)
    }

    // Resolve a split cell through its ordinal to the underlying patch offset.
    fn source_at<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        side: Side,
        index: usize,
    ) -> Option<(&'a PatchRows, usize)> {
        let n = self.layout().ordinal(side, index)?;
        let unified = &self.index().unified;
        let row = if self.split {
            unified.position(side, n)?
        } else {
            index
        };
        let h = unified
            .headers
            .partition_point(|&at| at <= row)
            .checked_sub(1)?;
        let mut offset = row - unified.headers[h] - 1;
        if let Some(top) = self.extra.get(&(h, true)) {
            if offset < top.len() {
                return Some((top, offset));
            }
            offset -= top.len();
        }
        let rows = &self.file(snapshot)?.hunks.get(h)?.rows;
        if offset < rows.len() {
            return Some((rows, offset));
        }
        Some((self.extra.get(&(h, false))?, offset - rows.len()))
    }
    pub(super) fn text<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        side: Side,
        line: u32,
    ) -> Option<&'a str> {
        let (i, _) = self.position(side, line)?;
        let (rows, offset) = self.source(snapshot, side, i)?;
        Some(rows.get(offset)?.text())
    }

    pub(crate) fn get(&self, snapshot: &Snapshot, index: usize) -> Option<DisplayRow> {
        if self.folds.whole {
            return (index == 0 && self.file(snapshot).is_some()).then(|| {
                let reason = self.whole_reason.map_or("Folded file", reason_label);
                DisplayRow::Notice(format!(
                    "{reason} · +{} −{} · Show Lines",
                    self.index().added,
                    self.index().removed
                ))
            });
        }
        if index >= self.len() {
            return None;
        }
        let original = self.to_original(index)?;
        if let Ok(h) = self.layout().headers.binary_search(&original) {
            let mut row = presentation::hunk_header(&self.file(snapshot)?.hunks[h]);
            if self.hunk_folded(h)
                && let DisplayRow::Hunk { label, .. } = &mut row
            {
                let reason = self
                    .hunk_reasons
                    .get(&h)
                    .copied()
                    .map_or("Whitespace only", reason_label);
                label.push_str(" · ");
                label.push_str(reason);
                label.push_str(" · Folded");
            } else if self.hunk_reasons.get(&h) == Some(&Reason::Rewrapped)
                && let DisplayRow::Hunk { label, .. } = &mut row
            {
                label.push_str(" · Re-wrapped");
            }
            return Some(row);
        }
        if original == 0 {
            return presentation::mode_notice(self.file(snapshot)?);
        }
        let right_source = self.source_at(snapshot, Side::Right, original);
        let left_source = if self.split || right_source.is_none() {
            self.source_at(snapshot, Side::Left, original)
        } else {
            None
        };
        let mut right = right_source.and_then(|(r, i)| Cell::from(r.get(i)?, Side::Right));
        let mut left = left_source.and_then(|(r, i)| Cell::from(r.get(i)?, Side::Left));
        if let Some((rows, i)) = left_source.or(right_source)
            && let Some((old, new)) = presentation::word_pair_at(rows, i)
        {
            let (removed, added) = diffz_core::inline::word_diff(old.text(), new.text());
            if let Some(c) = &mut left {
                c.intra = removed;
            }
            if let Some(c) = &mut right {
                c.intra = added;
            }
        }
        Some(DisplayRow::Line {
            left,
            right,
            unified: !self.split,
            old_number: if self.split {
                None
            } else {
                self.number_at(Side::Left, original)
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Side, Snapshot, SourceRows, presentation};
    use diffz_core::patch::parse_patch;

    #[test]
    fn distant_jump_and_word_pair_crossing_page_boundary() {
        let body =
            "+added\n".repeat(1024) + &" same\n".repeat(1023) + "-let x = old;\n+let x = new;\n";
        let input = format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,1024 +1,2048 @@\n{body}");
        let patch = parse_patch(input.as_bytes(), Default::default()).unwrap();
        let snapshot = Snapshot::new("test".into(), patch, None, vec![]);
        let file = &snapshot.patch.files[0];
        for split in [true, false] {
            let source = SourceRows::new(&snapshot, &file.id, split);
            let expected = presentation::rows(file, split);
            let last = expected.len() - 1;
            assert!(!expected[last].cell(Side::Right).unwrap().intra.is_empty());
            for i in [last, 1, 1024, last - 1, 1025, last] {
                assert_eq!(source.get(&snapshot, i).unwrap(), expected[i]);
            }
        }
    }

    #[test]
    fn distant_cells_survive_empty_blocks_and_changes_in_direction() {
        let mut body = String::new();
        let (mut old, mut new) = (0, 0);
        for (minus, plus) in [(0, 190), (263, 1), (1, 263), (32, 32), (33, 33), (135, 0)]
            .into_iter()
            .chain(std::iter::repeat_n((1, 1), 160))
        {
            body.push_str(&"-let value = old;\n".repeat(minus));
            body.push_str(&"+let value = new;\n".repeat(plus));
            old += minus;
            new += plus;
        }
        let input =
            format!("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,{old} +1,{new} @@\n{body}");
        let patch = parse_patch(input.as_bytes(), Default::default()).unwrap();
        let snapshot = Snapshot::new("test".into(), patch, None, vec![]);
        let file = &snapshot.patch.files[0];
        let mut rows = SourceRows::new(&snapshot, &file.id, true);
        assert_eq!(std::mem::size_of::<super::Block>(), 24);
        for split in [true, false] {
            rows.split = split;
            let expected = presentation::rows(file, split);
            assert_eq!(rows.len(), expected.len());
            assert_eq!(rows.layout().blocks.len(), expected.len().div_ceil(64));
            for (i, row) in expected.iter().enumerate().rev() {
                assert_eq!(
                    &rows.get(&snapshot, i).unwrap(),
                    row,
                    "row {i}, split {split}"
                );
                for side in [Side::Left, Side::Right] {
                    if let Some(cell) = row.cell(side) {
                        assert_eq!(rows.number(side, i), Some(cell.number));
                        assert_eq!(rows.position(side, cell.number), Some((i, side)));
                    }
                }
            }
        }
    }

    #[test]
    fn syntax_budget_counts_separators_and_skips_only_ineligible_sides() {
        let patch = parse_patch(b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,2 @@\n x\n-old\n+new\n@@ -5,0 +5,1 @@\n+only\n", Default::default()).unwrap();
        let mut file = patch.files.into_iter().next().unwrap();
        let limit = diffz_core::registry::HIGHLIGHT_LIMIT;
        file.hunks[0].rows.make_mut()[1].set_text("a".repeat(limit - 2).into());
        file.hunks[0].rows.make_mut()[2].set_text("b".repeat(limit - 1).into());
        let rows = super::RowIndex::new(&file);
        assert_eq!(rows.highlight, [[true, false], [false, true]]);
        assert_eq!(rows.syntax_bytes, 2 * limit + 8);
        assert!(rows.has_highlight);
        file.hunks[0].rows.make_mut()[1].set_text("a".repeat(limit).into());
        file.hunks.truncate(1);
        assert!(!super::RowIndex::new(&file).has_highlight);
    }

    #[test]
    fn random_access_matches_both_eager_layouts_and_source_coordinates() {
        let mut input = String::from(
            "diff --git a/a b/a\nold mode 100644\nnew mode 100755\n--- a/a\n+++ b/a\n",
        );
        for (i, (a, b)) in [(1, 3), (3, 1), (0, 2), (2, 0), (2, 2), (32, 32), (33, 33)]
            .into_iter()
            .enumerate()
        {
            let start = 70_000 + i * 100;
            input.push_str(&format!(
                "@@ -{start},{} +{},{} @@ section\n before\n",
                a + 2,
                start + 10,
                b + 2
            ));
            for n in 0..a {
                input.push_str(&format!("-let café_{n} = old;\n"));
            }
            for n in 0..b {
                input.push_str(&format!("+let café_{n} = new;\n"));
            }
            input.push_str(" after\n");
        }
        let patch = parse_patch(input.as_bytes(), Default::default()).unwrap();
        let snapshot = Snapshot::new("test".into(), patch, None, vec![]);
        let file = &snapshot.patch.files[0];
        let mut rows = SourceRows::new(&snapshot, &file.id, false);
        for split in [false, true, false] {
            rows.split = split;
            let expected = presentation::rows(file, split);
            assert_eq!(rows.len(), expected.len());
            assert!(rows.get(&snapshot, rows.len()).is_none());
            for (i, row) in expected.iter().enumerate().rev() {
                let actual = rows.get(&snapshot, i).unwrap();
                assert_eq!(&actual, row);
                for side in [Side::Left, Side::Right] {
                    if let Some(cell) = row.cell(side) {
                        assert_eq!(rows.position(side, cell.number), Some((i, side)));
                        assert_eq!(
                            rows.text(&snapshot, side, cell.number),
                            Some(cell.text.as_ref())
                        );
                    }
                }
            }
            assert_eq!(
                rows.position(Side::Left, 70_000),
                Some((2, if split { Side::Left } else { Side::Right }))
            );
            assert_eq!(rows.previous(Side::Left, 70_090), Some(70_002));
            assert_eq!(rows.next(Side::Right, 70_090), Some(70_110));
        }
    }
}
