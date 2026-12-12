//! A moved anchor can contradict the current listing even when the
//! comment's historical excerpt no longer describes the loaded patch.
use super::{Result, blob, thread};
use crate::placement::{RowConflicts, empty_blob};
use diffz_core::{
    domain::{Side, ThreadComment, same_object_id},
    patch::{ChangeKind, FileChange, PatchReport},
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
    rows: RowConflicts,
}

impl Evidence {
    fn new(path: &str, file: &FileChange, listing: &blob::Listing<'_>, fallback: bool) -> Self {
        let mut evidence = Self::default();
        let Some(entry) = listing.entries.get(path) else {
            // Only a reconstructed patch must have a corresponding listing.
            evidence.file_conflict = fallback;
            evidence.rows = RowConflicts::new(file, None, None);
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
        // A 406 reconstruction already uses this exact text. The listing
        // can still identify an empty blob even without a raw index line.
        let text = if fallback {
            None
        } else {
            entry["patch"].as_str()
        };
        let listed_side = if file.new_path.is_none() {
            Side::Left
        } else {
            Side::Right
        };
        let empty = entry["sha"]
            .as_str()
            .is_some_and(empty_blob)
            .then_some(listed_side);
        evidence.rows = RowConflicts::new(file, text, empty);
        evidence
    }

    fn conflicts(&self, side: Side, start: u32, end: u32) -> bool {
        self.file_conflict
            || (side == Side::Left && self.wrong_source)
            || self.rows.overlaps(side, start, end)
    }
}
