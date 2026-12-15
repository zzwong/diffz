//! Stream canonical snapshot IDs. Only hunk rows use a specialized encoder.
use super::{LineEnding, PatchRow, Serialize, Sha256};
use crate::patch::{PatchReport, RowKind};
use sha2::Digest;
use std::io::{self, Write};

struct Sink<F>(F);
impl<F: FnMut(&[u8])> Write for Sink<F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (self.0)(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// In the private identity serializer, route each hunk through the formatter's
// byte-array hook. Paths are Vec<u8> and serialize as sequences, so they
// still use the normal JSON encoding. Ordinary saves always derive the rows.
const ROWS: &[u8] = b"diffz.hunk.rows";
pub(crate) fn serialize_rows<S: serde::Serializer>(
    rows: &[PatchRow],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if super::serializing_identity() {
        return serializer.serialize_bytes(ROWS);
    }
    rows.serialize(serializer)
}

struct Source<I>(I);
impl<'a, I: Iterator<Item = &'a [PatchRow]>> serde_json::ser::Formatter for Source<I> {
    fn write_byte_array<W: ?Sized + Write>(&mut self, w: &mut W, value: &[u8]) -> io::Result<()> {
        if value != ROWS {
            return serde_json::ser::CompactFormatter.write_byte_array(w, value);
        }
        let rows = self.0.next().expect("one group per hunk");
        w.write_all(b"[")?;
        for (
            i,
            PatchRow {
                old_line,
                new_line,
                text,
                ending,
                kind,
            },
        ) in rows.iter().enumerate()
        {
            if i != 0 {
                w.write_all(b",")?;
            }
            w.write_all(br#"{"old_line":"#)?;
            serde_json::to_writer(&mut *w, old_line)?;
            w.write_all(br#","new_line":"#)?;
            serde_json::to_writer(&mut *w, new_line)?;
            w.write_all(br#","text":"#)?;
            serde_json::to_writer(&mut *w, text)?;
            w.write_all(match ending {
                LineEnding::Lf => br#","ending":"Lf""#,
                LineEnding::CrLf => br#","ending":"CrLf""#,
                LineEnding::None => br#","ending":"None""#,
            })?;
            w.write_all(match kind {
                RowKind::Added => br#","kind":"Added"}"#,
                RowKind::Context => br#","kind":"Context"}"#,
                RowKind::Removed => br#","kind":"Removed"}"#,
            })?;
        }
        w.write_all(b"]")
    }
}

// The existing SHA-256 input starts with the JSON byte length. Use the same
// encoder for counting and hashing so even escaped text has just one spelling.
pub(super) fn digest_json_part(
    h: &mut Sha256,
    origin: &str,
    patch: &PatchReport,
    remote: &impl Serialize,
) {
    fn encode(writer: impl Write, origin: &str, patch: &PatchReport, remote: &impl Serialize) {
        let mut groups = patch
            .files
            .iter()
            .flat_map(|f| f.hunks.iter().map(|h| h.rows.as_slice()));
        let mut serializer = serde_json::Serializer::with_formatter(writer, Source(&mut groups));
        (origin, patch, remote)
            .serialize(&mut serializer)
            .expect("serializing only string/integer source data");
        assert!(groups.next().is_none(), "unencoded hunk");
    }
    super::with_identity_encoding(|| {
        let mut len = 0_u64;
        encode(
            Sink(|b: &[u8]| len += b.len() as u64),
            origin,
            patch,
            remote,
        );
        h.update(len.to_le_bytes());
        let mut writer = io::BufWriter::with_capacity(64 * 1024, Sink(|b: &[u8]| h.update(b)));
        encode(&mut writer, origin, patch, remote);
        writer.flush().expect("hashing cannot fail");
    });
}
