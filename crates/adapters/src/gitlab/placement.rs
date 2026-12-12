//! GitLab's line codes identify paths and positions, not the text in those
//! positions. Keep contradictions from the current file list through reopen.
use crate::placement::RowConflicts;
use diffz_core::{
    domain::{Side, ThreadComment},
    patch::{ChangeKind, FileChange},
};
use serde_json::Value;
use std::{
    cell::OnceCell,
    collections::{BTreeMap, HashMap},
};

pub(super) fn check(
    comments: &mut [ThreadComment],
    files: &[FileChange],
    listed: &BTreeMap<&str, &Value>,
) {
    let mut destinations = HashMap::new();
    let mut sources = HashMap::new();
    for file in files {
        let Ok(path) = file.path().utf8() else {
            continue;
        };
        destinations
            .entry(path)
            .and_modify(|v| *v = None)
            .or_insert(Some((file, OnceCell::new())));
        if let Some(old) = file.old_path.as_ref().and_then(|p| p.utf8().ok()) {
            sources
                .entry(old)
                .and_modify(|v| *v = None)
                .or_insert(Some(path));
        }
    }
    for comment in comments {
        let (Some(side), Some(line), Some(refs)) =
            (comment.side, comment.line, &comment.gitlab_refs)
        else {
            continue;
        };
        // A copy may share its source with another change. Only fall back to
        // the source alone when the position omits the destination and the
        // source identifies exactly one change.
        let path = match side {
            Side::Right => Some(comment.path.as_str()),
            Side::Left => refs
                .other_path
                .as_deref()
                .or_else(|| sources.get(comment.path.as_str()).copied().flatten()),
        };
        let Some((&path, Some((file, cache)))) = path.and_then(|p| destinations.get_key_value(p))
        else {
            comment.side = None;
            continue;
        };
        let rows = cache.get_or_init(|| {
            let entry = listed.get(path)?;
            compatible(file, entry).then(|| RowConflicts::new(file, entry["diff"].as_str(), None))
        });
        if rows.as_ref().is_none_or(|rows| {
            rows.overlaps(side, comment.start_line.unwrap_or(line), line)
                || refs
                    .removed_start_line
                    .is_some_and(|n| rows.overlaps(Side::Left, n, n))
        }) {
            comment.side = None;
        }
    }
}

fn compatible(file: &FileChange, entry: &Value) -> bool {
    // GitLab repeats the surviving path for additions and deletions. The
    // coverage check may have matched only one name, not the whole pair.
    for (key, path) in [("old_path", &file.old_path), ("new_path", &file.new_path)] {
        if let Some(name) = entry[key].as_str()
            && path.as_ref().unwrap_or_else(|| file.path()).bytes() != name.as_bytes()
        {
            return false;
        }
    }
    let matches = |key: &str, expected| entry[key].as_bool().is_none_or(|flag| flag == expected);
    if !matches("new_file", file.old_path.is_none())
        || !matches("deleted_file", file.new_path.is_none())
    {
        return false;
    }
    // Distinct paths without extended headers cannot distinguish a copy
    // from a rename. Do not infer either status from a missing flag.
    if file.kind == ChangeKind::Modified
        && file.old_path.is_some()
        && file.new_path.is_some()
        && file.old_path != file.new_path
    {
        return matches("renamed_file", true) && matches("copied_file", false)
            || matches("renamed_file", false) && matches("copied_file", true);
    }
    matches("renamed_file", file.kind == ChangeKind::Renamed)
        && matches("copied_file", file.kind == ChangeKind::Copied)
}
