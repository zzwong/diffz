use diffz_core::{
    domain::*,
    patch::{FileChange, parse_patch},
    provider::Cancellation,
    revisions::{self, FileRead, Request, RevisionFiles},
};
use std::cell::Cell;

fn snapshot(patch: &str) -> Snapshot {
    Snapshot::new(
        "t".into(),
        parse_patch(patch.as_bytes(), Default::default()).unwrap(),
        None,
        vec![],
    )
}
fn modified(path: &str) -> String {
    format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -4 +4 @@\n-a\n+b\n")
}
fn every(s: &Snapshot) -> Request {
    Request {
        lens: "test".into(),
        files: s.patch.files.iter().map(|f| f.id.clone()).collect(),
    }
}
fn path(p: &str) -> RepoPath {
    RepoPath::new(p.into()).unwrap()
}

#[test]
fn the_patch_holds_the_whole_of_an_added_or_deleted_text_file() {
    let s = snapshot(concat!(
        "diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n",
        "@@ -0,0 +1,2 @@\n+one\r\n+two\n\\ No newline at end of file\n",
        "diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\n--- a/gone.txt\n+++ /dev/null\n",
        "@@ -1 +0,0 @@\n-gone\n",
        "diff --git a/empty.txt b/empty.txt\nnew file mode 100644\n",
        "diff --git a/image.png b/image.png\nnew file mode 100644\nBinary files /dev/null and b/image.png differ\n",
    ));
    let [added, deleted, empty, binary] = &s.patch.files[..] else {
        panic!("four files")
    };
    let at = |f: &FileChange, side| revisions::from_patch(f, side);
    assert_eq!(at(added, Side::Left), Some(FileRead::Absent));
    assert_eq!(
        at(added, Side::Right),
        Some(FileRead::Text("one\r\ntwo".into()))
    );
    assert_eq!(
        at(deleted, Side::Left),
        Some(FileRead::Text("gone\n".into()))
    );
    assert_eq!(at(deleted, Side::Right), Some(FileRead::Absent));
    assert_eq!(at(empty, Side::Right), Some(FileRead::Text("".into())));
    assert!(matches!(
        at(binary, Side::Right),
        Some(FileRead::Unavailable(_))
    ));
    let s = snapshot(&modified("kept.txt"));
    assert_eq!(at(&s.patch.files[0], Side::Left), None);
    assert_eq!(at(&s.patch.files[0], Side::Right), None);
}

#[test]
fn an_added_or_deleted_file_with_no_hunks_is_empty_only_when_nothing_says_otherwise() {
    let s = snapshot(concat!(
        "diff --git a/empty.txt b/empty.txt\nnew file mode 100644\n",
        "index 0000000000000000000000000000000000000000..e69de29bb2d1d6434b8b29ae775ad8c2e48c5391\n",
        "diff --git a/short.txt b/short.txt\ndeleted file mode 100644\nindex e69de29..0000000\n",
        // GitHub's per-file listing when it leaves a file's text out.
        "diff --git a/Cargo.lock b/Cargo.lock\nnew file mode 100644\n",
        "4035-line change; GitHub omitted its text\n--- /dev/null\n+++ b/Cargo.lock\n",
        // GitLab's compare for a too large or collapsed diff.
        "diff --git a/old.lock b/old.lock\ndeleted file mode 100644\n",
        "GitLab omitted its text\n--- a/old.lock\n+++ /dev/null\n",
        "diff --git a/kept.txt b/kept.txt\nnew file mode 100644\n",
        "index 0000000000000000000000000000000000000000..1111111111111111111111111111111111111111\n",
    ));
    let [empty, short, github, gitlab, unseen] = &s.patch.files[..] else {
        panic!("five files")
    };
    let at = |f: &FileChange, side| revisions::from_patch(f, side);
    assert_eq!(at(empty, Side::Right), Some(FileRead::Text("".into())));
    assert_eq!(at(short, Side::Left), Some(FileRead::Text("".into())));
    assert_eq!(at(github, Side::Left), Some(FileRead::Absent));
    assert_eq!(at(github, Side::Right), None);
    assert_eq!(at(gitlab, Side::Left), None);
    assert_eq!(at(gitlab, Side::Right), Some(FileRead::Absent));
    assert_eq!(at(unseen, Side::Right), None);
}

#[test]
fn a_cancelled_load_starts_no_further_read_and_keeps_nothing() {
    let s = snapshot(&(modified("a.txt") + &modified("b.txt")));
    let cancel = Cancellation::default();
    let reads = Cell::new(0);
    let loaded = revisions::load(
        &s,
        &[every(&s)],
        |_, _| {
            reads.set(reads.get() + 1);
            cancel.cancel();
            FileRead::Text("x".into())
        },
        &cancel,
    );
    assert!(loaded.is_none());
    assert_eq!(reads.get(), 1);
}

#[test]
fn a_lens_reads_at_most_twenty_files_and_says_so() {
    let patch: String = (0..25).map(|n| modified(&format!("f{n:02}.txt"))).collect();
    let s = snapshot(&patch);
    let reads = Cell::new(0);
    let loaded = revisions::load(
        &s,
        &[every(&s)],
        |file, side| {
            reads.set(reads.get() + 1);
            FileRead::Text(format!("{side:?} {}", file.display_path()).into())
        },
        &Cancellation::default(),
    )
    .unwrap();
    assert_eq!(reads.get(), 2 * revisions::MAX_FILES_PER_LENS);
    assert_eq!(
        loaded.file(Side::Right, &path("f00.txt")),
        Some(&FileRead::Text("Right f00.txt".into()))
    );
    assert_eq!(loaded.file(Side::Right, &path("f24.txt")), None);
    assert_eq!(
        loaded.limit("test").as_deref(),
        Some("Reads the first 20 of the 25 files it covers.")
    );
    assert_eq!(loaded.limit("other"), None);
}

#[test]
fn an_unreadable_file_is_the_reason_a_lens_lists_nothing() {
    let s = snapshot(&modified("Cargo.lock"));
    let request = every(&s);
    let missing = revisions::load(
        &s,
        std::slice::from_ref(&request),
        |_, _| FileRead::Unavailable(revisions::NEEDS_CONTENTS.into()),
        &Cancellation::default(),
    )
    .unwrap();
    assert_eq!(
        missing.problem(&s, &request).as_deref(),
        Some(revisions::NEEDS_CONTENTS)
    );
    let large = revisions::load(
        &s,
        std::slice::from_ref(&request),
        |_, _| FileRead::TooLarge,
        &Cancellation::default(),
    )
    .unwrap();
    assert_eq!(
        large.problem(&s, &request).as_deref(),
        Some("Cargo.lock is over the 2 MiB cap.")
    );
}

#[test]
fn file_bytes_are_text_only_when_utf8_without_nul_and_within_the_cap() {
    assert_eq!(
        FileRead::from_bytes(b"ok\n".to_vec()),
        FileRead::Text("ok\n".into())
    );
    assert!(matches!(
        FileRead::from_bytes(b"a\0b".to_vec()),
        FileRead::Unavailable(_)
    ));
    assert!(matches!(
        FileRead::from_bytes(vec![0xff, 0xfe]),
        FileRead::Unavailable(_)
    ));
    assert_eq!(
        FileRead::from_bytes(vec![b'a'; revisions::MAX_FILE_BYTES + 1]),
        FileRead::TooLarge
    );
}

#[test]
fn the_local_root_round_trips_outside_the_snapshot_identity() {
    let mut s = snapshot(&modified("a.txt"));
    let id = s.id.clone();
    let json = serde_json::to_string(&s).unwrap();
    assert!(!json.contains("\"local\""), "absent until set: {json}");
    for root in ["/home/me/a \"quoted\": repo", "C:\\work\\repo"] {
        s.local = Some(LocalRepository {
            root: root.into(),
            capture: LocalCapture::WorkingTree,
            base: None,
        });
        assert!(s.verify_identity());
        let back: Snapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.id, id);
        assert!(back.verify_identity());
        assert_eq!(back.local, s.local);
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let root =
            std::path::PathBuf::from(std::ffi::OsString::from_vec(b"/tmp/bad\xffname".to_vec()));
        s.local = Some(LocalRepository {
            root: root.clone(),
            capture: LocalCapture::Staged,
            base: Some("1".repeat(40)),
        });
        let back: Snapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.local.unwrap().root, root);
    }
}

#[test]
fn overlapping_lenses_share_a_batch_and_patch_content_stays_local() {
    let s = snapshot(
        &(modified("a.txt")
            + "diff --git a/new b/new\nnew file mode 100644\n--- /dev/null\n+++ b/new\n@@ -0,0 +1 @@\n+added\n"),
    );
    let mut other = every(&s);
    other.lens = "other".into();
    let loaded = revisions::load_batch(
        &s,
        &[every(&s), other],
        |pending| {
            assert_eq!(pending.len(), 2);
            assert_eq!(pending[0].0.display_path(), "a.txt");
            assert_eq!(pending[0].1, Side::Left);
            assert_eq!(pending[1].1, Side::Right);
            vec![FileRead::TooLarge, FileRead::Text("head".into())]
        },
        &Cancellation::default(),
    )
    .unwrap();
    assert_eq!(
        loaded.file(Side::Left, &path("a.txt")),
        Some(&FileRead::TooLarge)
    );
    assert_eq!(
        loaded.file(Side::Right, &path("a.txt")).unwrap().text(),
        Some("head")
    );
    assert_eq!(
        loaded.file(Side::Right, &path("new")).unwrap().text(),
        Some("added\n")
    );
}
