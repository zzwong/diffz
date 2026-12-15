//! Compare the two representations before exposing any file. The ordinary
//! patch parser also accepts mail, incomplete headers and provider fallbacks.
use super::*;
use diffz_core::patch::{ChangeKind, ContentKind, FileChange, is_empty_blob};

pub(super) fn listing(meta: &Value, from: &Oid, to: &Oid) -> ScopeResult<()> {
    let files = meta["files"].as_array().ok_or(Incomplete)?;
    if files.len() >= 300 {
        return Err(Limit);
    }
    let width = from.as_str().len();
    let tree = |c: &Value| pin(&c["commit"]["tree"], width);
    let base = tree(&meta["base_commit"])?;
    let end = match meta["commits"].as_array().and_then(|a| a.last()) {
        Some(last) => tree(last)?,
        None if from == to => base.clone(),
        None => return Err(Incomplete),
    };
    if (base == end) != files.is_empty()
        || tree(&meta["merge_base_commit"])? != base
        || meta
            .get("changed_files")
            .is_some_and(|n| n != files.len() as u64)
    {
        return Err(Unverified);
    }
    let mut paths = HashSet::new();
    let mut removed = HashSet::new();
    for f in files {
        let name = f["filename"].as_str().ok_or(Incomplete)?;
        let previous = &f["previous_filename"];
        let valid = match f["status"].as_str() {
            Some("renamed" | "copied") => previous
                .as_str()
                .is_some_and(|p| !p.is_empty() && p != name),
            Some("added" | "removed" | "modified") => previous.is_null(),
            _ => false,
        };
        let changes = f["additions"]
            .as_u64()
            .and_then(|n| n.checked_add(f["deletions"].as_u64()?))
            .ok_or(Incomplete)?;
        let gone = match f["status"].as_str() {
            Some("removed") => Some(name),
            Some("renamed") => previous.as_str(),
            _ => None,
        };
        if !valid
            || gone.is_some_and(|p| !removed.insert(p))
            || name.is_empty()
            || !paths.insert(name)
            || pin(f, width).is_err()
            || f["changes"] != changes
            || f["truncated"] == true
            || (changes > 0 && !f["patch"].as_str().is_some_and(|p| p.starts_with("@@ -")))
            || (f["status"] == "added" && f["deletions"] != 0)
            || (f["status"] == "removed" && f["additions"] != 0)
        {
            return Err(Unverified);
        }
    }
    Ok(())
}

pub(super) fn check(meta: &Value, bytes: &[u8]) -> ScopeResult<PatchReport> {
    let listing = meta["files"].as_array().ok_or(Incomplete)?;
    let patch = parse_patch(
        bytes,
        ParseLimits {
            max_files: 299,
            ..Default::default()
        },
    )
    .map_err(|_| Unverified)?;
    if patch.files.len() != listing.len() || bytes.is_empty() != listing.is_empty() {
        return Err(Unverified);
    }
    let joined = blob::unique_entries(&patch.files, listing);
    if !joined.blob_conflicts.is_empty() {
        return Err(Unverified);
    }
    let entries = joined.entries;
    let mut raw = std::str::from_utf8(bytes).map_err(|_| Unverified)?;
    for file in &patch.files {
        let path = file.path().utf8().map_err(|_| Unverified)?;
        let entry = entries.get(path).copied().flatten().ok_or(Unverified)?;
        let at = raw.find("\ndiff --git ").map_or(raw.len(), |n| n + 1);
        let (block, rest) = raw.split_at(at);
        raw = rest;
        if !blob::matches_listing(file, entry, false)
            || entry["additions"] != file.additions() as u64
            || entry["deletions"] != file.deletions() as u64
            || !matches_block(file, entry, block)
        {
            return Err(Unverified);
        }
    }
    if !raw.is_empty() {
        return Err(Unverified);
    }
    Ok(patch)
}

fn matches_block(file: &FileChange, entry: &Value, block: &str) -> bool {
    use ChangeKind::*;
    let name = entry["filename"].as_str().unwrap();
    let prev = entry["previous_filename"].as_str().unwrap_or(name);
    let a = quote_path("a/", prev);
    let b = quote_path("b/", name);
    let Some(block) = block.strip_prefix(&format!("diff --git {a} {b}\n")) else {
        return false;
    };
    let left = if file.kind == Added { "/dev/null" } else { &a };
    let right = if file.kind == Deleted {
        "/dev/null"
    } else {
        &b
    };
    let (headers, hunks) = block.split_at(block.find("\n@@ -").map_or(block.len(), |n| n + 1));
    let mut index_mode = false;
    let mut seen = HashSet::new();
    let mut header = |key: &str| seen.insert(key.to_owned());
    for line in headers.lines() {
        let valid = if let Some(index) = line.strip_prefix("index ") {
            index_mode = index.contains(' ');
            header("index") && valid_index(index, file.kind, entry["sha"].as_str().unwrap().len())
        } else if let Some((kind, mode)) = line.rsplit_once(" mode ") {
            header(kind)
                && matches!(mode, "100644" | "100755" | "120000" | "160000")
                && match kind {
                    "new file" => file.kind == Added,
                    "deleted file" => file.kind == Deleted,
                    "old" | "new" => !matches!(file.kind, Added | Deleted),
                    _ => false,
                }
        } else if line.starts_with("similarity index ") {
            header("similarity")
                && matches!(file.kind, Renamed | Copied)
                && file.similarity().is_some()
        } else if line.starts_with("--- ") {
            header("left") && line.trim_end_matches('\t') == format!("--- {left}")
        } else if line.starts_with("+++ ") {
            header("right") && line.trim_end_matches('\t') == format!("+++ {right}")
        } else if line.starts_with("Binary files ") {
            header("binary") && line == format!("Binary files {left} and {right} differ")
        } else if matches!(file.kind, Renamed | Copied) {
            let verb = if file.kind == Renamed {
                "rename"
            } else {
                "copy"
            };
            (line == format!("{verb} from {}", quote_path("", prev)) && header("from"))
                || (line == format!("{verb} to {}", quote_path("", name)) && header("to"))
        } else {
            false
        };
        if !valid {
            return false;
        }
    }
    let moved = matches!(file.kind, Renamed | Copied);
    if seen.contains("from") != moved
        || seen.contains("to") != moved
        || seen.contains("new file") != (file.kind == Added)
        || seen.contains("deleted file") != (file.kind == Deleted)
        // A mode on the index line means both sides exist with that same mode.
        || (index_mode && (matches!(file.kind, Added | Deleted) || seen.contains("old")))
        || seen.contains("old") != seen.contains("new")
        || (seen.contains("old") && file.mode_change().is_none())
        || seen.contains("left") == hunks.is_empty()
        || seen.contains("right") == hunks.is_empty()
        || (seen.contains("binary") && !hunks.is_empty())
    {
        return false;
    }
    if !hunks.is_empty() {
        return file.content != ContentKind::Binary
            && seen.contains("index")
            && entry["patch"].as_str().is_some_and(|text| {
                text.strip_suffix('\n').unwrap_or(text) == hunks.strip_suffix('\n').unwrap_or(hunks)
            })
            && file.similarity() != Some(100)
            && consistent_ranges(file, entry);
    }
    if !entry["patch"].is_null() && entry["patch"] != "" {
        return false;
    }
    if file.content == ContentKind::Binary {
        return seen.contains("index");
    }
    match file.kind {
        Added | Deleted => is_empty_blob(entry["sha"].as_str().unwrap()),
        Modified => file.mode_change().is_some() && !seen.contains("index"),
        Renamed | Copied => file.similarity() == Some(100) && !seen.contains("index"),
    }
}

// Gaps are unchanged context, so they consume the same number of lines on
// both sides. Neither a missing side nor a known empty blob can supply lines.
fn consistent_ranges(file: &FileChange, entry: &Value) -> bool {
    let empty = entry["sha"].as_str().is_some_and(is_empty_blob);
    let no_old = file.old_path.is_none()
        || file.old_oid.as_deref().is_some_and(is_empty_blob)
        || (file.kind == ChangeKind::Deleted && empty);
    let no_new = file.new_path.is_none() || (file.kind != ChangeKind::Deleted && empty);
    let (mut old, mut new) = (0, 0);
    let (mut old_end, mut new_end) = (false, false);
    for h in &file.hunks {
        let a = h.old_start.saturating_sub(u32::from(h.old_count != 0));
        let b = h.new_start.saturating_sub(u32::from(h.new_count != 0));
        if a < old
            || b < new
            || a - old != b - new
            || ((old_end || new_end) && a != old)
            || (no_old && (a != 0 || h.old_count != 0))
            || (no_new && (b != 0 || h.new_count != 0))
            || (h.old_count == 0 && h.new_count == 0)
        {
            return false;
        }
        for row in h.rows.iter() {
            if (old_end && row.old_line().is_some()) || (new_end && row.new_line().is_some()) {
                return false;
            }
            if row.ending == LineEnding::None {
                old_end |= row.old_line().is_some();
                new_end |= row.new_line().is_some();
            }
        }
        old = a + h.old_count;
        new = b + h.new_count;
    }
    if file.content == ContentKind::Submodule {
        return consistent_gitlink(file, entry["sha"].as_str().unwrap());
    }
    // With one side absent the gap check proves we have the entire other
    // side. A modified file can have unseen content outside the hunks.
    if !matches!(file.kind, ChangeKind::Added | ChangeKind::Deleted) {
        return true;
    }
    let sha = entry["sha"].as_str().unwrap();
    let mut bytes = Vec::new();
    for row in file.hunks.iter().flat_map(|h| h.rows.iter()) {
        bytes.extend_from_slice(row.text().as_bytes());
        bytes.extend_from_slice(row.ending.bytes());
    }
    crate::local_git::blob_id(&bytes, sha.len()).eq_ignore_ascii_case(sha)
}

// A gitlink is exactly one line per present side. The listing gives the full
// destination ID (source on deletion); the index can abbreviate either ID.
fn consistent_gitlink(file: &FileChange, listed: &str) -> bool {
    let [hunk] = file.hunks.as_slice() else {
        return false;
    };
    let mut rows = hunk.rows.iter();
    for (old, mode, index) in [
        (true, &file.old_mode, &file.old_oid),
        (false, &file.new_mode, &file.new_oid),
    ] {
        if (old && file.kind == ChangeKind::Added) || (!old && file.kind == ChangeKind::Deleted) {
            continue;
        }
        let Some(row) = rows.next() else { return false };
        let Some(id) = row.text().strip_prefix("Subproject commit ") else {
            return false;
        };
        if mode.as_deref() != Some("160000")
            || row.old_line() != old.then_some(1)
            || row.new_line() != (!old).then_some(1)
            || row.ending.bytes() != b"\n"
            || id.len() != listed.len()
            || Oid::parse(id).is_err()
            || !index
                .as_deref()
                .is_some_and(|prefix| id.starts_with(prefix))
            || ((!old || file.kind == ChangeKind::Deleted) && id != listed)
        {
            return false;
        }
    }
    rows.next().is_none()
}

fn valid_index(line: &str, kind: ChangeKind, width: usize) -> bool {
    let (pair, mode) = line.split_once(' ').unwrap_or((line, ""));
    let Some((old, new)) = pair.split_once("..") else {
        return false;
    };
    let valid = |s: &str, missing: bool| {
        (4..=width).contains(&s.len())
            && s.bytes().all(|b| b.is_ascii_hexdigit())
            && s.bytes().all(|b| b == b'0') == missing
    };
    !line.ends_with(' ')
        && matches!(mode, "" | "100644" | "100755" | "120000" | "160000")
        && old != new
        && valid(old, kind == ChangeKind::Added)
        && valid(new, kind == ChangeKind::Deleted)
}
