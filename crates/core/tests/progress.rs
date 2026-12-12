use diffz_core::{
    domain::*,
    patch::{ChangeKind, ContentKind, parse_patch},
    progress::RevisionProgress,
    review_details::reviewed_progress,
};

fn revision(line: &str, binary: &str) -> Snapshot {
    let patch = format!(
        "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-old\n+{line}\n\
        diff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1 +1 @@\n-old\n+same\n\
        diff --git a/c b/c\n{binary}\nBinary files a/c and b/c differ\n"
    );
    Snapshot::with_origin(
        "Demo".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
        "patch:demo".into(),
    )
}

fn carry(a: &Snapshot, b: &Snapshot) -> Preferences {
    let mut marks = Preferences::default();
    let mut to = Preferences::default();
    let delta = RevisionProgress::compare(a, b, true).unwrap();
    for file in &a.patch.files {
        marks.toggle_reviewed(&file.id);
    }
    delta.apply(&a.id, &marks, &mut to);
    assert!(a.patch.files.iter().all(|f| marks.reviewed(&f.id)));
    to
}

#[test]
fn review_the_diff_not_the_path_and_keep_the_warning_until_remarked() {
    let old = revision("one", "size 10");
    let new = revision("two", "size 10");
    let files = &new.patch.files;
    let marks = carry(&old, &new);
    assert!(!marks.reviewed(&files[0].id));
    assert!(marks.reviewed(&files[1].id));
    assert!(!marks.reviewed(&files[2].id));
    let saved: Preferences = serde_json::from_slice(&serde_json::to_vec(&marks).unwrap()).unwrap();
    let later = revision("two", "size 11");
    let mut to = Preferences::default();
    to.viewed.insert(files[1].id.0.clone(), false);
    RevisionProgress::compare(&new, &later, true)
        .unwrap()
        .apply(&new.id, &saved, &mut to);
    assert!(
        !to.reviewed(&files[1].id),
        "respect an explicit unmark on the destination"
    );
    assert!(to.changed_since_review.contains(&files[0].id));
    assert!(to.changed_since_review.contains(&files[2].id));
    assert!(to.toggle_reviewed(&files[0].id));
    assert!(!to.toggle_reviewed(&files[0].id));
    assert!(!to.changed_since_review.contains(&files[0].id));
    assert_eq!(
        reviewed_progress(
            &marks.viewed,
            [&files[1].id.0, &files[1].id.0, &files[2].id.0]
        ),
        (1, 2)
    );
}

#[test]
fn binary_and_missing_text_need_both_object_identities() {
    let abc = ["a".repeat(40), "b".repeat(40), "c".repeat(40)];
    let [a, b, c] = &abc;
    let index = |old: &str, new: &str| format!("index {old}..{new} 100644");
    let old = revision("one", &index(a, b));
    let id = &old.patch.files[2].id;
    for (left, right, same) in [(a, b, true), (a, c, false), (c, b, false)] {
        let new = revision("two", &index(left, right));
        assert_eq!(carry(&old, &new).reviewed(id), same);
    }
    for invalid in ["", "123abcd", &"0".repeat(40), &"z".repeat(40)] {
        for header in [index(invalid, b), index(a, invalid)] {
            assert!(!carry(&revision("one", &header), &revision("two", &header)).reviewed(id));
        }
    }
    for kind in [ChangeKind::Added, ChangeKind::Deleted, ChangeKind::Modified] {
        let mut first = revision("one", "");
        let mut next = revision("two", "");
        for s in [&mut first, &mut next] {
            let f = &mut s.patch.files[2];
            f.kind = kind;
            if kind == ChangeKind::Deleted {
                f.old_oid = Some("a".repeat(64));
                f.new_path = None;
            } else {
                f.new_oid = Some("a".repeat(64));
                if kind == ChangeKind::Added {
                    f.old_path = None;
                }
            }
        }
        assert_eq!(
            carry(&first, &next).reviewed(id),
            kind != ChangeKind::Modified
        );
    }
    let mut first = revision("one", "");
    let mut next = revision("two", "");
    for s in [&mut first, &mut next] {
        s.patch.files[2].content = ContentKind::Text;
        s.patch.files[2]
            .metadata
            .push("GitHub omitted its text".into());
    }
    assert!(!carry(&first, &next).reviewed(id));
}

#[test]
fn no_carry_on_reopen_or_between_different_reviews() {
    let old = revision("one", "");
    assert!(RevisionProgress::compare(&old, &old, true).is_none());
    let mut other = revision("two", "");
    other.origin = "patch:other".into();
    assert!(RevisionProgress::compare(&old, &other, true).is_none());
    let mut old = old;
    old.local = Some(LocalRepository {
        root: "a".into(),
        capture: LocalCapture::Compare,
        base: None,
    });
    other.local = old.local.clone();
    assert!(RevisionProgress::compare(&old, &other, false).is_none());
    assert!(RevisionProgress::compare(&old, &other, true).is_some());
    other.local.as_mut().unwrap().root = "b".into();
    assert!(RevisionProgress::compare(&old, &other, true).is_none());
}
