//! A listed hunk can have more or less context than the raw diff. Compare
//! only counted rows, not hunk boundaries or the amount of omitted text.
use diffz_core::{
    domain::{LineEnding, Side},
    patch::{FileChange, ParseLimits, RowRef, is_empty_blob, parse_patch},
};

#[derive(Default)]
pub(crate) struct RowConflicts {
    left: Vec<u32>,
    right: Vec<u32>,
}

impl RowConflicts {
    pub(crate) fn new(raw: &FileChange, text: Option<&str>, listed_empty: Option<Side>) -> Self {
        let listed = text.and_then(counted_file);
        let empty =
            |side, oid: Option<&str>| listed_empty == Some(side) || oid.is_some_and(empty_blob);
        let no_old = raw.old_path.is_none() || empty(Side::Left, raw.old_oid.as_deref());
        let no_new = raw.new_path.is_none() || empty(Side::Right, raw.new_oid.as_deref());
        let mut left = compare(raw, listed.as_ref(), Side::Left);
        let mut right = compare(raw, listed.as_ref(), Side::Right);
        let mut conflicts = Self::default();
        // A context row asserts a pair. Either coordinate can contradict
        // that pair even when the listing omits the other coordinate.
        for row in raw.hunks.iter().flat_map(|h| h.rows.iter()) {
            if row.old_line().is_some_and(|n| no_old || left(n, row))
                || row.new_line().is_some_and(|n| no_new || right(n, row))
            {
                conflicts.left.extend(row.old_line());
                conflicts.right.extend(row.new_line());
            }
        }
        conflicts
    }

    pub(crate) fn overlaps(&self, side: Side, start: u32, end: u32) -> bool {
        let lines = match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        };
        lines
            .get(lines.partition_point(|&n| n < start))
            .is_some_and(|&n| n <= end)
    }
}

pub(crate) fn empty_blob(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && is_empty_blob(&id.to_ascii_lowercase())
}

fn counted_file(text: &str) -> Option<FileChange> {
    let limits = ParseLimits::default();
    if !text.starts_with("@@ ") || text.len() > limits.max_bytes {
        return None;
    }
    let mut patch = parse_patch(format!("diff --git a/f b/f\n{text}").as_bytes(), limits).ok()?;
    if patch.files.len() != 1 {
        return None;
    }
    patch.files.pop()
}

// A later line on the same side proves that the marked line needed a
// terminator. A missing marker alone does not. Neither that line nor any
// beyond it can then be verified, even across a gap between hunks.
fn contradicted_end(raw: &FileChange, listed: Option<&FileChange>, side: Side) -> Option<u32> {
    let mut last = 0;
    let mut end = u32::MAX;
    for row in std::iter::once(raw)
        .chain(listed)
        .flat_map(|file| &file.hunks)
        .flat_map(|h| h.rows.iter())
    {
        if let Some(n) = row.number(side) {
            last = last.max(n);
            if row.ending == LineEnding::None {
                end = end.min(n);
            }
        }
    }
    (last > end).then_some(end)
}

// Both files have increasing coordinates on each side. Merge once per file
// so overlapping threads can query the sorted disagreements without rescans.
fn compare(
    raw: &FileChange,
    listed: Option<&FileChange>,
    side: Side,
) -> impl FnMut(u32, RowRef<'_>) -> bool {
    let conflict_from = contradicted_end(raw, listed, side);
    let mut rows = listed
        .into_iter()
        .flat_map(|file| &file.hunks)
        .flat_map(|h| h.rows.iter())
        .filter_map(move |row| Some((row.number(side)?, row)))
        .peekable();
    move |line, raw| {
        if conflict_from.is_some_and(|end| line >= end) {
            return true;
        }
        while rows.next_if(|&(n, _)| n < line).is_some() {}
        rows.next_if(|&(n, _)| n == line).is_some_and(|(_, row)| {
            row.kind != raw.kind
                || row.old_line() != raw.old_line()
                || row.new_line() != raw.new_line()
                || row.text() != raw.text()
        })
    }
}
