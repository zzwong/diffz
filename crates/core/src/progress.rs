//! A mark belongs to a change in one review, not to a path across reviews.
use crate::{
    domain::{FileId, LocalCapture, Preferences, ProviderId, Side, Snapshot, SnapshotId, digest},
    patch::{ContentKind, FileChange},
    revisions::lacks_side,
};
use std::collections::HashMap;

fn same_review(old: &Snapshot, new: &Snapshot, same_request: bool) -> bool {
    match (&old.remote, &new.remote) {
        (Some(a), Some(b)) => {
            a.provider == b.provider
                && a.repository == b.repository
                && a.account == b.account
                && a.pr == b.pr
                && a.compare == b.compare
                && a.entire == b.entire
                && if a.provider == ProviderId::ENTIRE {
                    a.entire.is_some()
                } else {
                    a.pr != 0 || a.compare.is_some()
                }
        }
        (None, None) => match (&old.local, &new.local) {
            // The Git origin names resolved commits, not the requested ref pair.
            (Some(a), Some(b)) => {
                a.root == b.root
                    && a.capture == b.capture
                    && (a.capture != LocalCapture::Compare || same_request)
            }
            (None, None) => {
                old.origin == new.origin
                    && (old.origin.starts_with("patch:") || old.origin.starts_with("fixture:"))
            }
            _ => false,
        },
        _ => false,
    }
}

fn object(file: &FileChange, side: Side) -> Option<&str> {
    if lacks_side(file, side) {
        return Some("");
    }
    let oid = match side {
        Side::Left => file.old_oid.as_deref()?,
        Side::Right => file.new_oid.as_deref()?,
    };
    (matches!(oid.len(), 40 | 64)
        && oid.bytes().all(|b| b.is_ascii_hexdigit())
        && oid.bytes().any(|b| b != b'0'))
    .then_some(oid)
}

fn fingerprint(file: &FileChange) -> Option<String> {
    // Hosted patches can omit a text diff. Neither an empty hunk list nor a
    // binary size is evidence that the contents stayed the same.
    let objects =
        if file.content != ContentKind::Text || !file.hunks.iter().any(|h| !h.rows.is_empty()) {
            Some((object(file, Side::Left)?, object(file, Side::Right)?))
        } else {
            None
        };
    let change = serde_json::to_vec(&(
        file.kind,
        file.content,
        &file.old_mode,
        &file.new_mode,
        &file.hunks,
        objects,
    ))
    .expect("patch data serializes");
    Some(digest(&[&change]))
}

/// Compute comparisons off the UI thread. Read marks only at acceptance: the
/// reviewer can still mark or unmark files while the offer is on screen.
pub struct RevisionProgress {
    from: SnapshotId,
    unchanged: HashMap<FileId, bool>,
}

impl RevisionProgress {
    pub fn compare(old: &Snapshot, new: &Snapshot, same_request: bool) -> Option<Self> {
        if old.id == new.id || !same_review(old, new, same_request) {
            return None;
        }
        let before: HashMap<_, _> = old.patch.files.iter().map(|f| (&f.id, f)).collect();
        let unchanged = new
            .patch
            .files
            .iter()
            .filter_map(|f| {
                let previous = before.get(&f.id)?;
                let same =
                    fingerprint(previous).is_some_and(|p| fingerprint(f).as_ref() == Some(&p));
                Some((f.id.clone(), same))
            })
            .collect();
        Some(Self {
            from: old.id.clone(),
            unchanged,
        })
    }

    pub fn apply(&self, from: &SnapshotId, old: &Preferences, new: &mut Preferences) {
        if &self.from != from {
            return;
        }
        for (id, same) in &self.unchanged {
            // An explicit choice already saved on this snapshot takes precedence.
            if new.viewed.contains_key(&id.0) || new.changed_since_review.contains(id) {
                continue;
            }
            if old.viewed.get(&id.0) == Some(&true) && *same {
                new.viewed.insert(id.0.clone(), true);
            } else if old.viewed.get(&id.0) == Some(&true) || old.changed_since_review.contains(id)
            {
                new.changed_since_review.insert(id.clone());
            }
        }
    }
}

impl Preferences {
    pub fn reviewed(&self, id: &FileId) -> bool {
        self.viewed.get(&id.0) == Some(&true)
    }

    pub fn toggle_reviewed(&mut self, id: &FileId) -> bool {
        let marked = !self.reviewed(id);
        self.viewed.insert(id.0.clone(), marked);
        self.changed_since_review.remove(id);
        marked
    }
}
