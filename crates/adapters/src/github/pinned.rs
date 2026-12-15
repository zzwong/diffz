//! One commit with exactly one parent at the base tip has an immutable diff.
//! Fetch it alongside the closing PR query. Only use it for plain text with
//! a complete, matching PR listing and no discussion on either read.
use super::{
    ACCEPT_DIFF, Cancellation, GithubReader, ParseLimits, PrAddress, Result, Value,
    capture::{Capture, Query},
    joined, oid, parse_patch,
};
use diffz_core::{
    domain::RemoteTarget,
    patch::{ChangeKind, ContentKind, FileChange, PatchReport},
};

pub(super) struct Saved {
    pub prior: RemoteTarget,
    pub patch: PatchReport,
    pub single_parent: bool,
}

/// Never send a saved SHA to a host selected from the new request alone.
/// The index narrows the search. Only the verified snapshot binds identity.
pub(super) fn candidate(
    store: &crate::store::Store,
    a: &PrAddress,
    excerpt: Option<diffz_core::provider::ExcerptSink>,
) -> Option<Saved> {
    if a.host != "github.com" || a.number > i32::MAX as u64 {
        return None;
    }
    let snapshot = store
        .github_reopen(&format!("{}/{}", a.owner, a.repo), a.number)
        .ok()??;
    let prior = snapshot.remote?;
    if !prior.provider.is_github()
        || prior.repository.host != a.host
        || !prior.repository.owner.eq_ignore_ascii_case(&a.owner)
        || !prior.repository.name.eq_ignore_ascii_case(&a.repo)
        || prior.pr != a.number
        || prior.compare.is_some()
        || prior.entire.is_some()
        || prior.target_tip != prior.comparison_base
        || !matches!(prior.head.len(), 40 | 64)
        || !prior.head.bytes().all(|b| b.is_ascii_hexdigit())
        || prior.pending_review
        || !snapshot.comments.is_empty()
        || !snapshot.overview.conversation.is_empty()
        || snapshot.overview.decision.is_some()
        || !snapshot.warnings.is_empty()
        || snapshot.origin != "patch-bytes"
        || !matches!(snapshot.patch.files.len(), 1..=100)
        || !snapshot.patch.files.iter().all(plain)
    {
        return None;
    }
    // Never send the UI a second patch or any viewer-specific metadata.
    if snapshot.overview.github_public
        && let Some(send) = excerpt
        && let Some(file) = snapshot.patch.files.first()
        && let Some(path) = file.new_path.as_ref().or(file.old_path.as_ref())
        && let Some(hunk) = file.hunks.first()
        && !hunk.rows.is_empty()
    {
        let mut rows = hunk.rows.iter().take(40).cloned().collect::<Vec<_>>();
        for row in &mut rows {
            if row.text.len() > 512 {
                let end = row.text.floor_char_boundary(512);
                row.text = format!("{}…", &row.text[..end]).into();
            }
        }
        send(diffz_core::provider::SavedExcerpt {
            revision: format!(
                "{}/{} #{} · {}",
                a.owner,
                a.repo,
                a.number,
                &prior.head[..8]
            ),
            path: path.display().chars().take(512).collect(),
            rows,
        });
    }
    Some(Saved {
        prior,
        patch: snapshot.patch,
        single_parent: snapshot.overview.github_single_parent.as_ref() == Some(&snapshot.id),
    })
}

fn plain(file: &FileChange) -> bool {
    file.content == ContentKind::Text
        && !file.hunks.is_empty()
        && matches!(
            file.kind,
            ChangeKind::Modified | ChangeKind::Added | ChangeKind::Deleted
        )
}

fn empty(c: &Capture) -> bool {
    c.no_reviews && c.metadata["comments"] == 0 && c.metadata["review_comments"] == 0
}

impl Capture {
    pub(super) fn matches_target(&self, prior: &RemoteTarget) -> bool {
        let repo = &self.metadata["base"]["repo"];
        self.account == prior.account
            && repo["id"] == prior.repository.id
            && repo["name"] == prior.repository.name
            && repo["owner"]["login"] == prior.repository.owner
            && self.metadata["base"]["sha"] == prior.target_tip
            && self.metadata["head"]["sha"] == prior.head
    }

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

pub(super) fn matches_files(patch: &PatchReport, after: &Value) -> bool {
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
        if !plain(file) || !seen.insert(path) || node["path"] != path || node["changeType"] != kind
        {
            return false;
        }
        // Each hunk contains context + deletions + additions. Subtracting a
        // side's extent gives the other side's edits without rescanning rows.
        let (mut additions, mut deletions) = (0, 0);
        for h in &file.hunks {
            let rows = h.rows.len() as u64;
            if rows < u64::from(h.old_count.max(h.new_count)) {
                return false;
            }
            additions += rows - u64::from(h.old_count);
            deletions += rows - u64::from(h.new_count);
        }
        node["additions"] == additions && node["deletions"] == deletions
    })
}
