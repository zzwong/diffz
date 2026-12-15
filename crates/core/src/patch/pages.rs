//! Random access to source rows without retaining decoded pages. A full
//! identity check or a jump to the last line costs no extra resident rows.
use super::{PatchRow, RowRef, text::Span};
use serde::Serialize;
use std::fmt;

pub(super) const PAGE: usize = 1024;

#[derive(Clone)]
pub struct PatchRows(Storage);

#[derive(Clone)]
enum Storage {
    Flat(Vec<PatchRow>),
    Paged { pages: Vec<Page>, len: usize },
}

#[derive(Clone)]
pub(super) enum Page {
    Literal(Box<[PatchRow]>),
    Run { first: PatchRow, spans: Spans },
}

#[derive(Clone)]
pub(super) enum Spans {
    Same,
    Fixed(u16),
    Variable(Box<[Span]>),
}

impl Spans {
    // Never infer coordinates from a header or kind. Saved rows can have
    // independent, absent, duplicate or out-of-order line numbers.
    pub(super) fn pending(rows: &[PatchRow]) -> Option<Self> {
        let first = &rows[0];
        if first.block.is_some() {
            return None;
        }
        let follows = |start: Option<u32>, actual, i| match start {
            Some(n) => n.checked_add(i).is_some_and(|v| Some(v) == actual),
            None => actual.is_none(),
        };
        let mut same = true;
        let mut fixed = true;
        let width = first.span.end - first.span.start;
        for (i, row) in rows.iter().enumerate().skip(1) {
            // A row without an end offset has no slice. Never borrow
            // another row's pending block for an empty or oversized line.
            if row.block.is_some()
                || (row.span.end == 0) != (first.span.end == 0)
                || row.kind != first.kind
                || row.ending != first.ending
                || !follows(first.old_line(), row.old_line(), i as u32)
                || !follows(first.new_line(), row.new_line(), i as u32)
            {
                return None;
            }
            same &= row.span == first.span;
            fixed &=
                row.span.start == rows[i - 1].span.end && row.span.end - row.span.start == width;
        }
        Some(if same {
            Spans::Same
        } else if fixed {
            Spans::Fixed(width)
        } else {
            Spans::Variable(rows.iter().map(|r| r.span).collect())
        })
    }
}

impl Page {
    #[inline]
    fn at(&self, i: usize) -> RowRef<'_> {
        match self {
            Self::Literal(rows) => rows[i].view(),
            Self::Run { first, spans } => {
                let span = match spans {
                    Spans::Same => first.span,
                    Spans::Fixed(width) => {
                        // Each of these boundaries was present in the input.
                        let start = first.span.start + *width * i as u16;
                        Span {
                            start,
                            end: start + width,
                        }
                    }
                    Spans::Variable(spans) => spans[i],
                };
                RowRef::offset(first, i as u32, span)
            }
        }
    }
}

impl PatchRows {
    pub(super) fn paged(pages: Vec<Page>, len: usize) -> Self {
        Self(Storage::Paged { pages, len })
    }

    #[inline]
    pub fn len(&self) -> usize {
        match &self.0 {
            Storage::Flat(rows) => rows.len(),
            Storage::Paged { len, .. } => *len,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn get(&self, i: usize) -> Option<RowRef<'_>> {
        match &self.0 {
            Storage::Flat(rows) => Some(rows.get(i)?.view()),
            Storage::Paged { pages, len } => (i < *len).then(|| pages[i / PAGE].at(i % PAGE)),
        }
    }

    #[inline]
    pub fn at(&self, i: usize) -> RowRef<'_> {
        self.get(i).expect("patch row out of bounds")
    }

    #[inline]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = RowRef<'_>> + ExactSizeIterator + Clone {
        (0..self.len()).map(|i| self.at(i))
    }

    /// Editing is explicit. Reading and scrolling never expand the hunk.
    pub fn make_mut(&mut self) -> &mut Vec<PatchRow> {
        if let Storage::Paged { .. } = &self.0 {
            self.0 = Storage::Flat(self.iter().map(|r| r.into_owned()).collect());
        }
        let Storage::Flat(rows) = &mut self.0 else {
            unreachable!()
        };
        rows
    }
}

impl Default for PatchRows {
    fn default() -> Self {
        Vec::new().into()
    }
}
impl From<Vec<PatchRow>> for PatchRows {
    fn from(rows: Vec<PatchRow>) -> Self {
        Self(Storage::Flat(rows))
    }
}
impl FromIterator<PatchRow> for PatchRows {
    fn from_iter<I: IntoIterator<Item = PatchRow>>(iter: I) -> Self {
        Vec::from_iter(iter).into()
    }
}
impl PartialEq for PatchRows {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}
impl Eq for PatchRows {}
impl fmt::Debug for PatchRows {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
impl Serialize for PatchRows {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        domain::LineEnding,
        patch::{Hunk, RowBuilder, RowKind, parse_patch},
    };

    #[test]
    fn a_page_cannot_reuse_a_pending_block_for_a_different_owner() {
        let mut builder = RowBuilder::default();
        let mut flat = Vec::new();
        for i in 0..PAGE * 3 {
            let text = match i / PAGE {
                0 if i == 0 => String::new(),
                1 if i % PAGE == PAGE - 1 => String::new(),
                2 => format!("{i:080}"),
                _ => "abc".to_owned(),
            };
            let line = Some(i as u32);
            builder.push(line, None, &text, LineEnding::Lf, RowKind::Removed);
            flat.push(PatchRow::new(
                line,
                None,
                text.into(),
                LineEnding::Lf,
                RowKind::Removed,
            ));
        }
        let rows = builder.finish();
        assert_eq!(rows, PatchRows::from(flat));
    }

    #[test]
    fn borrowed_pages_match_flat_rows_in_both_directions_and_after_editing() {
        let mut builder = RowBuilder::default();
        let mut flat = Vec::new();
        for i in 0..PAGE * 5 + 17 {
            let n = i as u32;
            let text = match i / PAGE {
                0 => "同".to_owned(),
                1 => format!("{n:04}"),
                2 => format!("{}é", "雪".repeat(i % 5)),
                3 => String::new(),
                4 if i % PAGE == 3 => "x".repeat(65536),
                _ => "a".to_owned(),
            };
            let old = Some(n);
            let new = Some(u32::MAX - (PAGE * 5 + 16) as u32 + n);
            builder.push(old, new, &text, LineEnding::CrLf, RowKind::Context);
            flat.push(PatchRow::new(
                old,
                new,
                text.into(),
                LineEnding::CrLf,
                RowKind::Context,
            ));
        }
        let mut rows = builder.finish();
        let Storage::Paged { pages, .. } = &rows.0 else {
            panic!()
        };
        assert!(matches!(
            pages[0],
            Page::Run {
                spans: Spans::Same,
                ..
            }
        ));
        assert!(matches!(
            pages[1],
            Page::Run {
                spans: Spans::Fixed(4),
                ..
            }
        ));
        assert!(matches!(
            pages[2],
            Page::Run {
                spans: Spans::Variable(_),
                ..
            }
        ));
        assert!(matches!(
            pages[3],
            Page::Run {
                spans: Spans::Same,
                ..
            }
        ));
        assert!(matches!(pages[4], Page::Literal(_)));
        assert_eq!(rows.len(), flat.len());
        for (i, row) in flat.iter().enumerate().rev() {
            assert_eq!(rows.at(i).into_owned(), *row);
        }
        assert!(rows.get(flat.len()).is_none());
        assert!(rows.get(usize::MAX).is_none());
        assert_eq!(rows.iter().next_back().unwrap().new_line(), Some(u32::MAX));
        let original = rows.clone();
        let kept = rows.at(PAGE + 1).shared_text();
        assert_eq!(
            serde_json::to_vec(&rows).unwrap(),
            serde_json::to_vec(&flat).unwrap()
        );
        assert_eq!(rows.make_mut(), &flat);
        assert_eq!(rows, original);
        rows.make_mut()[PAGE + 1].set_text("changed".into());
        assert_ne!(rows, original);
        drop(rows);
        drop(original);
        assert_eq!(kept.as_ref(), "1025");
    }

    #[test]
    fn irregular_saved_rows_never_gain_inferred_coordinates() {
        let mut rows = Vec::new();
        for i in 0..PAGE * 5 {
            let mut row = PatchRow::new(
                None,
                Some(i as u32),
                "x".into(),
                LineEnding::Lf,
                RowKind::Added,
            );
            if i % PAGE == PAGE - 1 {
                match i / PAGE {
                    0 => row.set_old_line(Some(0)),
                    1 => row.set_new_line(None),
                    2 => row.set_new_line(Some(i as u32 - 1)),
                    3 => row.kind = RowKind::Removed,
                    _ => row.ending = LineEnding::None,
                }
            }
            rows.push(row);
        }
        rows[0].set_new_line(Some(u32::MAX));
        rows[1].set_new_line(None);
        let expected = serde_json::to_vec(&rows).unwrap();
        let json = format!(
            r#"{{"old_start":1,"old_count":0,"new_start":1,"new_count":1,"section":"","rows":{}}}"#,
            std::str::from_utf8(&expected).unwrap()
        );
        let h: Hunk = serde_json::from_str(&json).unwrap();
        assert_eq!(serde_json::to_vec(&h.rows).unwrap(), expected);
        assert_eq!(h.rows, PatchRows::from(rows));
    }

    #[test]
    fn eof_marker_at_page_boundary_changes_only_the_last_removal() {
        let patch = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,{PAGE} +1,1 @@\n{}\\ No newline at end of file\n+new\n",
            "-old\n".repeat(PAGE)
        );
        let parsed = parse_patch(patch.as_bytes(), Default::default()).unwrap();
        let rows = &parsed.files[0].hunks[0].rows;
        assert_eq!(rows.at(PAGE - 2).ending, LineEnding::Lf);
        assert_eq!(rows.at(PAGE - 1).ending, LineEnding::None);
        assert_eq!(rows.at(PAGE).text(), "new");
    }
}

#[cfg(all(test, target_pointer_width = "64"))]
#[test]
fn full_scans_and_jumps_keep_regular_row_metadata_below_a_byte_per_line() {
    use super::{LineEnding, RowBuilder, RowKind};
    let count = 50_000;
    let mut builder = RowBuilder::default();
    for i in 0..count {
        builder.push(
            None,
            Some(i + 1),
            &format!("let item_{i} = do_something({i});"),
            LineEnding::Lf,
            RowKind::Added,
        );
    }
    let rows = builder.finish();
    assert_eq!(
        rows.iter().filter_map(|r| r.new_line()).count(),
        count as usize
    );
    for i in (0..count).rev().step_by(73) {
        assert_eq!(
            rows.at(i as usize).text(),
            format!("let item_{i} = do_something({i});")
        );
    }
    let Storage::Paged { pages, .. } = &rows.0 else {
        panic!()
    };
    let bytes = pages.capacity() * size_of::<Page>()
        + pages
            .iter()
            .map(|page| match page {
                Page::Run {
                    spans: Spans::Variable(spans),
                    ..
                } => size_of_val(&**spans),
                Page::Run { .. } => 0,
                Page::Literal(rows) => size_of_val(&**rows),
            })
            .sum::<usize>();
    assert!(bytes < count as usize, "{bytes} row metadata bytes");
}
