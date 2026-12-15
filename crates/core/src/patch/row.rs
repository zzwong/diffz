use super::{LineEnding, RowKind, RowText, Side, text::Span};
use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc};

/// Keep the two presence flags beside the two byte-sized enums. With the
/// text range stored inline this fits in 24 bytes on 64-bit machines.
/// Coordinates are independent of kind, including in legacy snapshots.
#[derive(Clone, Deserialize)]
#[serde(from = "WireRow<RowText>")]
pub struct PatchRow {
    old: u32,
    new: u32,
    has_old: bool,
    has_new: bool,
    pub(super) block: Option<Arc<String>>,
    pub(super) span: Span,
    pub ending: LineEnding,
    pub kind: RowKind,
}

impl PatchRow {
    pub fn new(
        old_line: Option<u32>,
        new_line: Option<u32>,
        text: RowText,
        ending: LineEnding,
        kind: RowKind,
    ) -> Self {
        Self {
            old: old_line.unwrap_or_default(),
            new: new_line.unwrap_or_default(),
            has_old: old_line.is_some(),
            has_new: new_line.is_some(),
            block: text.block,
            span: text.span,
            ending,
            kind,
        }
    }
    #[inline]
    pub fn old_line(&self) -> Option<u32> {
        self.has_old.then_some(self.old)
    }
    #[inline]
    pub fn new_line(&self) -> Option<u32> {
        self.has_new.then_some(self.new)
    }
    #[inline]
    pub fn number(&self, side: Side) -> Option<u32> {
        match side {
            Side::Left => self.old_line(),
            Side::Right => self.new_line(),
        }
    }
    pub fn set_old_line(&mut self, line: Option<u32>) {
        self.has_old = line.is_some();
        self.old = line.unwrap_or_default();
    }
    pub fn set_new_line(&mut self, line: Option<u32>) {
        self.has_new = line.is_some();
        self.new = line.unwrap_or_default();
    }
    /// Borrow the visible UTF-8 slice without cloning its shared owner.
    #[inline]
    pub fn text(&self) -> &str {
        self.block.as_ref().map_or("", |s| self.span.get(s))
    }
    /// Retain just this row's text block after dropping the patch.
    pub fn shared_text(&self) -> RowText {
        RowText {
            block: self.block.clone(),
            span: self.span,
        }
    }
    pub fn set_text(&mut self, text: RowText) {
        self.block = text.block;
        self.span = text.span;
    }
    #[inline]
    pub fn view(&self) -> RowRef<'_> {
        RowRef::offset(self, 0, self.span)
    }
}

/// A borrowed source row. Offsets share the page's immutable text owner.
#[derive(Clone, Copy)]
pub struct RowRef<'a> {
    source: &'a PatchRow,
    delta: u32,
    span: Span,
    pub ending: LineEnding,
    pub kind: RowKind,
}
impl<'a> RowRef<'a> {
    pub(super) fn offset(source: &'a PatchRow, delta: u32, span: Span) -> Self {
        Self {
            source,
            delta,
            span,
            ending: source.ending,
            kind: source.kind,
        }
    }
    #[inline]
    pub fn old_line(self) -> Option<u32> {
        self.source.old_line().map(|n| n + self.delta)
    }
    #[inline]
    pub fn new_line(self) -> Option<u32> {
        self.source.new_line().map(|n| n + self.delta)
    }
    #[inline]
    pub fn number(self, side: Side) -> Option<u32> {
        self.source.number(side).map(|n| n + self.delta)
    }
    #[inline]
    pub fn text(self) -> &'a str {
        self.source.block.as_ref().map_or("", |s| self.span.get(s))
    }
    pub fn shared_text(self) -> RowText {
        RowText {
            block: self.source.block.clone(),
            span: self.span,
        }
    }
    pub fn into_owned(self) -> PatchRow {
        PatchRow::new(
            self.old_line(),
            self.new_line(),
            self.shared_text(),
            self.ending,
            self.kind,
        )
    }
    fn wire(self) -> WireRow<&'a str> {
        WireRow {
            old_line: self.old_line(),
            new_line: self.new_line(),
            text: self.text(),
            ending: self.ending,
            kind: self.kind,
        }
    }
}
impl Serialize for RowRef<'_> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.wire().serialize(s)
    }
}
impl fmt::Debug for RowRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.wire().fmt(f)
    }
}
impl PartialEq for RowRef<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.wire() == other.wire()
    }
}
impl Eq for RowRef<'_> {}

// Compare and serialize the visible slice, never the backing block. Keep
// field order identical to the historical derived PatchRow encoding.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename = "PatchRow")]
struct WireRow<T> {
    old_line: Option<u32>,
    new_line: Option<u32>,
    text: T,
    ending: LineEnding,
    kind: RowKind,
}
impl From<WireRow<RowText>> for PatchRow {
    fn from(row: WireRow<RowText>) -> Self {
        Self::new(row.old_line, row.new_line, row.text, row.ending, row.kind)
    }
}
impl Serialize for PatchRow {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.view().wire().serialize(s)
    }
}
impl fmt::Debug for PatchRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.view().wire().fmt(f)
    }
}
impl PartialEq for PatchRow {
    fn eq(&self, other: &Self) -> bool {
        self.view().wire() == other.view().wire()
    }
}
impl Eq for PatchRow {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::RowBuilder;

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn large_reviews_keep_compact_rows() {
        assert!(size_of::<PatchRow>() <= 24);
    }

    #[test]
    fn coordinates_are_lossless_even_when_the_kind_disagrees() {
        let numbers = [None, Some(0), Some(1), Some(65_536), Some(u32::MAX)];
        let mut row = PatchRow::new(None, None, "λ".into(), LineEnding::None, RowKind::Added);
        for old in numbers {
            for new in numbers {
                row.set_old_line(old);
                row.set_new_line(new);
                let expected = format!(
                    r#"{{"old_line":{},"new_line":{},"text":"λ","ending":"None","kind":"Added"}}"#,
                    serde_json::to_string(&old).unwrap(),
                    serde_json::to_string(&new).unwrap(),
                );
                assert_eq!(serde_json::to_string(&row).unwrap(), expected);
                let saved: PatchRow = serde_json::from_str(&expected).unwrap();
                assert_eq!(saved.number(Side::Left), old);
                assert_eq!(saved.number(Side::Right), new);
                assert_eq!(row, saved);
            }
        }
    }

    #[test]
    fn slice_operations_exclude_neighbor_text() {
        let mut builder = RowBuilder::default();
        for text in ["neighbor", "雪", "next"] {
            builder.push(None, Some(1), text, LineEnding::Lf, RowKind::Added);
        }
        let mut finished = builder.finish();
        let rows = finished.make_mut();
        let standalone = PatchRow::new(None, Some(1), "雪".into(), LineEnding::Lf, RowKind::Added);
        assert_eq!(rows[1], standalone);
        assert!(!format!("{:?}", rows[1]).contains("neighbor"));
        let saved = rows[1].shared_text();
        rows[1].set_text("x".repeat(65536).into());
        assert_eq!(rows[1].text().len(), 65536);
        assert_eq!(rows[0].text(), "neighbor");
        drop(finished);
        assert_eq!(saved.as_ref(), "雪");
    }
}
