//! A listed hunk can have more or less context than the raw diff. Compare
//! only counted rows, not hunk boundaries or the amount of omitted text.
use diffz_core::{
    domain::Side,
    patch::{FileChange, ParseLimits, PatchRow, is_empty_blob, parse_patch},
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
        if listed.is_none() && !no_old && !no_new {
            return Self::default();
        }
        let mut left = compare(listed.as_ref(), Side::Left);
        let mut right = compare(listed.as_ref(), Side::Right);
        let mut conflicts = Self::default();
        // A context row asserts a pair. Either coordinate can contradict
        // that pair even when the listing omits the other coordinate.
        for row in raw.hunks.iter().flat_map(|h| &h.rows) {
            if row.old_line.is_some_and(|n| no_old || left(n, row))
                || row.new_line.is_some_and(|n| no_new || right(n, row))
            {
                conflicts.left.extend(row.old_line);
                conflicts.right.extend(row.new_line);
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

// Both files have increasing coordinates on each side. Merge once per file
// so overlapping threads can query the sorted disagreements without rescans.
fn compare(listed: Option<&FileChange>, side: Side) -> impl FnMut(u32, &PatchRow) -> bool {
    let mut rows = listed
        .into_iter()
        .flat_map(|file| &file.hunks)
        .flat_map(|h| &h.rows)
        .filter_map(move |row| Some((row.number(side)?, row)))
        .peekable();
    move |line, raw| {
        while rows.next_if(|&(n, _)| n < line).is_some() {}
        rows.next_if(|&(n, _)| n == line).is_some_and(|(_, row)| {
            row.kind != raw.kind
                || row.old_line != raw.old_line
                || row.new_line != raw.new_line
                || row.text != raw.text
        })
    }
}
