//! Hunk-local storage for immutable source text.
use super::{LineEnding, PatchRow, RowKind};
use serde::{Deserialize, Serialize};
use std::{borrow::Borrow, fmt, ops::Deref, sync::Arc};

const BLOCK: usize = 64 * 1024;

/// A UTF-8 slice that can outlive the patch. Only the slice contributes to
/// equality, debug output, saved JSON and snapshot identity.
#[derive(Clone, Default)]
pub struct RowText {
    block: Option<Arc<String>>,
    start: u32,
    end: u32,
}

impl Deref for RowText {
    type Target = str;
    fn deref(&self) -> &str {
        match &self.block {
            None => "",
            // Standalone strings need no offsets, even for very long lines.
            Some(s) if self.end == 0 => s,
            Some(s) => &s[self.start as usize..self.end as usize],
        }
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
    rows: Vec<PatchRow>,
    bytes: String,
    first: usize,
}
impl RowBuilder {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    fn seal(&mut self) {
        if !self.bytes.is_empty() {
            let mut bytes = std::mem::take(&mut self.bytes);
            bytes.shrink_to_fit();
            let block = Arc::new(bytes);
            for row in &mut self.rows[self.first..] {
                if row.text.end != 0 {
                    row.text.block = Some(block.clone());
                }
            }
        }
        self.first = self.rows.len();
    }

    pub fn push(
        &mut self,
        old_line: Option<u32>,
        new_line: Option<u32>,
        text: &str,
        ending: LineEnding,
        kind: RowKind,
    ) {
        let text = if text.is_empty() {
            RowText::default()
        } else if text.len() > BLOCK {
            // A single oversized row must not pin a large allocation to its neighbors.
            text.into()
        } else if let Some(prev) = self.rows.last()
            && prev.text.end != 0
            && prev.text.block.is_none()
            && &self.bytes[prev.text.start as usize..prev.text.end as usize] == text
        {
            prev.text.clone()
        } else {
            if self.bytes.len() + text.len() > BLOCK {
                self.seal();
            }
            let start = self.bytes.len() as u32;
            self.bytes.push_str(text);
            RowText {
                block: None,
                start,
                end: self.bytes.len() as u32,
            }
        };
        self.rows.push(PatchRow {
            old_line,
            new_line,
            text,
            ending,
            kind,
        });
    }

    pub(super) fn last_mut(&mut self) -> Option<&mut PatchRow> {
        self.seal();
        self.rows.last_mut()
    }

    pub fn finish(mut self) -> Vec<PatchRow> {
        self.seal();
        self.rows
    }
}

// Legacy JSON, small saves and the streaming reader's fallback must also
// release the individual strings as they go. Reuse PatchRow's schema.
pub(super) fn deserialize_rows<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<PatchRow>, D::Error> {
    struct Rows;
    impl<'de> serde::de::Visitor<'de> for Rows {
        type Value = Vec<PatchRow>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an array of patch rows")
        }
        fn visit_seq<S: serde::de::SeqAccess<'de>>(
            self,
            mut seq: S,
        ) -> Result<Self::Value, S::Error> {
            let mut rows = RowBuilder::default();
            while let Some(r) = seq.next_element::<PatchRow>()? {
                rows.push(r.old_line, r.new_line, &r.text, r.ending, r.kind);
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
        let full = "界".repeat((BLOCK - 1) / 3);
        let huge = "λ".repeat(BLOCK);
        let lines = ["a", &full, "β", "β", "", "", &huge, "雪"];
        for (i, line) in lines.iter().enumerate() {
            builder.push(
                None,
                Some(i as u32 + 1),
                line,
                LineEnding::Lf,
                RowKind::Added,
            );
        }
        let rows = builder.finish();
        assert_eq!(rows.len(), lines.len());
        for (row, line) in rows.iter().zip(lines) {
            assert_eq!(row.text.as_ref(), line);
            assert_eq!(row.text, RowText::from(line));
            assert_eq!(
                serde_json::to_string(&row.text).unwrap(),
                serde_json::to_string(line).unwrap()
            );
        }
        let owner = |i: usize| rows[i].text.block.as_ref().unwrap();
        assert!(Arc::ptr_eq(owner(0), owner(1)));
        assert_eq!(owner(0).len(), BLOCK);
        assert!(!Arc::ptr_eq(owner(1), owner(2)));
        assert_eq!(rows[2].text.as_ptr(), rows[3].text.as_ptr());
        assert!(rows[4].text.block.is_none());
        assert!(!Arc::ptr_eq(owner(6), owner(7)));
        assert_eq!(owner(7).len(), "β雪".len());
        let slice = rows[2].text.clone();
        drop(rows);
        assert_eq!(slice.as_ref(), "β");
    }

    #[test]
    fn packed_hunk_survives_sealing_and_serde() {
        let mut builder = RowBuilder::default();
        for i in 1..=3 {
            builder.push(Some(i), None, "same", LineEnding::CrLf, RowKind::Removed);
            if i == 1 {
                let last = builder.last_mut().unwrap();
                assert_eq!(last.text.as_ref(), "same");
                last.text = "different".into();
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
        assert_eq!(restored.rows[0].text.as_ref(), "different");
        assert_eq!(restored.rows[1].text.as_ref(), "same");
        assert_eq!(
            restored.rows[1].text.as_ptr(),
            restored.rows[2].text.as_ptr()
        );
        assert_eq!(serde_json::to_vec(&restored).unwrap(), saved);
    }
}
