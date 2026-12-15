//! A positive proof for common draft locations. A miss always decodes the
//! frozen snapshot, including when the patch exceeds the index budget.
use diffz_core::{
    domain::{Draft, FileId, Side, Snapshot, SnapshotId},
    patch::{ContentKind, Hunk, valid_comment_range},
};

// At most 256 file entries (40 bytes plus a 64-byte ID on 64-bit hosts)
// and 2,048 hunk entries (16 bytes). Never retain the source text.
const MAX_FILES: usize = 256;
const MAX_HUNKS: usize = 2048;

pub(super) struct DraftIndex {
    id: SnapshotId,
    files: Vec<(FileId, Box<[Lines]>)>,
}

struct Lines {
    left: (u32, u32),
    right: (u32, u32),
}

impl Lines {
    fn from_rows(hunk: &Hunk) -> Option<Self> {
        let mut lines = Self {
            left: (0, 0),
            right: (0, 0),
        };
        for row in hunk.rows.iter() {
            if let Some(n) = row.old_line() {
                extend(&mut lines.left, n)?;
            }
            if let Some(n) = row.new_line() {
                extend(&mut lines.right, n)?;
            }
        }
        Some(lines)
    }
}

fn extend(span: &mut (u32, u32), n: u32) -> Option<()> {
    if n == 0 {
        return None;
    }
    if span.0 == 0 {
        span.0 = n;
    } else if span.1.checked_add(1)? != n {
        return None;
    }
    span.1 = n;
    Some(())
}

impl DraftIndex {
    pub(super) fn new(s: &Snapshot) -> Option<Self> {
        if s.patch.files.len() > MAX_FILES {
            return None;
        }
        let mut remaining = MAX_HUNKS;
        let mut files = Vec::with_capacity(s.patch.files.len());
        for f in &s.patch.files {
            if f.id.0.len() > 64 {
                return None;
            }
            let mut spans = Vec::new();
            if f.content == ContentKind::Text {
                remaining = remaining.checked_sub(f.hunks.len())?;
                spans.reserve_exact(f.hunks.len());
                for h in &f.hunks {
                    spans.push(Lines::from_rows(h)?);
                }
            }
            files.push((f.id.clone(), spans.into_boxed_slice()));
        }
        Some(Self {
            id: s.id.clone(),
            files,
        })
    }

    pub(super) fn covers(&self, d: &Draft) -> bool {
        if self.id != d.snapshot {
            return false;
        }
        // Match Snapshot::file's first match, even for duplicate IDs.
        let Some((_, hunks)) = self.files.iter().find(|(id, _)| *id == d.file) else {
            return false;
        };
        d.is_file_level()
            || (valid_comment_range(d.start_line, d.line)
                && hunks.iter().any(|h| {
                    let (first, last) = match d.side {
                        Side::Left => h.left,
                        Side::Right => h.right,
                    };
                    first <= d.start_line && d.line <= last
                }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use diffz_core::{
        domain::DraftId,
        patch::{ParseLimits, parse_patch},
    };
    use rusqlite::Connection;

    fn sample() -> (Snapshot, Draft) {
        let patch = parse_patch(
            b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+x\n c\n@@ -7 +7 @@\n-d\n+y\n",
            ParseLimits::default(),
        ).unwrap();
        let s = Snapshot::new("Patch".into(), patch, None, vec![]);
        let d = Draft {
            id: DraftId("draft".into()),
            snapshot: s.id.clone(),
            file: s.patch.files[0].id.clone(),
            side: Side::Right,
            start_line: 1,
            line: 3,
            file_level: false,
            body: "body".into(),
            version: 1,
            saved_version: 0,
            published: false,
        };
        (s, d)
    }

    #[test]
    fn indexed_locations_match_rows_on_each_side_without_reading_sqlite() {
        let (mut s, mut d) = sample();
        // Neither a misleading header nor the gap between hunks proves a line exists.
        s.patch.files[0].hunks[0].new_count = 100;
        let index = DraftIndex::new(&s).unwrap();
        let empty = Connection::open_in_memory().unwrap();
        for side in [Side::Left, Side::Right] {
            d.side = side;
            for start in 0..=8 {
                for end in 0..=8 {
                    d.start_line = start;
                    d.line = end;
                    let expected = s.patch.files[0].eligible(side, start, end);
                    assert_eq!(index.covers(&d), expected);
                    // This database has no snapshot table. Only a proven hit can succeed.
                    assert_eq!(
                        Store::validate_location(&empty, Some(&index), &d).is_ok(),
                        expected
                    );
                }
            }
        }
        d.file_level = true;
        assert!(index.covers(&d));
        d.snapshot.0.push('x');
        assert!(!index.covers(&d));
        d.snapshot = s.id.clone();
        d.file.0.push('x');
        assert!(!index.covers(&d));
    }

    #[test]
    fn binary_and_duplicate_files_keep_first_match_semantics() {
        let (mut s, mut d) = sample();
        s.patch.files.push(s.patch.files[0].clone());
        s.patch.files[0].content = ContentKind::Binary;
        let index = DraftIndex::new(&s).unwrap();
        assert!(!index.covers(&d));
        d.file_level = true;
        assert!(index.covers(&d));
    }

    #[test]
    fn inconsistent_rows_and_oversized_indexes_fall_back() {
        let (s, _) = sample();
        for n in [0, 1, 3, u32::MAX] {
            let mut bad = s.clone();
            bad.patch.files[0].hunks[0].rows.make_mut()[2].set_new_line(Some(n));
            assert!(DraftIndex::new(&bad).is_none());
        }
        let mut many = s.clone();
        many.patch.files = vec![s.patch.files[0].clone(); MAX_FILES + 1];
        assert!(DraftIndex::new(&many).is_none());
        many.patch.files.truncate(1);
        many.patch.files[0].hunks = vec![s.patch.files[0].hunks[1].clone(); MAX_HUNKS + 1];
        assert!(DraftIndex::new(&many).is_none());
        let mut long = s;
        long.patch.files[0].id.0 = "x".repeat(65);
        assert!(DraftIndex::new(&long).is_none());
    }

    #[test]
    fn failed_commit_does_not_publish_an_index() {
        let dir = tempfile::tempdir().unwrap();
        let db = Store::open(dir.path()).unwrap();
        let (s, _) = sample();
        let mut c = db.db().unwrap();
        let tx = c.transaction().unwrap();
        tx.execute_batch(
            "PRAGMA defer_foreign_keys=ON; INSERT INTO staged_snapshots VALUES('absent')",
        )
        .unwrap();
        assert!(db.commit_snapshot(tx, DraftIndex::new(&s)).is_err());
        assert!(db.validation().unwrap().index.is_none());
    }

    #[test]
    fn promotion_keeps_current_rows_but_cannot_revive_a_stale_index() {
        let dir = tempfile::tempdir().unwrap();
        let db = Store::open(dir.path()).unwrap();
        let (s, d) = sample();
        db.stage_snapshot(&s, None, &Default::default()).unwrap();
        db.install_snapshot(&s).unwrap();
        db.save_view(&s.id, &Default::default()).unwrap();
        {
            let c = db.db().unwrap();
            let validation = db.validation().unwrap();
            assert_eq!(validation.changes, c.total_changes());
            assert!(validation.index.as_ref().unwrap().covers(&d));
            c.execute("UPDATE snapshots SET data='{}'", []).unwrap();
        }
        db.show_recent(&s.id).unwrap();
        assert!(db.save_draft(d).is_err());
    }
}
