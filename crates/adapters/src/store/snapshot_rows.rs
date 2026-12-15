//! Decode the large arrays in the store's compact JSON as they inflate.
//! Other encodings, unusually large records and unfamiliar shapes use
//! the ordinary serde reader. The caller always verifies the snapshot ID.
use diffz_core::{
    domain::{LineEnding, Snapshot},
    patch::{RowBuilder, RowKind},
};
use std::io::Read;

const ROWS: &[u8] = br#","rows":["#;
const WINDOW: usize = 128 * 1024;
// A source line can be 1 MiB and a JSON escape can take six bytes.
// Grow only for a row that fills the window, never for the whole file.
const MAX_WINDOW: usize = 8 * 1024 * 1024;
const MAX_METADATA: usize = 1024 * 1024;

pub(super) fn decode(packed: &[u8]) -> Option<Snapshot> {
    read(flate2::read::ZlibDecoder::new(packed))
}

fn read(mut input: impl Read) -> Option<Snapshot> {
    let mut window = vec![0; WINDOW];
    let mut metadata = Vec::new();
    let mut groups = Vec::new();
    let mut rows = RowBuilder::default();
    let mut in_rows = false;
    let mut left = 0;
    loop {
        if left == MAX_WINDOW || metadata.len() > MAX_METADATA {
            return None;
        }
        if left == window.len() {
            window.resize(left * 2, 0);
        }
        let n = input.read(&mut window[left..]).ok()?;
        let end = left + n;
        let mut bytes = &window[..end];
        loop {
            if !in_rows {
                let Some(i) = bytes.windows(ROWS.len()).position(|s| s == ROWS) else {
                    // A field name may straddle two reads.
                    let keep = if n == 0 {
                        0
                    } else {
                        bytes.len().min(ROWS.len() - 1)
                    };
                    metadata.extend_from_slice(&bytes[..bytes.len() - keep]);
                    bytes = &bytes[bytes.len() - keep..];
                    break;
                };
                metadata.extend_from_slice(&bytes[..i + ROWS.len()]);
                bytes = &bytes[i + ROWS.len()..];
                in_rows = true;
            }
            if let Some(rest) = bytes.strip_prefix(b"]") {
                groups.push(std::mem::take(&mut rows).finish());
                metadata.push(b']');
                bytes = rest;
                in_rows = false;
                continue;
            }
            let Some(rest) = row(bytes, &mut rows) else {
                // Retry a partial row once its remaining bytes have arrived.
                break;
            };
            bytes = rest;
        }
        left = bytes.len();
        if n == 0 {
            if in_rows || left != 0 {
                return None;
            }
            break;
        }
        window.copy_within(end - left..end, 0);
    }
    // Require the canonical metadata with exactly one empty slot per
    // hunk. An unknown field named "rows" cannot shift rows across hunks.
    let mut s: Snapshot = serde_json::from_slice(&metadata).ok()?;
    if serde_json::to_vec(&s).ok()? != metadata {
        return None;
    }
    let mut groups = groups.into_iter();
    for file in &mut s.patch.files {
        for hunk in &mut file.hunks {
            if !hunk.rows.is_empty() {
                return None;
            }
            hunk.rows = groups.next()?;
        }
    }
    groups.next().is_none().then_some(s)
}

fn coordinate(bytes: &[u8]) -> Option<(Option<u32>, &[u8])> {
    if let Some(rest) = bytes.strip_prefix(b"null") {
        return Some((None, rest));
    }
    let end = bytes.iter().take(11).position(|&b| b == b',')?;
    let digits = &bytes[..end];
    if !matches!(digits.first(), Some(b'0'..=b'9')) || (end > 1 && digits[0] == b'0') {
        return None;
    }
    Some((
        Some(std::str::from_utf8(digits).ok()?.parse().ok()?),
        &bytes[end..],
    ))
}

// Recognize only the exact field order written by PatchRow. Leave string
// escapes, control character rejection and UTF-8 validation to serde_json.
fn row<'a>(mut bytes: &'a [u8], rows: &mut RowBuilder) -> Option<&'a [u8]> {
    if !rows.is_empty() {
        bytes = bytes.strip_prefix(b",")?;
    }
    let (old_line, bytes) = coordinate(bytes.strip_prefix(br#"{"old_line":"#)?)?;
    let (new_line, bytes) = coordinate(bytes.strip_prefix(br#","new_line":"#)?)?;
    let bytes = bytes.strip_prefix(br#","text":"#)?;
    #[derive(serde::Deserialize)]
    struct Text<'a>(#[serde(borrow)] std::borrow::Cow<'a, str>);
    let mut strings = serde_json::Deserializer::from_slice(bytes).into_iter::<Text>();
    let text = strings.next()?.ok()?.0;
    let bytes = bytes[strings.byte_offset()..].strip_prefix(br#","ending":""#)?;
    let (ending, bytes) = if let Some(rest) = bytes.strip_prefix(b"Lf") {
        (LineEnding::Lf, rest)
    } else if let Some(rest) = bytes.strip_prefix(b"CrLf") {
        (LineEnding::CrLf, rest)
    } else {
        (LineEnding::None, bytes.strip_prefix(b"None")?)
    };
    let bytes = bytes.strip_prefix(br#"","kind":""#)?;
    let (kind, bytes) = if let Some(rest) = bytes.strip_prefix(b"Added") {
        (RowKind::Added, rest)
    } else if let Some(rest) = bytes.strip_prefix(b"Removed") {
        (RowKind::Removed, rest)
    } else {
        (RowKind::Context, bytes.strip_prefix(b"Context")?)
    };
    // A short read retries this row. Commit only after the closing brace.
    let rest = bytes.strip_prefix(br#""}"#)?;
    rows.push(old_line, new_line, &text, ending, kind);
    Some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Store, encode_snapshot};
    use diffz_core::patch::{ParseLimits, parse_patch};
    use rusqlite::types::Value;
    use std::io::Write;

    fn fixture() -> Snapshot {
        let patch = parse_patch(
            b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n shared\r\n-old\n+new\n@@ -9 +9 @@\n-x\n+y\n\\ No newline at end of file\ndiff --git a/g b/g\n--- a/g\n+++ b/g\n@@ -1 +1 @@\n-foo\n+bar\n",
            ParseLimits::default(),
        ).unwrap();
        Snapshot::new("resume".into(), patch, None, vec![])
    }

    struct Chunks<'a>(&'a [u8], usize);
    impl Read for Chunks<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.1.min(out.len());
            self.0.read(&mut out[..n])
        }
    }

    #[test]
    fn streamed_rows_match_serde_across_chunk_boundaries() {
        let mut s = fixture();
        s.title = r#"a fake ,"rows":[ and ]} in metadata"#.into();
        s.patch.files[0].hunks[0].rows.make_mut()[1]
            .set_text("a\t\\\"雪😀\n,\"rows\":[{}]\0".into());
        s.patch.files[0].hunks[1].rows.make_mut()[0].set_old_line(Some(u32::MAX));
        let mut empty = s.patch.files[0].hunks[1].clone();
        empty.rows.make_mut().clear();
        s.patch.files[0].hunks.insert(1, empty);
        let json = serde_json::to_vec(&s).unwrap();
        for size in [1, 2, 7, 8, 9, 11, 63, 256, 1024, WINDOW] {
            let decoded = read(Chunks(&json, size)).unwrap();
            assert_eq!(serde_json::to_vec(&decoded).unwrap(), json);
        }
    }

    #[test]
    fn only_complete_arrays_and_valid_coordinates_are_consumed() {
        let json = serde_json::to_string(&fixture()).unwrap();
        assert!(read(json.as_bytes()).is_some());
        for bad in ["01", "-1", "+1", "4294967296", "one", "1.0", "true"] {
            let altered = json.replacen("\"old_line\":1", &format!("\"old_line\":{bad}"), 1);
            assert_ne!(json, altered);
            assert!(read(altered.as_bytes()).is_none(), "{bad}");
        }
        for cut in [1, json.find("new_line").unwrap(), json.len() - 1] {
            assert!(read(&json.as_bytes()[..cut]).is_none());
        }
        let extra = json.replacen(",\"rows\":[", ",\"unknown\":{},\"rows\":[", 1);
        assert!(read(extra.as_bytes()).is_none());
    }

    #[test]
    fn a_long_row_can_span_windows_and_legacy_text_still_loads() {
        let mut s = fixture();
        s.patch.files[0].hunks[0].rows.make_mut()[0].set_text(
            (0..32_000)
                .map(|i| format!("{i:08x}"))
                .collect::<String>()
                .into(),
        );
        let s = Snapshot::new("long".into(), s.patch, None, vec![]);
        let packed = encode_snapshot(&s).unwrap();
        assert!(packed.len() >= 32 * 1024);
        assert_eq!(decode(&packed).unwrap().patch, s.patch);
        let loaded = Store::decode_snapshot(&s.id, Value::Blob(packed), u64::MAX).unwrap();
        assert_eq!(s.patch, loaded.patch);
        let old = serde_json::to_string_pretty(&s).unwrap();
        assert_eq!(
            s.patch,
            Store::decode_snapshot(&s.id, Value::Text(old), u64::MAX)
                .unwrap()
                .patch
        );
    }

    #[test]
    fn oversized_metadata_falls_back_to_the_full_reader() {
        let mut s = fixture();
        s.overview.description = Some((0..160_000).map(|i| format!("{i:08x}")).collect());
        let packed = encode_snapshot(&s).unwrap();
        assert!(packed.len() >= 32 * 1024);
        assert!(decode(&packed).is_none());
        let restored = Store::decode_snapshot(&s.id, Value::Blob(packed), u64::MAX).unwrap();
        assert_eq!(restored.overview.description, s.overview.description);
    }

    #[test]
    fn large_arrays_still_check_identity_and_reopen_budget() {
        let mut s = fixture();
        let h = &mut s.patch.files[0].hunks[0];
        for i in 0..20_000 {
            let mut r = h.rows.at(0).into_owned();
            r.set_text(format!("changed {i}").into());
            h.rows.make_mut().push(r);
        }
        let s = Snapshot::new("large".into(), s.patch, None, vec![]);
        let packed = encode_snapshot(&s).unwrap();
        assert!(packed.len() >= 32 * 1024);
        assert_eq!(decode(&packed).unwrap().patch, s.patch);
        assert!(Store::decode_snapshot(&s.id, Value::Blob(packed.clone()), 512).is_err());
        let altered = serde_json::to_string(&s)
            .unwrap()
            .replacen("changed 13", "altered 13", 1);
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(2));
        encoder.write_all(altered.as_bytes()).unwrap();
        let altered = encoder.finish().unwrap();
        assert!(altered.len() >= 32 * 1024);
        assert_ne!(decode(&altered).unwrap().patch, s.patch);
        assert!(Store::decode_snapshot(&s.id, Value::Blob(altered), u64::MAX).is_err());
        let mut wrong = s.id.clone();
        wrong.0.push('0');
        assert!(Store::decode_snapshot(&wrong, Value::Blob(packed), u64::MAX).is_err());
    }
}
