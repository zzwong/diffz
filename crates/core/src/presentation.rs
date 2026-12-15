//! Presentation rows support lookup only; durable source coordinates live elsewhere.
use crate::{domain::*, patch::*};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub number: u32,
    pub text: RowText,
    pub ending: LineEnding,
    pub kind: RowKind,
    pub intra: Vec<std::ops::Range<usize>>,
}
impl Cell {
    pub fn from(r: RowRef<'_>, side: Side) -> Option<Self> {
        Some(Self {
            number: r.number(side)?,
            text: r.shared_text(),
            ending: r.ending,
            kind: r.kind,
            intra: vec![],
        })
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisplayRow {
    Hunk {
        label: String,
        source_line: u32,
        side: Side,
    },
    Line {
        left: Option<Cell>,
        right: Option<Cell>,
        unified: bool,
        old_number: Option<u32>,
    },
    Notice(String),
}
impl DisplayRow {
    pub fn cell(&self, side: Side) -> Option<&Cell> {
        match self {
            Self::Line { left, right, .. } => match side {
                Side::Left => left.as_ref(),
                Side::Right => right.as_ref(),
            },
            _ => None,
        }
    }
    pub fn find_source(rows: &[Self], side: Side, line: u32) -> Option<usize> {
        rows.iter()
            .position(|r| r.cell(side).is_some_and(|c| c.number == line))
    }
}
pub fn mode_notice(file: &FileChange) -> Option<DisplayRow> {
    if file.old_mode != file.new_mode {
        let label = match file.kind {
            ChangeKind::Added => {
                if file.new_mode.as_deref() == Some("100755") {
                    "Added executable file".into()
                } else {
                    "Added file".into()
                }
            }
            ChangeKind::Deleted => "Deleted file".into(),
            _ => match (file.old_mode.as_deref(), file.new_mode.as_deref()) {
                (Some("100644"), Some("100755")) => "Executable permission added".into(),
                (Some("100755"), Some("100644")) => "Executable permission removed".into(),
                (old, new) => format!(
                    "File mode: {} → {}",
                    old.unwrap_or("not recorded"),
                    new.unwrap_or("not recorded")
                ),
            },
        };
        Some(DisplayRow::Notice(label))
    } else {
        None
    }
}

pub fn hunk_header(h: &Hunk) -> DisplayRow {
    DisplayRow::Hunk {
        label: format!(
            "@@ -{},{} +{},{} @@ {}",
            h.old_start, h.old_count, h.new_start, h.new_count, h.section
        ),
        source_line: if h.new_count > 0 {
            h.new_start
        } else {
            h.old_start
        },
        side: if h.new_count > 0 {
            Side::Right
        } else {
            Side::Left
        },
    }
}

/// Project source rows without computing inline word marks. Use `WordRuns` to
/// decorate individual rows as they enter the viewport.
pub fn unmarked_rows(file: &FileChange, split: bool) -> Vec<DisplayRow> {
    // A file with no hunks has one note, `FileChange::empty_note`, in place of rows.
    if file.hunks.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    out.extend(mode_notice(file));
    for h in &file.hunks {
        out.push(hunk_header(h));
        if !split {
            for r in h.rows.iter() {
                out.push(DisplayRow::Line {
                    left: if r.kind == RowKind::Removed {
                        Cell::from(r, Side::Left)
                    } else {
                        None
                    },
                    right: if r.kind != RowKind::Removed {
                        Cell::from(r, Side::Right)
                    } else {
                        None
                    },
                    unified: true,
                    old_number: r.old_line(),
                });
            }
        } else {
            let mut i = 0;
            while i < h.rows.len() {
                let r = h.rows.at(i);
                if r.kind == RowKind::Removed {
                    let start = i;
                    while i < h.rows.len() && h.rows.at(i).kind == RowKind::Removed {
                        i += 1
                    }
                    let mid = i;
                    while i < h.rows.len() && h.rows.at(i).kind == RowKind::Added {
                        i += 1
                    }
                    let end = i;
                    for p in 0..(mid - start).max(end - mid) {
                        out.push(DisplayRow::Line {
                            left: if start + p < mid {
                                Cell::from(h.rows.at(start + p), Side::Left)
                            } else {
                                None
                            },
                            right: if mid + p < end {
                                Cell::from(h.rows.at(mid + p), Side::Right)
                            } else {
                                None
                            },
                            unified: false,
                            old_number: None,
                        });
                    }
                } else {
                    out.push(DisplayRow::Line {
                        left: Cell::from(r, Side::Left),
                        right: Cell::from(r, Side::Right),
                        unified: false,
                        old_number: None,
                    });
                    i += 1;
                }
            }
        }
    }
    out
}

/// Eager projection for callers that need the entire decorated file.
pub fn rows(file: &FileChange, split: bool) -> Vec<DisplayRow> {
    let mut out = unmarked_rows(file, split);
    // Optional word decoration stays bounded; line identity and hunk eligibility are unaffected.
    let mut words = std::collections::HashMap::new();
    for h in &file.hunks {
        for (old, new) in word_pairs(h) {
            let (left, right) = crate::inline::word_diff(old.text(), new.text());
            if let Some(n) = old.old_line() {
                words.insert((Side::Left, n), left);
            }
            if let Some(n) = new.new_line() {
                words.insert((Side::Right, n), right);
            }
        }
    }
    for row in &mut out {
        if let DisplayRow::Line { left, right, .. } = row {
            for (side, cell) in [(Side::Left, left), (Side::Right, right)] {
                if let Some(cell) = cell {
                    cell.intra = words.remove(&(side, cell.number)).unwrap_or_default();
                }
            }
        }
    }
    out
}
/// Only short, balanced replacement runs have a corresponding line for word marks.
pub fn word_pairs(hunk: &Hunk) -> impl Iterator<Item = (RowRef<'_>, RowRef<'_>)> {
    replacement_runs(hunk).flat_map(move |(start, len)| {
        (start..start + len).map(move |i| (hunk.rows.at(i), hunk.rows.at(i + len)))
    })
}

fn replacement_runs(hunk: &Hunk) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut rows = hunk.rows.iter().enumerate().peekable();
    std::iter::from_fn(move || {
        loop {
            let (start, _) = rows.find(|(_, r)| r.kind == RowKind::Removed)?;
            let mut removed = 1;
            while rows.next_if(|(_, r)| r.kind == RowKind::Removed).is_some() {
                removed += 1;
            }
            let mut added = 0;
            while rows.next_if(|(_, r)| r.kind == RowKind::Added).is_some() {
                added += 1;
            }
            if removed == added && removed <= WORD_LIMIT {
                return Some((start, removed));
            }
        }
    })
}

const WORD_LIMIT: usize = 32;

/// Find the same pair as `word_pairs` without indexing the rest of the hunk.
/// Only the boundary between removals and additions can be a match. Read
/// one extra row on either side to reject runs longer than the limit.
pub fn word_pair_at(rows: &PatchRows, i: usize) -> Option<(RowRef<'_>, RowRef<'_>)> {
    let (old, new) = word_pair_offsets(rows.len(), i, |n| rows.at(n).kind)?;
    Some((rows.at(old), rows.at(new)))
}

fn word_pair_offsets(
    len: usize,
    i: usize,
    kind_at: impl Fn(usize) -> RowKind,
) -> Option<(usize, usize)> {
    if i >= len {
        return None;
    }
    // Bound the indices before decoding. Reversing take(end) over a
    // mapped iterator can evaluate the entire suffix just to skip it.
    let leading = |start: usize, kind| {
        (start..len)
            .take(WORD_LIMIT + 1)
            .take_while(|&n| kind_at(n) == kind)
            .count()
    };
    let trailing = |end: usize, kind| {
        (0..end)
            .rev()
            .take(WORD_LIMIT + 1)
            .take_while(|&n| kind_at(n) == kind)
            .count()
    };
    let mid = match kind_at(i) {
        RowKind::Context => return None,
        RowKind::Removed => i + leading(i, RowKind::Removed),
        RowKind::Added => i + 1 - trailing(i + 1, RowKind::Added),
    };
    let len = trailing(mid, RowKind::Removed);
    if len == 0 || len > WORD_LIMIT || leading(mid, RowKind::Added) != len {
        return None;
    }
    let old = if i < mid { i } else { i - len };
    Some((old, old + len))
}

#[test]
fn word_pair_work_is_bounded_at_either_end_of_a_large_hunk() {
    for i in [0, 12, 249_999, 499_999] {
        for kind in [RowKind::Removed, RowKind::Added] {
            let calls = std::cell::Cell::new(0);
            let pair = word_pair_offsets(500_000, i, |n| {
                calls.set(calls.get() + 1);
                assert!(i.abs_diff(n) <= 2 * WORD_LIMIT + 1);
                kind
            });
            assert_eq!(pair, None);
            assert!(calls.get() <= 1 + 3 * (WORD_LIMIT + 1));
        }
    }
}

/// Source line numbers survive reflow and inserting context at hunk edges.
/// Hunks are ordered and non-overlapping on both sides.
#[derive(Default)]
pub struct WordRuns(Vec<WordRun>);

struct WordRun {
    old: u32,
    new: u32,
    len: u32,
}

impl WordRuns {
    pub fn new(file: &FileChange) -> Self {
        Self(
            file.hunks
                .iter()
                .flat_map(|h| {
                    replacement_runs(h).filter_map(move |(start, len)| {
                        Some(WordRun {
                            old: h.rows.at(start).old_line()?,
                            new: h.rows.at(start + len).new_line()?,
                            len: len as u32,
                        })
                    })
                })
                .collect(),
        )
    }

    /// Clone only the requested row. Word ranges live in the measured row cache.
    pub fn marked_row(&self, rows: &[DisplayRow], index: usize) -> Option<DisplayRow> {
        self.marked_row_with(index, |i| rows.get(i).cloned())
    }

    /// Look up a replacement partner even when its row is outside the viewport.
    pub fn marked_row_with(
        &self,
        index: usize,
        get: impl Fn(usize) -> Option<DisplayRow>,
    ) -> Option<DisplayRow> {
        let mut row = get(index)?;
        if let DisplayRow::Line {
            left,
            right,
            unified,
            ..
        } = &mut row
        {
            let (side, line) = match (&left, &right) {
                (Some(c), _) if c.kind == RowKind::Removed => (Side::Left, c.number),
                (_, Some(c)) if c.kind == RowKind::Added => (Side::Right, c.number),
                _ => return Some(row),
            };
            let start = |r: &WordRun| if side == Side::Left { r.old } else { r.new };
            let end = self.0.partition_point(|r| start(r) <= line);
            let Some(run) = self.0[..end].last().filter(|r| line - start(r) < r.len) else {
                return Some(row);
            };
            // Unified rows list all removals then all additions. Split rows
            // already place each pair on the same row.
            let distance = if *unified { run.len as usize } else { 0 };
            let old = if side == Side::Left {
                index
            } else {
                index.checked_sub(distance)?
            };
            let old_row;
            let new_row;
            let a = if let Some(cell) = left.as_ref() {
                cell
            } else {
                old_row = get(old)?;
                old_row.cell(Side::Left)?
            };
            let b = if let Some(cell) = right.as_ref() {
                cell
            } else {
                new_row = get(old + distance)?;
                new_row.cell(Side::Right)?
            };
            let (removed, added) = crate::inline::word_diff(&a.text, &b.text);
            if let Some(c) = left {
                c.intra = removed;
            }
            if let Some(c) = right {
                c.intra = added;
            }
        }
        Some(row)
    }
}

pub fn default_wrap(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    [".md", ".markdown", ".mdx"].iter().any(|e| p.ends_with(e))
}
#[derive(Debug, Clone)]
pub struct SearchHit {
    pub file: FileId,
    pub side: Side,
    pub line: u32,
    pub bytes: std::ops::Range<usize>,
}
pub fn find(snapshot: &Snapshot, query: &str, limit: usize) -> Vec<SearchHit> {
    if query.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    for f in &snapshot.patch.files {
        for h in &f.hunks {
            for r in h.rows.iter() {
                let side = if r.kind == RowKind::Removed {
                    Side::Left
                } else {
                    Side::Right
                };
                let Some(line) = r.number(side) else { continue };
                for (i, _) in r.text().match_indices(query) {
                    out.push(SearchHit {
                        file: f.id.clone(),
                        side,
                        line,
                        bytes: i..i + query.len(),
                    });
                    if out.len() >= limit {
                        return out;
                    }
                }
            }
        }
    }
    out
}
