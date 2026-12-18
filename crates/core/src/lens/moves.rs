use crate::{
    domain::{Side, Snapshot, SourcePoint},
    patch::RowKind,
    provider::Cancellation,
};
use std::collections::HashMap;

const MIN_RUN: u32 = 3;

struct Line<'a> {
    file: usize,
    line: u32,
    text: &'a str,
}

impl<'a> Line<'a> {
    fn point(&self, snapshot: &Snapshot, side: Side) -> SourcePoint {
        SourcePoint {
            snapshot: snapshot.id.clone(),
            file: snapshot.patch.files[self.file].id.clone(),
            side,
            line: self.line,
            byte_column: 0,
        }
    }
}

struct Group<'a> {
    text: &'a str,
    old: Vec<usize>,
    new: Vec<usize>,
}

/// FNV-1a is only a bucket selector. Every candidate is checked for text equality.
fn fingerprint(text: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn add_to_bucket<'a>(bucket: &mut Vec<Group<'a>>, text: &'a str, old: bool, index: usize) {
    let at = bucket.iter().position(|group| group.text == text);
    let at = match at {
        Some(at) => at,
        None => {
            bucket.push(Group {
                text,
                old: Vec::new(),
                new: Vec::new(),
            });
            bucket.len() - 1
        }
    };
    if old {
        bucket[at].old.push(index);
    } else {
        bucket[at].new.push(index);
    }
}

/// Finds blocks of at least three unchanged lines moved from removed rows to added rows.
/// The result is pairs of old-side and new-side starts with the block length, in patch order.
pub fn detect(snapshot: &Snapshot, cancel: &Cancellation) -> Vec<(SourcePoint, SourcePoint, u32)> {
    if cancel.cancelled() || crate::lens::rows(snapshot) > crate::lens::ROW_CAP {
        return Vec::new();
    }

    let mut old_lines: Vec<Line<'_>> = Vec::new();
    let mut new_lines: Vec<Line<'_>> = Vec::new();
    for (file, change) in snapshot.patch.files.iter().enumerate() {
        for hunk in &change.hunks {
            if cancel.cancelled() {
                return Vec::new();
            }
            for row in hunk.rows.iter() {
                if cancel.cancelled() {
                    return Vec::new();
                }
                match row.kind {
                    RowKind::Removed => {
                        if let Some(line) = row.old_line() {
                            old_lines.push(Line {
                                file,
                                line,
                                text: row.text().trim(),
                            });
                        }
                    }
                    RowKind::Added => {
                        if let Some(line) = row.new_line() {
                            new_lines.push(Line {
                                file,
                                line,
                                text: row.text().trim(),
                            });
                        }
                    }
                    RowKind::Context => {}
                }
            }
        }
    }

    let mut buckets: HashMap<u64, Vec<Group<'_>>> = HashMap::new();
    for (index, line) in old_lines.iter().enumerate() {
        if cancel.cancelled() {
            return Vec::new();
        }
        if line.text.is_empty() {
            continue;
        }
        let bucket = buckets.entry(fingerprint(line.text)).or_default();
        add_to_bucket(bucket, line.text, true, index);
    }
    for (index, line) in new_lines.iter().enumerate() {
        if cancel.cancelled() {
            return Vec::new();
        }
        if line.text.is_empty() {
            continue;
        }
        let bucket = buckets.entry(fingerprint(line.text)).or_default();
        add_to_bucket(bucket, line.text, false, index);
    }

    let mut anchors: Vec<(usize, usize)> = Vec::new();
    for groups in buckets.values() {
        for group in groups {
            if group.text.is_empty() || group.old.len() != 1 || group.new.len() != 1 {
                continue;
            }
            let old = group.old[0];
            let new = group.new[0];
            if old_lines[old].text == new_lines[new].text {
                anchors.push((old, new));
            }
        }
    }
    anchors.sort_by_key(|&(old, new)| {
        let old = &old_lines[old];
        let new = &new_lines[new];
        (old.file, old.line, new.file, new.line)
    });

    let mut moves = Vec::new();
    let mut index = 0;
    while index < anchors.len() {
        if cancel.cancelled() {
            return Vec::new();
        }
        let (first_old, first_new) = anchors[index];
        let (mut last_old, mut last_new) = (first_old, first_new);
        let mut length = 1u32;
        let mut next = index + 1;
        while next < anchors.len() {
            let (old, new) = anchors[next];
            let previous_old = &old_lines[last_old];
            let current_old = &old_lines[old];
            let previous_new = &new_lines[last_new];
            let current_new = &new_lines[new];
            let consecutive_old = previous_old.file == current_old.file
                && previous_old.line.checked_add(1) == Some(current_old.line);
            let consecutive_new = previous_new.file == current_new.file
                && previous_new.line.checked_add(1) == Some(current_new.line);
            if !consecutive_old || !consecutive_new {
                break;
            }
            last_old = old;
            last_new = new;
            length += 1;
            next += 1;
        }
        if length >= MIN_RUN {
            moves.push((
                old_lines[first_old].point(snapshot, Side::Left),
                new_lines[first_new].point(snapshot, Side::Right),
                length,
            ));
        }
        index = next;
    }

    if cancel.cancelled() {
        return Vec::new();
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Cancellation;

    fn snapshot(text: &str) -> Snapshot {
        let patch = crate::patch::parse_patch(text.as_bytes(), Default::default()).unwrap();
        Snapshot::new("t".into(), patch, None, vec![])
    }

    /// (old file index, side, line, new file index, side, line, length)
    fn spans(snapshot: &Snapshot) -> Vec<(usize, Side, u32, usize, Side, u32, u32)> {
        detect(snapshot, &Cancellation::default())
            .into_iter()
            .map(|(old, new, length)| {
                let old_file = snapshot
                    .patch
                    .files
                    .iter()
                    .position(|file| file.id == old.file)
                    .unwrap();
                let new_file = snapshot
                    .patch
                    .files
                    .iter()
                    .position(|file| file.id == new.file)
                    .unwrap();
                (
                    old_file, old.side, old.line, new_file, new.side, new.line, length,
                )
            })
            .collect()
    }

    #[test]
    fn a_three_line_block_moved_between_files() {
        let s = snapshot(
            "diff --git a/src/release.rs b/src/release.rs\n\
             --- a/src/release.rs\n\
             +++ b/src/release.rs\n\
             @@ -42,3 +41,0 @@\n\
             -let alpha = compute();\n\
             -let beta = validate(alpha);\n\
             -publish(beta);\n\
             diff --git a/src/plan.rs b/src/plan.rs\n\
             --- a/src/plan.rs\n\
             +++ b/src/plan.rs\n\
             @@ -27,0 +28,3 @@\n\
             +let alpha = compute();\n\
             +let beta = validate(alpha);\n\
             +publish(beta);\n",
        );
        assert_eq!(spans(&s), [(0, Side::Left, 42, 1, Side::Right, 28, 3)]);
        let found = detect(&s, &Cancellation::default());
        assert_eq!(found[0].0.snapshot, s.id);
        assert_eq!(found[0].1.snapshot, s.id);
        assert_eq!(found[0].0.byte_column, 0);
        assert_eq!(found[0].1.byte_column, 0);
    }

    #[test]
    fn a_block_moved_within_a_file() {
        let s = snapshot(
            "diff --git a/src/lib.rs b/src/lib.rs\n\
             --- a/src/lib.rs\n\
             +++ b/src/lib.rs\n\
             @@ -10,3 +9,0 @@\n\
             -first();\n\
             -second();\n\
             -third();\n\
             @@ -40,0 +43,3 @@\n\
             +first();\n\
             +second();\n\
             +third();\n",
        );
        assert_eq!(spans(&s), [(0, Side::Left, 10, 0, Side::Right, 43, 3)]);
    }

    #[test]
    fn an_edited_block_is_not_marked() {
        let s = snapshot(
            "diff --git a/src/release.rs b/src/release.rs\n\
             --- a/src/release.rs\n\
             +++ b/src/release.rs\n\
             @@ -10,3 +9,0 @@\n\
             -alpha();\n\
             -beta();\n\
             -gamma();\n\
             diff --git a/src/plan.rs b/src/plan.rs\n\
             --- a/src/plan.rs\n\
             +++ b/src/plan.rs\n\
             @@ -19,0 +20,3 @@\n\
             +alpha();\n\
             +beta();\n\
             +changed();\n",
        );
        assert!(spans(&s).is_empty());
    }

    #[test]
    fn a_repeated_short_line_is_not_marked() {
        let s = snapshot(
            "diff --git a/src/a.rs b/src/a.rs\n\
             --- a/src/a.rs\n\
             +++ b/src/a.rs\n\
             @@ -10,4 +9,0 @@\n\
             -}\n\
             -alpha();\n\
             -beta();\n\
             -}\n\
             diff --git a/src/b.rs b/src/b.rs\n\
             --- a/src/b.rs\n\
             +++ b/src/b.rs\n\
             @@ -19,0 +20,3 @@\n\
             +alpha();\n\
             +beta();\n\
             +}\n",
        );
        assert!(spans(&s).is_empty());
    }

    #[test]
    fn an_ambiguous_destination_is_not_marked() {
        let s = snapshot(
            "diff --git a/src/a.rs b/src/a.rs\n\
             --- a/src/a.rs\n\
             +++ b/src/a.rs\n\
             @@ -10,3 +9,0 @@\n\
             -alpha();\n\
             -beta();\n\
             -gamma();\n\
             diff --git a/src/b.rs b/src/b.rs\n\
             --- a/src/b.rs\n\
             +++ b/src/b.rs\n\
             @@ -19,0 +20,3 @@\n\
             +alpha();\n\
             +beta();\n\
             +gamma();\n\
             @@ -29,0 +40,3 @@\n\
             +alpha();\n\
             +beta();\n\
             +gamma();\n",
        );
        assert!(spans(&s).is_empty());
    }

    #[test]
    fn a_run_shorter_than_three_lines_is_not_marked() {
        let s = snapshot(
            "diff --git a/src/a.rs b/src/a.rs\n\
             --- a/src/a.rs\n\
             +++ b/src/a.rs\n\
             @@ -10,2 +9,0 @@\n\
             -alpha();\n\
             -beta();\n\
             diff --git a/src/b.rs b/src/b.rs\n\
             --- a/src/b.rs\n\
             +++ b/src/b.rs\n\
             @@ -19,0 +20,2 @@\n\
             +alpha();\n\
             +beta();\n",
        );
        assert!(spans(&s).is_empty());
    }

    #[test]
    fn a_nonconsecutive_run_is_not_marked() {
        let s = snapshot(
            "diff --git a/src/release.rs b/src/release.rs\n\
             --- a/src/release.rs\n\
             +++ b/src/release.rs\n\
             @@ -10,3 +9,0 @@\n\
             -alpha();\n\
             -beta();\n\
             -gamma();\n\
             diff --git a/src/plan.rs b/src/plan.rs\n\
             --- a/src/plan.rs\n\
             +++ b/src/plan.rs\n\
             @@ -19,0 +20,2 @@\n\
             +alpha();\n\
             +beta();\n\
             @@ -29,0 +23,1 @@\n\
             +gamma();\n",
        );
        assert!(spans(&s).is_empty());
    }

    #[test]
    fn several_moves_are_stable_and_disjoint() {
        let s = snapshot(
            "diff --git a/src/old.rs b/src/old.rs\n\
             --- a/src/old.rs\n\
             +++ b/src/old.rs\n\
             @@ -10,3 +9,0 @@\n\
             -one a();\n\
             -one b();\n\
             -one c();\n\
             @@ -20,3 +18,0 @@\n\
             -two a();\n\
             -two b();\n\
             -two c();\n\
             diff --git a/src/new.rs b/src/new.rs\n\
             --- a/src/new.rs\n\
             +++ b/src/new.rs\n\
             @@ -29,0 +30,3 @@\n\
             +two a();\n\
             +two b();\n\
             +two c();\n\
             @@ -39,0 +40,3 @@\n\
             +one a();\n\
             +one b();\n\
             +one c();\n",
        );
        assert_eq!(
            spans(&s),
            [
                (0, Side::Left, 10, 1, Side::Right, 40, 3),
                (0, Side::Left, 20, 1, Side::Right, 30, 3),
            ]
        );
        assert_eq!(spans(&s), spans(&s));
    }

    #[test]
    fn cancellation_returns_no_marks() {
        let s = snapshot(
            "diff --git a/src/release.rs b/src/release.rs\n\
             --- a/src/release.rs\n\
             +++ b/src/release.rs\n\
             @@ -10,3 +9,0 @@\n\
             -alpha();\n\
             -beta();\n\
             -gamma();\n\
             diff --git a/src/plan.rs b/src/plan.rs\n\
             --- a/src/plan.rs\n\
             +++ b/src/plan.rs\n\
             @@ -19,0 +20,3 @@\n\
             +alpha();\n\
             +beta();\n\
             +gamma();\n",
        );
        let cancel = Cancellation::default();
        cancel.cancel();
        assert!(detect(&s, &cancel).is_empty());
    }

    #[test]
    fn distinct_texts_in_one_hash_bucket_are_not_paired() {
        let mut bucket = Vec::new();
        add_to_bucket(&mut bucket, "alpha", true, 0);
        add_to_bucket(&mut bucket, "beta", false, 0);
        assert_eq!(bucket.len(), 2);
        assert_eq!(bucket[0].text, "alpha");
        assert_eq!(bucket[1].text, "beta");
        assert!(bucket[0].new.is_empty());
        assert!(bucket[1].old.is_empty());
    }

    #[test]
    fn a_twenty_thousand_line_patch_detects_its_move_promptly() {
        let mut text = String::new();
        text.push_str("diff --git a/src/old.rs b/src/old.rs\n--- a/src/old.rs\n+++ b/src/old.rs\n");
        text.push_str("@@ -1,10000 +0,0 @@\n");
        for i in 0..10_000 {
            text.push_str(&format!("-let line_{i} = {i};\n"));
        }
        text.push_str("diff --git a/src/new.rs b/src/new.rs\n--- a/src/new.rs\n+++ b/src/new.rs\n");
        text.push_str("@@ -0,0 +1,10000 @@\n");
        for i in 0..10_000 {
            text.push_str(&format!("+let line_{i} = {i};\n"));
        }
        let s = snapshot(&text);
        assert_eq!(crate::lens::rows(&s), 20_000);
        let started = std::time::Instant::now();
        let found = spans(&s);
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "20,000-line move detection took {elapsed:?}"
        );
        assert_eq!(found, [(0, Side::Left, 1, 1, Side::Right, 1, 10_000)]);
    }

    #[test]
    fn a_patch_over_the_row_cap_reports_the_limit_and_no_marks() {
        let mut text = String::new();
        text.push_str(
            "diff --git a/src/large.rs b/src/large.rs\n--- a/src/large.rs\n+++ b/src/large.rs\n",
        );
        text.push_str(&format!("@@ -0,0 +1,{} @@\n", crate::lens::ROW_CAP + 1));
        for i in 0..=crate::lens::ROW_CAP {
            text.push_str(&format!("+line_{i}\n"));
        }
        let s = snapshot(&text);
        let rows = crate::lens::rows(&s);
        assert_eq!(rows, crate::lens::ROW_CAP + 1);
        let report = crate::lens::run(
            &crate::lens::Patch::Moves,
            &s,
            rows,
            crate::lens::ROW_CAP,
            &Cancellation::default(),
        );
        assert_eq!(report.state, crate::lens::State::Ready);
        assert_eq!(report.summary, "Not run on this change.");
        assert!(report.marks.is_empty());
        assert_eq!(
            report.limits,
            [
                "Matches at least three consecutive lines. Edits can prevent a match.".to_string(),
                format!(
                    "Runs on changes of up to {} diff rows. This change has {}.",
                    crate::lens::ROW_CAP,
                    crate::lens::ROW_CAP + 1
                ),
            ]
        );
    }
}
