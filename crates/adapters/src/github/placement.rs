//! A moved anchor can contradict the current listing even when the
//! comment's historical excerpt no longer describes the loaded patch.
use super::{Result, blob, thread};
use diffz_core::{
    domain::{Side, ThreadComment, same_object_id},
    patch::{ChangeKind, FileChange, ParseLimits, PatchReport, parse_patch},
};
use serde_json::Value;
use std::{cell::OnceCell, collections::HashMap};

pub(super) fn checked_threads(
    notes: &[Value],
    patch: &PatchReport,
    listing: &blob::Listing<'_>,
    fallback: bool,
) -> Result<Vec<ThreadComment>> {
    let mut files = HashMap::new();
    for file in &patch.files {
        if let Ok(path) = file.path().utf8() {
            files
                .entry(path)
                .and_modify(|slot| *slot = None)
                .or_insert(Some((file, OnceCell::new())));
        }
    }
    notes
        .iter()
        .map(|v| {
            let mut comment = thread(v)?;
            let (Some(side), Some(line)) = (comment.side, comment.line) else {
                return Ok(comment);
            };
            let path = comment.path.as_str();
            let Some(Some((file, cache))) = files.get(path) else {
                comment.side = None;
                return Ok(comment);
            };
            let evidence = cache.get_or_init(|| Evidence::new(path, file, listing, fallback));
            // GitHub updates the anchor after a push but keeps the original hunk.
            // Even when the line stays put, the hunk boundaries can change.
            let original = v["original_line"].as_u64() == Some(u64::from(line))
                && v["original_commit_id"]
                    .as_str()
                    .is_some_and(|id| same_object_id(id, &comment.commit_id));
            if evidence.conflicts(side, comment.start_line.unwrap_or(line), line)
                || (original
                    && !v["diff_hunk"].is_null()
                    && !v["diff_hunk"].as_str().is_some_and(|text| {
                        file.matches_excerpt_with_listing(text, side, line, evidence.empty_head)
                    }))
            {
                // Keep the negative result through save and resume, not the supplied code.
                comment.side = None;
            }
            Ok(comment)
        })
        .collect()
}

#[derive(Default)]
struct Evidence {
    file_conflict: bool,
    wrong_source: bool,
    empty_head: bool,
    left: Vec<u32>,
    right: Vec<u32>,
}

impl Evidence {
    fn new(path: &str, file: &FileChange, listing: &blob::Listing<'_>, fallback: bool) -> Self {
        let mut evidence = Self::default();
        let Some(entry) = listing.entries.get(path) else {
            // Only a reconstructed patch must have a corresponding listing.
            evidence.file_conflict = fallback;
            return evidence;
        };
        let Some(entry) = entry else {
            evidence.file_conflict = true;
            return evidence;
        };
        let status = entry["status"].as_str();
        let previous = entry["previous_filename"]
            .as_str()
            .filter(|s| !s.is_empty());
        // A fallback move without a source is represented as a modification.
        // The listed destination is real, but its synthetic old path is not.
        let head_only = fallback
            && matches!(status, Some("renamed" | "copied"))
            && previous.is_none_or(|p| p == path);
        // Without extended headers a move has two distinct paths but no
        // evidence to distinguish a copy from a rename.
        let unclassified_move = file.kind == ChangeKind::Modified
            && file.old_path.is_some()
            && file.new_path.is_some()
            && file.old_path != file.new_path;
        let compatible = match status {
            None | Some("") => true,
            Some("removed") => file.new_path.is_none(),
            Some("added") => file.old_path.is_none() && previous.is_none(),
            Some("modified") => file.kind == ChangeKind::Modified && file.old_path == file.new_path,
            Some("renamed") => file.kind == ChangeKind::Renamed || unclassified_move || head_only,
            Some("copied") => file.kind == ChangeKind::Copied || unclassified_move || head_only,
            _ => false,
        };
        if !compatible || listing.blob_conflicts.contains(path) {
            evidence.file_conflict = true;
            return evidence;
        }
        evidence.wrong_source = head_only
            || (matches!(status, Some("renamed" | "copied")) && file.old_path == file.new_path)
            || previous.is_some_and(|p| {
                file.old_path
                    .as_ref()
                    .is_none_or(|old| old.bytes() != p.as_bytes())
            });
        evidence.empty_head = blob::empty_head(file, listing);
        // A 406 reconstruction already uses this exact text. Otherwise compare
        // only counted rows, never hunk boundaries or amounts of context.
        if !fallback
            && let Some(text) = entry["patch"].as_str()
            && text.starts_with("@@ ")
            && text.len() <= ParseLimits::default().max_bytes
            && let Ok(listed) = parse_patch(
                format!("diff --git a/f b/f\n{text}").as_bytes(),
                ParseLimits::default(),
            )
            && let [current] = listed.files.as_slice()
        {
            evidence.left = disagreements(file, current, Side::Left);
            evidence.right = disagreements(file, current, Side::Right);
        }
        evidence
    }

    fn conflicts(&self, side: Side, start: u32, end: u32) -> bool {
        let lines = match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        };
        self.file_conflict
            || (side == Side::Left && self.wrong_source)
            || lines
                .get(lines.partition_point(|&n| n < start))
                .is_some_and(|&n| n <= end)
    }
}

// Both parsers enforce increasing coordinates. Merge once per side and
// keep only the disagreements, so even overlapping ranges need no row scan.
fn disagreements(raw: &FileChange, listed: &FileChange, side: Side) -> Vec<u32> {
    fn lines(file: &FileChange, side: Side) -> impl Iterator<Item = (u32, &str)> {
        file.hunks
            .iter()
            .flat_map(|h| &h.rows)
            .filter_map(move |row| Some((row.number(side)?, row.text.as_ref())))
    }
    let mut other = lines(listed, side).peekable();
    let mut conflicts = Vec::new();
    for (line, text) in lines(raw, side) {
        while other.next_if(|&(n, _)| n < line).is_some() {}
        if let Some((_, expected)) = other.next_if(|&(n, _)| n == line)
            && text != expected
        {
            conflicts.push(line);
        }
    }
    conflicts
}
