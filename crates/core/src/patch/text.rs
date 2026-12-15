//! Hunk-local storage for immutable source text.
use super::{
    LineEnding, PatchRow, PatchRows, RowKind,
    pages::{PAGE, Page, Spans},
};
use serde::{Deserialize, Serialize};
use std::{borrow::Borrow, fmt, ops::Deref, sync::Arc};

// Every nonempty slice ends at a positive offset. A zero end denotes
// standalone text of any length, including lines larger than a block.
const BLOCK: usize = u16::MAX as usize;
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: u16,
    pub(super) end: u16,
}
impl Span {
    #[inline]
    pub(super) fn get(self, block: &str) -> &str {
        if self.end == 0 {
            block
        } else {
            &block[self.start as usize..self.end as usize]
        }
    }
}

/// A UTF-8 slice that can outlive the patch. Only the slice contributes to
/// equality, debug output, saved JSON and snapshot identity.
#[derive(Clone, Default)]
pub struct RowText {
    pub(super) block: Option<Arc<String>>,
    pub(super) span: Span,
}

impl Deref for RowText {
    type Target = str;
    fn deref(&self) -> &str {
        self.block.as_ref().map_or("", |s| self.span.get(s))
    }
}
impl AsRef<str> for RowText {
    fn as_ref(&self) -> &str {
        self
    }
}
impl Borrow<str> for RowText {
    fn borrow(&self) -> &str {
        self
    }
}
impl PartialEq for RowText {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}
impl Eq for RowText {}
impl fmt::Debug for RowText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}
impl fmt::Display for RowText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self)
    }
}
impl From<String> for RowText {
    fn from(text: String) -> Self {
        Self {
            block: (!text.is_empty()).then(|| Arc::new(text)),
            ..Self::default()
        }
    }
}
impl From<&str> for RowText {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}
impl Serialize for RowText {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self)
    }
}
impl<'de> Deserialize<'de> for RowText {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self::from)
    }
}

/// Build one hunk at a time. Pending rows hold offsets into the growing
/// string. Attach its shared owner before exposing any rows to callers.
#[derive(Default)]
pub struct RowBuilder {
    pages: Vec<Page>,
    rows: Vec<PatchRow>,
    bytes: String,
    first: usize,
}
impl RowBuilder {
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty() && self.rows.is_empty()
    }

    fn seal(&mut self) {
        if !self.bytes.is_empty() {
            let mut bytes = std::mem::take(&mut self.bytes);
            bytes.shrink_to_fit();
            let block = Arc::new(bytes);
            for row in &mut self.rows[self.first..] {
                if row.span.end != 0 {
                    row.block = Some(block.clone());
                }
            }
        }
        self.first = self.rows.len();
    }

    fn push_page(&mut self) {
        // A single pending block needs just one Arc. Decide before
        // attaching an owner to every row and immediately dropping it.
        let page = if self.first == 0
            && let Some(spans) = Spans::pending(&self.rows)
        {
            self.rows.truncate(1);
            self.seal();
            Page::Run {
                first: self.rows.pop().unwrap(),
                spans,
            }
        } else {
            self.seal();
            Page::Literal(std::mem::take(&mut self.rows).into_boxed_slice())
        };
        self.pages.push(page);
        self.first = 0;
    }

    pub fn push(
        &mut self,
        old_line: Option<u32>,
        new_line: Option<u32>,
        text: &str,
        ending: LineEnding,
        kind: RowKind,
    ) {
        // Keep the last row mutable until the following line excludes
        // a no-newline marker, including at an exact page boundary.
        if self.rows.len() == PAGE {
            self.push_page();
        }
        let text = if text.is_empty() {
            RowText::default()
        } else if text.len() > BLOCK {
            // A single oversized row must not pin a large allocation to its neighbors.
            text.into()
        } else if let Some(prev) = self.rows.last()
            && prev.span.end != 0
            && prev.block.is_none()
            && prev.span.get(&self.bytes) == text
        {
            RowText {
                block: None,
                span: prev.span,
            }
        } else {
            if self.bytes.len() + text.len() > BLOCK {
                self.seal();
            }
            let start = self.bytes.len() as u16;
            self.bytes.push_str(text);
            RowText {
                block: None,
                span: Span {
                    start,
                    end: self.bytes.len() as u16,
                },
            }
        };
        self.rows
            .push(PatchRow::new(old_line, new_line, text, ending, kind));
    }

    pub(super) fn last_mut(&mut self) -> Option<&mut PatchRow> {
        self.seal();
        self.rows.last_mut()
    }

    pub fn finish(mut self) -> PatchRows {
        if self.pages.is_empty() {
            self.seal();
            return self.rows.into();
        }
        let len = self.pages.len() * PAGE + self.rows.len();
        self.push_page();
        PatchRows::paged(self.pages, len)
    }
}

// Legacy JSON, small saves and the streaming reader's fallback must also
// release the individual strings as they go. Reuse PatchRow's schema.
pub(super) fn deserialize_rows<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<PatchRows, D::Error> {
    struct Rows;
    impl<'de> serde::de::Visitor<'de> for Rows {
        type Value = PatchRows;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an array of patch rows")
        }
        fn visit_seq<S: serde::de::SeqAccess<'de>>(
            self,
            mut seq: S,
        ) -> Result<Self::Value, S::Error> {
            let mut rows = RowBuilder::default();
            while let Some(r) = seq.next_element::<PatchRow>()? {
                rows.push(r.old_line(), r.new_line(), r.text(), r.ending, r.kind);
            }
            Ok(rows.finish())
        }
    }
    d.deserialize_seq(Rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::Hunk;

    #[test]
    fn blocks_bound_retention_and_preserve_source_text() {
        let mut builder = RowBuilder::default();
        let full = "界".repeat((BLOCK - 3) / 3);
        let huge = "λ".repeat(BLOCK);
        let lines = ["abc", &full, "β", "β", "", "", &huge, "雪"];
        for (i, line) in lines.iter().enumerate() {
            builder.push(
                None,
                Some(i as u32 + 1),
                line,
                LineEnding::Lf,
                RowKind::Added,
            );
        }
        let mut finished = builder.finish();
        let rows = finished.make_mut();
        assert_eq!(rows.len(), lines.len());
        for (row, line) in rows.iter().zip(lines) {
            assert_eq!(row.text(), line);
            assert_eq!(row.shared_text(), RowText::from(line));
            assert_eq!(
                serde_json::to_string(&row.shared_text()).unwrap(),
                serde_json::to_string(line).unwrap()
            );
        }
        let owner = |i: usize| rows[i].block.as_ref().unwrap();
        assert!(Arc::ptr_eq(owner(0), owner(1)));
        assert_eq!(owner(0).len(), BLOCK);
        assert!(!Arc::ptr_eq(owner(1), owner(2)));
        assert_eq!(rows[2].text().as_ptr(), rows[3].text().as_ptr());
        assert!(rows[4].block.is_none());
        assert!(!Arc::ptr_eq(owner(6), owner(7)));
        assert_eq!(owner(7).len(), "β雪".len());
        let slice = rows[2].shared_text();
        drop(finished);
        assert_eq!(slice.as_ref(), "β");
    }

    #[test]
    fn packed_hunk_survives_sealing_and_serde() {
        let mut builder = RowBuilder::default();
        for i in 1..=3 {
            builder.push(Some(i), None, "same", LineEnding::CrLf, RowKind::Removed);
            if i == 1 {
                let last = builder.last_mut().unwrap();
                assert_eq!(last.text(), "same");
                last.set_text("different".into());
            }
        }
        let h = Hunk {
            old_start: 1,
            old_count: 3,
            new_start: 0,
            new_count: 0,
            section: String::new(),
            rows: builder.finish(),
        };
        let saved = serde_json::to_vec(&h).unwrap();
        let restored: Hunk = serde_json::from_slice(&saved).unwrap();
        assert_eq!(h, restored);
        assert_eq!(restored.rows.at(0).text(), "different");
        assert_eq!(restored.rows.at(1).text(), "same");
        assert_eq!(
            restored.rows.at(1).text().as_ptr(),
            restored.rows.at(2).text().as_ptr()
        );
        assert_eq!(serde_json::to_vec(&restored).unwrap(), saved);
    }
}
