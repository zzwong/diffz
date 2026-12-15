//! Parser for counted unified patches. Bad or unsupported input cannot become an empty success.
use crate::domain::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use thiserror::Error;
#[derive(Debug, Clone, Copy)]
pub struct ParseLimits {
    pub max_bytes: usize,
    pub max_files: usize,
    pub max_rows: usize,
    pub max_line_bytes: usize,
}
impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_bytes: 32 * 1024 * 1024,
            max_files: 10_000,
            max_rows: 500_000,
            max_line_bytes: 1024 * 1024,
        }
    }
}
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum PatchError {
    #[error("patch line {line} is malformed: {message}")]
    Malformed { line: usize, message: String },
    #[error("unsupported patch format: {0}")]
    Unsupported(String),
    #[error("patch exceeds safety limit: {0}")]
    Limit(String),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
}
/// What the reader says in place of a binary file's content.
const BINARY_NOTE: &str = "Binary file. diffz does not open binary content.";
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentKind {
    Text,
    Binary,
    Submodule,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowKind {
    Context,
    Added,
    Removed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchRow {
    pub old_line: Option<u32>,
    pub new_line: Option<u32>,
    pub text: std::sync::Arc<str>,
    pub ending: LineEnding,
    pub kind: RowKind,
}
impl PatchRow {
    pub fn number(&self, side: Side) -> Option<u32> {
        match side {
            Side::Left => self.old_line,
            Side::Right => self.new_line,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub old_count: u32,
    pub new_start: u32,
    pub new_count: u32,
    pub section: String,
    #[serde(serialize_with = "crate::domain::serialize_rows")]
    pub rows: Vec<PatchRow>,
}
/// Physical row offsets for the consecutive source lines on one side of a hunk.
/// An inconsistent header or duplicate coordinate cannot prove an anchor.
pub struct SideRows {
    first: u32,
    offsets: Vec<usize>,
}
impl SideRows {
    pub fn index(hunk: &Hunk, side: Side) -> Option<Self> {
        let (first, count) = hunk.extent(side);
        let mut offsets = Vec::new();
        for (i, row) in hunk.rows.iter().enumerate() {
            if let Some(n) = row.number(side) {
                if first.checked_add(offsets.len() as u32)? != n {
                    return None;
                }
                offsets.push(i);
            }
        }
        (offsets.len() == count as usize).then_some(Self { first, offsets })
    }

    pub fn offset(&self, line: u32) -> Option<usize> {
        self.offsets
            .get(line.checked_sub(self.first)? as usize)
            .copied()
    }
}
impl Hunk {
    /// Lines consumed before the first row. A zero-length range names the
    /// preceding line, not the next one (including at the start of a file).
    fn cursors(&self) -> (u32, u32) {
        let before = |start: u32, count| start.saturating_sub(u32::from(count != 0));
        (
            before(self.old_start, self.old_count),
            before(self.new_start, self.new_count),
        )
    }

    fn end_cursors(&self) -> (u32, u32) {
        let (old, new) = self.cursors();
        // The parser rejects overflowing ranges, including in excerpt headers.
        (old + self.old_count, new + self.new_count)
    }

    /// Both cursors must meet at the same row boundary. A run of additions
    /// or removals can leave one cursor unchanged for many rows.
    fn boundary(rows: &[PatchRow], mut at: (u32, u32), end: (u32, u32)) -> Option<usize> {
        for (i, row) in rows.iter().enumerate() {
            if at == end {
                return Some(i);
            }
            if at.0 > end.0 || at.1 > end.1 {
                return None;
            }
            at.0 = row.old_line.unwrap_or(at.0);
            at.1 = row.new_line.unwrap_or(at.1);
        }
        (at == end).then_some(rows.len())
    }

    /// GitHub can stop the comment's unified hunk at the anchor, before
    /// the header counts are exhausted. Locate its start on *both* sides,
    /// then consume exactly the supplied prefix of that sequence of rows.
    pub fn matches_excerpt(&self, excerpt: &str, side: Side, line: u32) -> bool {
        self.matches_excerpt_with_end(excerpt, side, line, &[], |side| self.known_end(side))
    }

    fn known_end(&self, side: Side) -> Option<u32> {
        let row = self.rows.iter().rev().find(|r| r.number(side).is_some())?;
        row.number(side).filter(|_| row.ending == LineEnding::None)
    }

    fn matches_excerpt_with_end(
        &self,
        excerpt: &str,
        side: Side,
        line: u32,
        later: &[Hunk],
        known_end: impl Fn(Side) -> Option<u32>,
    ) -> bool {
        let mut lines = excerpt.split_terminator('\n');
        let Some(header) = lines.next().and_then(|s| hunk_header(s.as_bytes(), 0).ok()) else {
            return false;
        };
        let start = header.cursors();
        let end = header.end_cursors();
        let Some(offset) = Self::boundary(&self.rows, self.cursors(), start) else {
            return false;
        };
        let mut rows = &self.rows[offset..];
        let last = self.end_cursors();
        if end.0 < last.0 || end.1 < last.1 {
            let Some(limit) = Self::boundary(rows, start, end) else {
                return false;
            };
            rows = &rows[..limit];
        } else if end != last
            && (!self.can_continue_to(later, end)
                || (end.0 > last.0 && known_end(Side::Left).is_some_and(|n| end.0 > n))
                || (end.1 > last.1 && known_end(Side::Right).is_some_and(|n| end.1 > n)))
        {
            return false;
        }
        let mut rows = rows.iter();
        let mut anchored = false;
        let mut eof_allowed = false;
        for text in lines {
            if text == "\\ No newline at end of file" && eof_allowed {
                eof_allowed = false;
                continue;
            }
            let Some(row) = rows.next() else { return false };
            let prefix = match row.kind {
                RowKind::Context => ' ',
                RowKind::Removed => '-',
                RowKind::Added => '+',
            };
            let Some(mut source) = text.strip_prefix(prefix) else {
                return false;
            };
            // The last LF can be missing. Only a recorded CRLF allows a
            // terminator CR; a bare CR before Git's EOF marker is source.
            if row.ending == LineEnding::CrLf {
                source = source.strip_suffix('\r').unwrap_or(source);
            }
            if source != &*row.text {
                return false;
            }
            eof_allowed = row.ending == LineEnding::None;
            anchored |= row.number(side) == Some(line);
        }
        anchored
    }

    fn can_continue_to(&self, later: &[Hunk], end: (u32, u32)) -> bool {
        // Skip whole hunks by their headers. Only the hunk containing the
        // endpoint can require inspecting rows. An unseen tail is not EOF.
        let i = later.partition_point(|h| {
            let last = h.end_cursors();
            last.0 <= end.0 && last.1 <= end.1
        });
        let Some(next) = later.get(i) else {
            return true;
        };
        let start = next.cursors();
        if end.0 >= start.0 && end.1 >= start.1 {
            return Self::boundary(&next.rows, start, end).is_some();
        }
        // Omitted context advances both sides together. A range cannot
        // enter the next hunk on one side while still in the gap on the other.
        let prev = later[..i].last().unwrap_or(self).end_cursors();
        end.0 <= start.0 && end.1 <= start.1 && end.0 - prev.0 == end.1 - prev.1
    }

    fn extent(&self, side: Side) -> (u32, u32) {
        match side {
            Side::Left => (self.old_start, self.old_count),
            Side::Right => (self.new_start, self.new_count),
        }
    }
}
/// Ends the header line a hosted patch writes for a file whose lines the provider left out. Such a
/// file has `---`/`+++` headers and no hunks, which otherwise reads as an empty file.
pub const OMITTED_TEXT: &str = "omitted its text";
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub id: FileId,
    pub old_path: Option<RepoPath>,
    pub new_path: Option<RepoPath>,
    pub kind: ChangeKind,
    pub content: ContentKind,
    pub old_mode: Option<String>,
    pub new_mode: Option<String>,
    pub old_oid: Option<String>,
    pub new_oid: Option<String>,
    pub hunks: Vec<Hunk>,
    pub metadata: Vec<String>,
    /// Supplemental evidence must not change the IDs used for drafts and review progress.
    #[serde(default, skip_serializing_if = "ImageProof::omit")]
    pub image_proof: Option<ImageProof>,
}

/// The listing corroborates this file in one frozen snapshot. Bind the side facts too:
/// a header-only patch alone cannot distinguish a modification from an incomplete move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageProof {
    binding: String,
    head_only: bool,
    empty: Option<Side>,
}

impl ImageProof {
    fn omit(proof: &Option<Self>) -> bool {
        proof.is_none() || serializing_identity()
    }

    pub fn new(snapshot: &SnapshotId, file: &FileId, head_only: bool, empty: Option<Side>) -> Self {
        let binding = digest(&[
            b"github-image-v1",
            snapshot.0.as_bytes(),
            file.0.as_bytes(),
            &[u8::from(head_only)],
            empty.map_or("", Side::api).as_bytes(),
        ]);
        Self {
            binding,
            head_only,
            empty,
        }
    }

    pub fn matches(&self, snapshot: &SnapshotId, file: &FileId) -> bool {
        *self == Self::new(snapshot, file, self.head_only, self.empty)
    }

    pub fn empty_on(&self, side: Side) -> bool {
        self.empty == Some(side)
    }
}

/// Git's object IDs for an empty blob, in SHA-1 and SHA-256.
const EMPTY_BLOBS: [&str; 2] = [
    "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
    "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813",
];
/// Only a complete object ID can replace a hosted image read.
pub fn is_empty_blob(oid: &str) -> bool {
    EMPTY_BLOBS.contains(&oid)
}

impl FileChange {
    pub fn path(&self) -> &RepoPath {
        self.new_path
            .as_ref()
            .or(self.old_path.as_ref())
            .expect("parser requires a path")
    }
    /// The fallback patch repeats the new path when a move has no source path.
    /// That placeholder is part of the saved patch, not evidence for a base read.
    pub fn image_path(&self, side: Side) -> Option<&RepoPath> {
        match side {
            Side::Left if self.image_proof.as_ref().is_some_and(|p| p.head_only) => None,
            Side::Left => self.old_path.as_ref(),
            Side::Right => self.new_path.as_ref(),
        }
    }
    pub fn display_path(&self) -> String {
        self.path().display()
    }
    fn header_percent(&self, name: &str) -> Option<u8> {
        let n: u8 = self
            .metadata
            .iter()
            .find_map(|l| l.strip_prefix(name))?
            .trim()
            .strip_suffix('%')?
            .parse()
            .ok()?;
        (n <= 100).then_some(n)
    }
    /// Git's `similarity index`, percent. Read from the kept header lines, not stored apart from
    /// them, so a snapshot's identity does not depend on it.
    pub fn similarity(&self) -> Option<u8> {
        self.header_percent("similarity index ")
    }
    /// Git's `dissimilarity index`, percent, for a file rewritten by a break.
    pub fn dissimilarity(&self) -> Option<u8> {
        self.header_percent("dissimilarity index ")
    }
    /// The path this file came from, when it was renamed or copied.
    pub fn moved_from(&self) -> Option<&RepoPath> {
        match self.kind {
            ChangeKind::Renamed | ChangeKind::Copied => self.old_path.as_ref(),
            _ => None,
        }
    }
    /// The sentence for a file whose text the host left out. The adapters write the header line as
    /// `<N>-line change; <Host> omitted its text` or `<Host> omitted its text`.
    fn omitted_text_note(&self) -> Option<String> {
        let line = self
            .metadata
            .iter()
            .find_map(|l| l.strip_suffix(OMITTED_TEXT))?
            .trim_end();
        let (size, host) = match line.split_once("; ") {
            Some((size, host)) => (Some(size), host),
            None => (None, line),
        };
        let host = if host.is_empty() { "The host" } else { host };
        Some(match size {
            Some(size) => format!("{host} left out the text of this {size}."),
            None => format!("{host} left out the text of this change."),
        })
    }
    /// Whether a file with no hunks is empty on `side`. Git writes no hunk for an empty
    /// file, but hosted patches also drop the hunks of a file whose text the provider left out,
    /// and mark it with [`OMITTED_TEXT`]. An object ID other than the empty blob's also means
    /// there is text.
    pub fn is_empty_on(&self, side: Side) -> bool {
        let oid = match side {
            Side::Left => self.old_oid.as_deref(),
            Side::Right => self.new_oid.as_deref(),
        };
        if let Some(proof) = &self.image_proof {
            // The listing describes only the surviving blob. The verified patch
            // can independently prove either side, including in saved reviews.
            return self.image_path(side).is_some()
                && (proof.empty_on(side) || oid.is_some_and(is_empty_blob));
        }
        if self
            .metadata
            .iter()
            .any(|line| line.ends_with(OMITTED_TEXT))
        {
            return false;
        }
        oid.is_none_or(|oid| {
            let oid = oid.to_ascii_lowercase();
            // Git abbreviates object IDs to at least 4 digits.
            oid.len() >= 4 && EMPTY_BLOBS.iter().any(|empty| empty.starts_with(&oid))
        })
    }
    /// Why the reader has no lines to show for this file, if that is so. Always a plain
    /// sentence: the reader shows it as the file's only content.
    pub fn empty_note(&self) -> Option<String> {
        self.empty_note_with_binary(BINARY_NOTE)
    }

    pub fn mode_change(&self) -> Option<(&str, &str)> {
        let old = self.old_mode.as_deref()?;
        let new = self.new_mode.as_deref()?;
        (old != new).then_some((old, new))
    }

    pub fn mode_change_note(&self) -> Option<String> {
        self.mode_change()
            .map(|(old, new)| format!("The file mode changed ({old} → {new})."))
    }

    /// Use a format-specific explanation without losing a concurrent file mode change.
    pub fn empty_note_with_binary(&self, binary_note: &str) -> Option<String> {
        if !self.hunks.is_empty() {
            return None;
        }
        let with_mode = |note: String| match self.mode_change_note() {
            Some(mode) => format!("{note} {mode}"),
            None => note,
        };
        if self.content == ContentKind::Binary {
            return Some(with_mode(binary_note.into()));
        }
        if self.content == ContentKind::Submodule {
            return Some("Submodule changed.".into());
        }
        if let Some(note) = self.omitted_text_note() {
            return Some(note);
        }
        let similar = self
            .similarity()
            .map_or(String::new(), |n| format!(" ({n}% similar)"));
        let from = self.moved_from().map(RepoPath::display);
        match (self.kind, from) {
            (ChangeKind::Renamed, Some(p)) => Some(with_mode(format!(
                "Renamed from {p}. The contents are unchanged{similar}."
            ))),
            (ChangeKind::Copied, Some(p)) => Some(with_mode(format!(
                "Copied from {p}. The contents are unchanged{similar}."
            ))),
            _ => match (self.mode_change(), self.kind) {
                (Some((old, new)), _) => {
                    Some(format!("Only the file mode changed ({old} → {new})."))
                }
                (None, ChangeKind::Added) if self.is_empty_on(Side::Right) => {
                    Some("Empty file.".into())
                }
                (None, ChangeKind::Deleted) if self.is_empty_on(Side::Left) => {
                    Some("Empty file.".into())
                }
                (None, ChangeKind::Added | ChangeKind::Deleted) => {
                    Some("This file has no text to show.".into())
                }
                _ => None,
            },
        }
    }
    pub fn line(&self, side: Side, line: u32) -> Option<&PatchRow> {
        self.hunks
            .iter()
            .flat_map(|h| &h.rows)
            .find(|r| r.number(side) == Some(line))
    }
    pub fn additions(&self) -> usize {
        self.hunks
            .iter()
            .flat_map(|h| &h.rows)
            .filter(|r| r.kind == RowKind::Added)
            .count()
    }
    pub fn deletions(&self) -> usize {
        self.hunks
            .iter()
            .flat_map(|h| &h.rows)
            .filter(|r| r.kind == RowKind::Removed)
            .count()
    }
    /// The last line on either side can be in a later hunk than the anchor.
    pub fn matches_excerpt(&self, excerpt: &str, side: Side, line: u32) -> bool {
        self.matches_excerpt_with_listing(excerpt, side, line, false)
    }

    /// A verified empty head tightens the bound without rewriting the patch's object IDs.
    pub fn matches_excerpt_with_listing(
        &self,
        excerpt: &str,
        side: Side,
        line: u32,
        empty_head: bool,
    ) -> bool {
        let Some(i) = self.range_hunk(side, line, line) else {
            return false;
        };
        self.hunks[i].matches_excerpt_with_end(excerpt, side, line, &self.hunks[i + 1..], |side| {
            if empty_head && side == Side::Right {
                Some(0)
            } else {
                self.known_end(side)
            }
        })
    }

    fn known_end(&self, side: Side) -> Option<u32> {
        let (path, oid) = match side {
            Side::Left => (&self.old_path, self.old_oid.as_deref()),
            Side::Right => (&self.new_path, self.new_oid.as_deref()),
        };
        if path.is_none() || oid.is_some_and(is_empty_blob) {
            return Some(0);
        }
        self.hunks
            .iter()
            .rev()
            .find(|h| h.extent(side).1 != 0)?
            .known_end(side)
    }

    /// Find a single loaded hunk covering the range, without scanning its rows.
    /// Check its coordinates with `SideRows` before displaying source.
    pub fn range_hunk(&self, side: Side, start: u32, end: u32) -> Option<usize> {
        match side {
            Side::Left if self.old_path.is_none() || self.kind == ChangeKind::Added => return None,
            Side::Right if self.new_path.is_none() || self.kind == ChangeKind::Deleted => {
                return None;
            }
            _ => {}
        }
        if self.content != ContentKind::Text || !valid_comment_range(start, end) {
            return None;
        }
        let mut found = None;
        for (i, hunk) in self.hunks.iter().enumerate() {
            let (first, count) = hunk.extent(side);
            if count == 0 || end < first || start.saturating_sub(first) >= count {
                continue;
            }
            if found.is_some() || start < first || end - first >= count {
                return None;
            }
            found = Some(i);
        }
        found
    }
    pub fn eligible(&self, side: Side, start: u32, end: u32) -> bool {
        if self.content != ContentKind::Text || !valid_comment_range(start, end) {
            return false;
        }
        self.hunks.iter().any(|h| h.covers_range(side, start, end))
    }
}

// Comment ranges include both endpoints and may span a difference of 10,000.
const MAX_COMMENT_LINES: u32 = 10_001;

/// Inclusive bounds shared by full patches and compact draft indexes.
pub fn valid_comment_range(start: u32, end: u32) -> bool {
    start > 0 && start <= end && end - start < MAX_COMMENT_LINES
}

impl Hunk {
    fn covers_range(&self, side: Side, start: u32, end: u32) -> bool {
        let count = (end - start + 1) as usize;
        if self.rows.len() < count {
            return false;
        }
        // A header predicts a physical offset for uninterrupted runs. Check
        // every coordinate before accepting, even on a deserialized patch.
        if let Some(offset) = start.checked_sub(self.extent(side).0)
            && let Some(rows) = self
                .rows
                .get(offset as usize..)
                .and_then(|r| r.get(..count))
            && rows
                .iter()
                .zip(start..=end)
                .all(|(r, n)| r.number(side) == Some(n))
        {
            return true;
        }
        if start == end {
            return self.rows.iter().any(|r| r.number(side) == Some(start));
        }
        self.contains_lines(side, start, end)
    }

    // Interleaved sides can shift any physical offset. Count distinct
    // coordinates in one pass, even for unordered or duplicate rows.
    fn contains_lines(&self, side: Side, start: u32, end: u32) -> bool {
        let mut seen = [0u64; (MAX_COMMENT_LINES as usize).div_ceil(64)];
        let mut missing = end - start + 1;
        for row in &self.rows {
            let Some(n) = row.number(side) else { continue };
            if !(start..=end).contains(&n) {
                continue;
            }
            let offset = (n - start) as usize;
            let bit = 1u64 << (offset % 64);
            let word = &mut seen[offset / 64];
            if *word & bit == 0 {
                *word |= bit;
                missing -= 1;
                if missing == 0 {
                    return true;
                }
            }
        }
        false
    }
}
/// A moved file's two paths with what they share folded away, like a diffstat:
/// `crates/ui/src/{panels.rs → panels/mod.rs}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveLabel {
    pub prefix: String,
    pub old: String,
    pub new: String,
    pub suffix: String,
}
impl MoveLabel {
    pub fn new(old: &str, new: &str) -> Self {
        // Share only whole folders, so a name is never split mid-word.
        let common = old
            .bytes()
            .zip(new.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let cut = old.as_bytes()[..common]
            .iter()
            .rposition(|b| *b == b'/')
            .map_or(0, |i| i + 1);
        let (old_rest, new_rest) = (&old[cut..], &new[cut..]);
        let shared = old_rest
            .bytes()
            .rev()
            .zip(new_rest.bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        // The shared tail starts at its first `/`; a bare shared file name is not folded.
        let tail = &old_rest.as_bytes()[old_rest.len() - shared..];
        let keep = tail
            .iter()
            .position(|b| *b == b'/')
            .map_or(0, |i| shared - i);
        Self {
            prefix: old[..cut].into(),
            old: old_rest[..old_rest.len() - keep].into(),
            new: new_rest[..new_rest.len() - keep].into(),
            suffix: old_rest[old_rest.len() - keep..].into(),
        }
    }
    /// Whether shared parts were folded out, so the changed part needs braces to be read.
    pub fn folded(&self) -> bool {
        !self.prefix.is_empty() || !self.suffix.is_empty()
    }
    /// The whole label as one string, for tooltips and accessibility.
    pub fn plain(&self) -> String {
        let (p, o, n, s) = (&self.prefix, &self.old, &self.new, &self.suffix);
        if self.folded() {
            format!("{p}{{{o} → {n}}}{s}")
        } else {
            format!("{o} → {n}")
        }
    }
}
impl FileChange {
    /// The folded path pair for a renamed or copied file.
    pub fn move_label(&self) -> Option<MoveLabel> {
        let old = self.moved_from()?.display();
        let new = self.new_path.as_ref()?.display();
        (old != new).then(|| MoveLabel::new(&old, &new))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchReport {
    pub files: Vec<FileChange>,
}
fn bad(line: usize, msg: impl Into<String>) -> PatchError {
    PatchError::Malformed {
        line: line + 1,
        message: msg.into(),
    }
}
/// Git adds an LF before the EOF marker, even when the source ends in a bare CR.
/// Move that CR back into the text before discarding the synthetic line ending.
fn mark_no_final_newline(row: &mut PatchRow, line: usize) -> Result<(), PatchError> {
    match row.ending {
        LineEnding::None => return Err(bad(line, "duplicate EOF marker")),
        LineEnding::CrLf => {
            let mut text = String::with_capacity(row.text.len() + 1);
            text.push_str(&row.text);
            text.push('\r');
            row.text = text.into();
        }
        LineEnding::Lf => {}
    }
    row.ending = LineEnding::None;
    Ok(())
}
fn utf8(v: &[u8], line: usize) -> Result<&str, PatchError> {
    std::str::from_utf8(v).map_err(|_| {
        bad(
            line,
            "source bytes are invalid UTF-8; this patch cannot render safely",
        )
    })
}
fn path(v: &[u8], line: usize, strip: bool) -> Result<RepoPath, PatchError> {
    let p = RepoPath::from_git_token(v).map_err(|e| bad(line, e))?;
    if strip {
        p.without_side().map_err(|e| bad(line, e))
    } else {
        Ok(p)
    }
}
fn header_paths(v: &[u8], line: usize) -> Result<(Option<RepoPath>, Option<RepoPath>), PatchError> {
    // Marker/rename paths decide; uncertain headers remain unresolved.
    if v.starts_with(b"\"") {
        let mut esc = false;
        let mut end = None;
        for (i, &b) in v.iter().enumerate().skip(1) {
            if esc {
                esc = false;
                continue;
            }
            if b == b'\\' {
                esc = true
            } else if b == b'"' {
                end = Some(i);
                break;
            }
        }
        if let Some(e) = end
            && v.get(e + 1) == Some(&b' ')
        {
            return Ok((
                Some(path(&v[..=e], line, true)?),
                Some(path(&v[e + 2..], line, true)?),
            ));
        }
        return Err(bad(line, "invalid quoted diff header"));
    }
    let positions: Vec<usize> = v
        .windows(3)
        .enumerate()
        .filter_map(|(i, w)| (w == b" b/").then_some(i))
        .collect();
    if positions.len() == 1 {
        let i = positions[0];
        return Ok((
            Some(path(&v[..i], line, true)?),
            Some(path(&v[i + 1..], line, true)?),
        ));
    }
    Ok((None, None))
}
fn pair(s: &str, line: usize) -> Result<(u32, u32), PatchError> {
    let (a, b) = s.split_once(',').unwrap_or((s, "1"));
    let start = a
        .parse::<u32>()
        .map_err(|_| bad(line, "invalid hunk start"))?;
    let count = b
        .parse::<u32>()
        .map_err(|_| bad(line, "invalid hunk count"))?;
    if count > 0 && (start == 0 || start.checked_add(count).is_none()) {
        return Err(bad(line, "invalid or overflowing hunk range"));
    }
    Ok((start, count))
}
fn hunk_header(v: &[u8], line: usize) -> Result<Hunk, PatchError> {
    let s = utf8(v, line)?;
    let rest = s
        .strip_prefix("@@ -")
        .ok_or_else(|| bad(line, "invalid hunk header"))?;
    let (old, rest) = rest
        .split_once(" +")
        .ok_or_else(|| bad(line, "missing new range"))?;
    let (new, section) = rest
        .split_once(" @@")
        .ok_or_else(|| bad(line, "unclosed hunk header"))?;
    let (old_start, old_count) = pair(old, line)?;
    let (new_start, new_count) = pair(new, line)?;
    Ok(Hunk {
        old_start,
        old_count,
        new_start,
        new_count,
        section: section.trim_start().into(),
        rows: vec![],
    })
}
pub fn parse_patch(bytes: &[u8], limits: ParseLimits) -> Result<PatchReport, PatchError> {
    if bytes.len() > limits.max_bytes {
        return Err(PatchError::Limit("bytes".into()));
    }
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    if lines.last() == Some(&b"".as_slice()) {
        lines.pop();
    }
    for (i, l) in lines.iter().enumerate() {
        if l.len() > limits.max_line_bytes {
            return Err(PatchError::Limit(format!("line {} length", i + 1)));
        }
        if l.starts_with(b"diff --cc ")
            || l.starts_with(b"diff --combined ")
            || l.starts_with(b"@@@ ")
        {
            return Err(PatchError::Unsupported("combined merge diff".into()));
        }
    }
    let mut i = 0;
    let mut files = vec![];
    let mut total_rows = 0;
    let mut seen = HashSet::new();
    while i < lines.len() {
        if !lines[i].starts_with(b"diff --git ") {
            if files.is_empty() {
                i += 1;
                continue;
            }
            if lines[i].is_empty() || lines[i] == b"-- " {
                i += 1;
                continue;
            }
            return Err(bad(i, "unexpected patch trailer"));
        }
        if files.len() >= limits.max_files {
            return Err(PatchError::Limit("file count".into()));
        }
        let (old_path, new_path) = header_paths(&lines[i][11..], i)?;
        let mut f = FileChange {
            id: FileId::default(),
            old_path,
            new_path,
            kind: ChangeKind::Modified,
            content: ContentKind::Text,
            old_mode: None,
            new_mode: None,
            old_oid: None,
            new_oid: None,
            hunks: vec![],
            metadata: vec![],
            image_proof: None,
        };
        i += 1;
        while i < lines.len() && !lines[i].starts_with(b"diff --git ") {
            let l = lines[i];
            if l.starts_with(b"@@ ") {
                let mut h = hunk_header(l, i)?;
                i += 1;
                let (mut old, mut new) = (0u32, 0u32);
                if let Some(prev) = f.hunks.last() {
                    let prev: &Hunk = prev;
                    if h.old_start < prev.old_start.saturating_add(prev.old_count)
                        || h.new_start < prev.new_start.saturating_add(prev.new_count)
                    {
                        return Err(bad(i, "overlapping/out-of-order hunks"));
                    }
                }
                while old < h.old_count || new < h.new_count {
                    if i >= lines.len() {
                        return Err(bad(i, "truncated counted hunk"));
                    }
                    let l = lines[i];
                    if l == b"\\ No newline at end of file" {
                        let last = h
                            .rows
                            .last_mut()
                            .ok_or_else(|| bad(i, "orphan EOF marker"))?;
                        mark_no_final_newline(last, i)?;
                        i += 1;
                        continue;
                    }
                    let (&prefix, text) = l
                        .split_first()
                        .ok_or_else(|| bad(i, "unprefixed empty hunk row"))?;
                    let kind = match prefix {
                        b' ' => RowKind::Context,
                        b'+' => RowKind::Added,
                        b'-' => RowKind::Removed,
                        _ => return Err(bad(i, "unexpected hunk row; count mismatch")),
                    };
                    let old_line = if kind != RowKind::Added {
                        if old >= h.old_count {
                            return Err(bad(i, "too many old-side lines"));
                        }
                        let n = h
                            .old_start
                            .checked_add(old)
                            .ok_or_else(|| bad(i, "line overflow"))?;
                        old += 1;
                        Some(n)
                    } else {
                        None
                    };
                    let new_line = if kind != RowKind::Removed {
                        if new >= h.new_count {
                            return Err(bad(i, "too many new-side lines"));
                        }
                        let n = h
                            .new_start
                            .checked_add(new)
                            .ok_or_else(|| bad(i, "line overflow"))?;
                        new += 1;
                        Some(n)
                    } else {
                        None
                    };
                    let (text, ending) = if text.ends_with(b"\r") {
                        (&text[..text.len() - 1], LineEnding::CrLf)
                    } else {
                        (text, LineEnding::Lf)
                    };
                    total_rows += 1;
                    if total_rows > limits.max_rows {
                        return Err(PatchError::Limit("source row count".into()));
                    }
                    h.rows.push(PatchRow {
                        old_line,
                        new_line,
                        text: utf8(text, i)?.into(),
                        ending,
                        kind,
                    });
                    i += 1;
                }
                if i < lines.len() && lines[i] == b"\\ No newline at end of file" {
                    let last = h
                        .rows
                        .last_mut()
                        .ok_or_else(|| bad(i, "orphan EOF marker"))?;
                    mark_no_final_newline(last, i)?;
                    i += 1;
                }
                f.hunks.push(h);
                continue;
            }
            if !f.hunks.is_empty() {
                if l.is_empty() {
                    i += 1;
                    continue;
                }
                if l == b"-- " {
                    i = lines.len();
                    break;
                }
                return Err(bad(i, "unexpected text after counted hunk"));
            }
            if let Some(v) = l.strip_prefix(b"--- ") {
                let v = v.split(|b| *b == b'\t').next().unwrap_or(v);
                f.old_path = if v == b"/dev/null" {
                    None
                } else {
                    Some(path(v, i, true)?)
                };
            } else if let Some(v) = l.strip_prefix(b"+++ ") {
                let v = v.split(|b| *b == b'\t').next().unwrap_or(v);
                f.new_path = if v == b"/dev/null" {
                    None
                } else {
                    Some(path(v, i, true)?)
                };
            } else if let Some(v) = l.strip_prefix(b"rename from ") {
                f.old_path = Some(path(v, i, false)?);
                f.kind = ChangeKind::Renamed;
            } else if let Some(v) = l.strip_prefix(b"rename to ") {
                f.new_path = Some(path(v, i, false)?);
                f.kind = ChangeKind::Renamed;
            } else if let Some(v) = l.strip_prefix(b"copy from ") {
                f.old_path = Some(path(v, i, false)?);
                f.kind = ChangeKind::Copied;
            } else if let Some(v) = l.strip_prefix(b"copy to ") {
                f.new_path = Some(path(v, i, false)?);
                f.kind = ChangeKind::Copied;
            } else if let Some(v) = l.strip_prefix(b"new file mode ") {
                f.new_mode = Some(utf8(v, i)?.into());
                f.kind = ChangeKind::Added;
                f.old_path = None;
            } else if let Some(v) = l.strip_prefix(b"deleted file mode ") {
                f.old_mode = Some(utf8(v, i)?.into());
                f.kind = ChangeKind::Deleted;
                f.new_path = None;
            } else if let Some(v) = l.strip_prefix(b"old mode ") {
                f.old_mode = Some(utf8(v, i)?.into());
            } else if let Some(v) = l.strip_prefix(b"new mode ") {
                f.new_mode = Some(utf8(v, i)?.into());
            } else if l.starts_with(b"Binary files ") || l == b"GIT binary patch" {
                f.content = ContentKind::Binary;
            } else if let Some(v) = l.strip_prefix(b"index ") {
                let s = utf8(v, i)?;
                let mut it = s.split_whitespace();
                if let Some((a, b)) = it.next().and_then(|p| p.split_once("..")) {
                    f.old_oid = Some(a.into());
                    f.new_oid = Some(b.into());
                }
                if let Some(mode) = it.next() {
                    f.old_mode = Some(mode.into());
                    f.new_mode = Some(mode.into());
                }
            } else if !l.is_empty() {
                f.metadata.push(utf8(l, i)?.into());
            }
            i += 1;
        }
        if f.old_path.is_none() && f.new_path.is_none() {
            return Err(bad(i, "file has no unambiguous path"));
        }
        if f.old_mode.as_deref() == Some("160000") || f.new_mode.as_deref() == Some("160000") {
            f.content = ContentKind::Submodule;
        }
        if f.kind == ChangeKind::Added {
            f.old_path = None
        }
        if f.kind == ChangeKind::Deleted {
            f.new_path = None
        }
        let a = f.old_path.as_ref().map_or(b"".as_slice(), RepoPath::bytes);
        let b = f.new_path.as_ref().map_or(b"".as_slice(), RepoPath::bytes);
        f.id = FileId(digest(&[b"file-v1", a, b]));
        if !seen.insert(f.id.clone()) {
            return Err(bad(i, "duplicate file change"));
        }
        files.push(f);
    }
    if files.is_empty() && !bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(PatchError::Unsupported(
            "Git unified file headers are missing".into(),
        ));
    }
    Ok(PatchReport { files })
}
