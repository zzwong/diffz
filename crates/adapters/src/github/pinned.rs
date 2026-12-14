//! One commit with exactly one parent at the base tip has an immutable diff.
//! Fetch it alongside the closing PR query. Only use it for plain text with
//! a complete, matching PR listing and no discussion on either read.
use super::{
    ACCEPT_DIFF, Cancellation, GithubReader, ParseLimits, PrAddress, Result, Value,
    capture::{Capture, Query},
    joined, oid, parse_patch,
};
use diffz_core::patch::{ChangeKind, ContentKind, PatchReport};

fn empty(c: &Capture) -> bool {
    c.no_reviews && c.metadata["comments"] == 0 && c.metadata["review_comments"] == 0
}

impl Capture {
    pub(super) fn can_pin(&self) -> bool {
        self.single_commit
            && empty(self)
            && matches!(self.metadata["changed_files"].as_u64(), Some(1..=100))
    }
}

impl GithubReader {
    pub(super) fn pinned_patch(
        &self,
        a: &PrAddress,
        start: &Capture,
        cancel: &Cancellation,
    ) -> Result<Option<(PatchReport, Capture)>> {
        let before = &start.metadata;
        let head = oid(before, "/head/sha")?;
        let endpoint = format!("repos/{}/{}/commits/{head}", a.owner, a.repo);
        let (raw, closing) = std::thread::scope(|s| {
            let diff = s.spawn(|| {
                self.request(&a.host, &endpoint, "GET", None, ACCEPT_DIFF, cancel.clone())
            });
            let closing = self.capture(a, Query::CloseWithFiles, cancel.clone());
            (joined(diff), closing)
        });
        // An incomplete proof falls through to the ordinary PR-number reads,
        // still bracketed by the original opening and a fresh closing check.
        let Some(end) = closing else { return Ok(None) };
        if end.account != start.account {
            return Err("the GitHub account changed while the snapshot was captured".into());
        }
        let after = &end.metadata;
        if !empty(&end)
            || before["base"] != after["base"]
            || before["head"] != after["head"]
            || before["changed_files"] != after["changed_files"]
        {
            return Ok(None);
        }
        let Ok(raw) = raw else { return Ok(None) };
        if raw.status != 200 {
            return Ok(None);
        }
        let Ok(patch) = parse_patch(&raw.body, ParseLimits::default()) else {
            return Ok(None);
        };
        drop(raw);
        if !matches_files(&patch, after) {
            return Ok(None);
        }
        Ok(Some((patch, end)))
    }
}

fn matches_files(patch: &PatchReport, after: &Value) -> bool {
    let listing = &after["files"];
    let Some(nodes) = listing["nodes"].as_array() else {
        return false;
    };
    if listing["pageInfo"]["hasNextPage"] != false
        || listing["totalCount"] != after["changed_files"]
        || nodes.len() != patch.files.len()
        || Some(nodes.len() as u64) != after["changed_files"].as_u64()
    {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    patch.files.iter().zip(nodes).all(|(file, node)| {
        let Ok(path) = file.path().utf8() else {
            return false;
        };
        // Renames, images, and header-only changes need REST listing evidence.
        let kind = match file.kind {
            ChangeKind::Modified => "MODIFIED",
            ChangeKind::Added => "ADDED",
            ChangeKind::Deleted => "DELETED",
            _ => return false,
        };
        if file.content != ContentKind::Text
            || file.hunks.is_empty()
            || !seen.insert(path)
            || node["path"] != path
            || node["changeType"] != kind
        {
            return false;
        }
        // Each hunk contains context + deletions + additions. Subtracting a
        // side's extent gives the other side's edits without rescanning rows.
        let (mut additions, mut deletions) = (0, 0);
        for h in &file.hunks {
            let rows = h.rows.len() as u64;
            additions += rows - u64::from(h.old_count);
            deletions += rows - u64::from(h.new_count);
        }
        node["additions"] == additions && node["deletions"] == deletions
    })
}
