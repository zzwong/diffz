//! Raw contents at a frozen PR revision. Never use links from the files response.
use super::{GithubReader, PrAddress, decode_http, encode_path};
use crate::process::Runner;
use diffz_core::{
    domain::{RemoteTarget, Side, Snapshot},
    media::Budget,
    patch::{ChangeKind, ContentKind, FileChange, ImageProof, is_empty_blob},
    provider::Cancellation,
    revisions::{BlobRead, github_image_entry},
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Listing<'a> {
    pub(super) entries: HashMap<&'a str, Option<&'a Value>>,
    pub(super) blob_conflicts: HashSet<&'a str>,
}

/// A path must identify one entry on both sides of the join.
pub(super) fn unique_entries<'a>(patch: &[FileChange], listing: &'a [Value]) -> Listing<'a> {
    let mut entries = HashMap::new();
    for entry in listing {
        if let Some(name) = entry["filename"].as_str() {
            entries
                .entry(name)
                .and_modify(|e| *e = None)
                .or_insert(Some(entry));
        }
    }
    let mut seen = HashSet::new();
    let mut blob_conflicts = HashSet::new();
    for file in patch {
        let Ok(name) = file.path().utf8() else {
            continue;
        };
        if !seen.insert(name) {
            entries.remove(name);
            blob_conflicts.remove(name);
        } else if let Some((&path, Some(entry))) = entries.get_key_value(name)
            && entry["sha"] != ""
            // A text patch can name /dev/null without a deleted mode header.
            && conflicting_blob(file, entry, file.new_path.is_none())
        {
            blob_conflicts.insert(path);
        }
    }
    Listing {
        entries,
        blob_conflicts,
    }
}

pub(super) fn empty_head(file: &FileChange, listing: &Listing<'_>) -> bool {
    let Ok(name) = file.path().utf8() else {
        return false;
    };
    let Some(Some(entry)) = listing.entries.get(name) else {
        return false;
    };
    // A removal lists the base blob. Unlike an image read, a text anchor
    // also needs the original path, even in the per-file fallback.
    if file.new_path.is_none()
        || !entry["sha"].as_str().is_some_and(is_empty_blob)
        || !matches_listing(file, entry, false)
        || entry["additions"].as_u64() != Some(0)
    {
        return false;
    }
    // Even omitted context would leave lines in the head. Check the counted
    // ranges rather than rescanning all removed rows for every comment.
    let mut deleted = 0u64;
    for h in &file.hunks {
        if h.new_start != 0 || h.new_count != 0 || u64::from(h.old_start) != deleted + 1 {
            return false;
        }
        deleted += u64::from(h.old_count);
    }
    entry["deletions"].as_u64() == Some(deleted)
        && (entry.get("changes").is_none() || entry["changes"].as_u64() == Some(deleted))
}

/// A saved patch alone cannot establish that GitHub listed the same paths.
pub(super) fn match_images(snapshot: &mut Snapshot, listing: &Listing<'_>, fallback: bool) {
    for file in &mut snapshot.patch.files {
        let Ok(name) = file.path().utf8() else {
            continue;
        };
        let Some(Some(entry)) = listing.entries.get(name) else {
            continue;
        };
        if !github_image_entry(file) || !matches_listing(file, entry, fallback) {
            continue;
        }
        // Zero changed lines can also mean a pure move or mode change. Only
        // the raw bytes can establish the format of a header-only candidate.
        let candidate = if fallback {
            entry["patch"].is_null()
                && entry["changes"].as_u64() == Some(0)
                && ["additions", "deletions"]
                    .iter()
                    .all(|k| entry[k].is_null() || entry[k].as_u64() == Some(0))
        } else {
            file.content == ContentKind::Binary
        };
        if !candidate {
            continue;
        }
        let head_only = file.kind == ChangeKind::Modified && entry["status"] != "modified";
        let empty = if entry["sha"].as_str().is_some_and(is_empty_blob) {
            // A missing previous path says nothing about the listed head.
            Some(if file.kind == ChangeKind::Deleted {
                Side::Left
            } else {
                Side::Right
            })
        } else {
            None
        };
        file.image_proof = Some(ImageProof::new(&snapshot.id, &file.id, head_only, empty));
    }
}

fn conflicting_blob(file: &FileChange, entry: &Value, deleted: bool) -> bool {
    // The listing names the surviving blob, or the old one for a deletion.
    let oid = if deleted {
        &file.old_oid
    } else {
        &file.new_oid
    };
    let (Some(oid), Some(sha)) = (oid, entry["sha"].as_str()) else {
        return false;
    };
    !sha.get(..oid.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(oid))
}

pub(super) fn matches_listing(file: &FileChange, entry: &Value, fallback: bool) -> bool {
    if conflicting_blob(file, entry, file.kind == ChangeKind::Deleted) {
        return false;
    }
    let previous = &entry["previous_filename"];
    match (file.kind, entry["status"].as_str()) {
        (ChangeKind::Renamed, Some("renamed")) | (ChangeKind::Copied, Some("copied")) => file
            .old_path
            .as_ref()
            .is_some_and(|old| old != file.path() && old.utf8().is_ok_and(|p| previous == p)),
        (ChangeKind::Modified, Some("renamed" | "copied")) => {
            fallback
                && file.old_path == file.new_path
                && (previous.is_null() || previous == "" || *previous == entry["filename"])
        }
        (ChangeKind::Modified, Some("modified")) => {
            previous.is_null() && file.old_path == file.new_path
        }
        (ChangeKind::Added, Some("added")) | (ChangeKind::Deleted, Some("removed")) => {
            previous.is_null()
        }
        _ => false,
    }
}

fn endpoint(target: &RemoteTarget, file: &FileChange, side: Side) -> Option<String> {
    let address = PrAddress::from_target(target);
    let url = format!(
        "https://{}/{}/{}/pull/{}",
        address.host, address.owner, address.repo, address.number
    );
    if PrAddress::parse(&url).ok()? != address || address.host.starts_with('-') {
        return None;
    }
    let path = file.image_path(side)?;
    let revision = match side {
        Side::Left => &target.comparison_base,
        Side::Right => &target.head,
    };
    // Fork commits are addressed by SHA in the PR repository too. Do not fall back
    // to a branch or the fork if the repository can no longer resolve the commit.
    Some(format!(
        "repos/{}/{}/contents/{}?ref={revision}",
        address.owner,
        address.repo,
        encode_path(path.utf8().ok()?)
    ))
}

// A login page or API error is not a file, even behind a successful HTTP status.
fn error_document(headers: &str, body: &[u8]) -> bool {
    // A proxy may strip the media type or label a metadata object as raw.
    let body = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
    let first = body.iter().find(|b| !b.is_ascii_whitespace());
    if matches!(first, Some(b'{' | b'[' | b'<'))
        || (matches!(first, Some(b'"' | b'-' | b'0'..=b'9' | b't' | b'f' | b'n'))
            && serde_json::from_slice::<&serde_json::value::RawValue>(body).is_ok())
    {
        return true;
    }
    headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .any(|(name, value)| {
            if !name.eq_ignore_ascii_case("content-type") {
                return false;
            }
            let mime = value
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            mime == "text/html"
                || mime.ends_with("/json")
                || (mime.ends_with("+json")
                    && !matches!(
                        mime.as_str(),
                        "application/vnd.github.raw+json" | "application/vnd.github.v3.raw+json"
                    ))
        })
}

impl GithubReader {
    pub(super) fn image_blob(
        &self,
        target: &RemoteTarget,
        file: &FileChange,
        side: Side,
        cap: u64,
        cancel: Cancellation,
    ) -> BlobRead {
        let Some(endpoint) = endpoint(target, file, side) else {
            return BlobRead::Unavailable("Cannot verify this image in the pull request.".into());
        };
        let failed = || BlobRead::Unavailable("GitHub could not return the image.".into());
        let Ok(mut request) = self.api_command(
            &target.repository.host,
            &endpoint,
            "GET",
            "Accept: application/vnd.github.raw+json",
        ) else {
            return failed();
        };
        // --include puts the HTTP headers in the same pipe. Refuse a complete body
        // over the cap too, but never infer the size of a terminated response.
        let cap = cap.min(Budget::default().source_bytes);
        request.stdout_limit = cap as usize + 64 * 1024;
        let permit = match self.budget.acquire(
            &target.repository.host,
            &endpoint,
            &cancel,
            &mut request.deadline,
        ) {
            Ok(p) => p,
            Err(_) if cancel.cancelled() => return BlobRead::Cancelled,
            Err(e) => return BlobRead::Unavailable(e.to_string()),
        };
        let output = match Runner::run_capped(request, cancel.clone()) {
            _ if cancel.cancelled() => return BlobRead::Cancelled,
            Ok(None) => {
                return BlobRead::Unavailable(
                    "The GitHub response is too large to preview.".into(),
                );
            }
            Err(_) => return failed(),
            Ok(Some(output)) => output,
        };
        // gh diagnostics can contain response data. Only use the status, never stderr.
        let Ok(response) = decode_http(&output.stdout) else {
            return failed();
        };
        if let Err(e) = permit.observe(&response) {
            return BlobRead::Unavailable(e.to_string());
        }
        match response.status {
            401 | 403 => BlobRead::Unavailable("GitHub denied access to this image.".into()),
            404 => {
                BlobRead::Unavailable("GitHub could not find this image at this revision.".into())
            }
            413 => BlobRead::Unavailable("GitHub reports that this file is too large.".into()),
            200 if output.status.success()
                && !error_document(&response.headers, &response.body) =>
            {
                let bytes = response.body.len() as u64;
                if bytes > cap {
                    BlobRead::TooLarge { bytes }
                } else {
                    BlobRead::Bytes(response.body)
                }
            }
            _ => failed(),
        }
    }
}
