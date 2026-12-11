//! Whole-file reads for lenses: local Git at each capture mode, patch files and hosted reviews.
use diffz_adapters::{
    provider::{ReviewProvider, ReviewRemote},
    service::Services,
};
use diffz_core::{
    domain::*,
    patch::{FileChange, parse_patch},
    provider::*,
    review::PreparedReview,
    revisions::{self, FileRead, Request},
};
use serde_json::value::RawValue;
use std::{
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
};

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
}
fn repository(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "commit.gpgsign", "false"]);
}
/// Twenty numbered lines with `marker` on the first, which is outside any hunk once a later
/// line changes, so it reaches the reader only through a whole-file read.
fn lines(marker: &str, last: &str) -> String {
    let mut text = format!("{marker}\n");
    for n in 2..20 {
        text.push_str(&format!("line {n}\n"));
    }
    text.push_str(last);
    text.push('\n');
    text
}
fn services(state: &Path) -> Services {
    Services::new(&state.join("db"), false).unwrap()
}
fn file<'a>(snapshot: &'a Snapshot, path: &str) -> &'a FileChange {
    snapshot
        .patch
        .files
        .iter()
        .find(|f| f.display_path() == path)
        .unwrap_or_else(|| panic!("{path} is not in the review"))
}
fn read(services: &Services, snapshot: &Snapshot, path: &str, side: Side) -> FileRead {
    services.read_file(
        snapshot,
        &file(snapshot, path).id,
        side,
        Cancellation::default(),
    )
}
fn text(found: FileRead) -> String {
    match found {
        FileRead::Text(text) => text.to_string(),
        other => panic!("expected text, found {other:?}"),
    }
}

/// A compare with a modified, a renamed and modified, an added and a deleted file.
fn compare_repository(root: &Path) {
    repository(root);
    std::fs::write(root.join("modified.txt"), lines("base marker", "old end")).unwrap();
    std::fs::write(
        root.join("old name.txt"),
        lines("moved marker", "before move"),
    )
    .unwrap();
    std::fs::write(root.join("gone.txt"), "deleted\r\nlast").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "base"]);
    git(root, &["checkout", "-b", "change"]);
    std::fs::write(root.join("modified.txt"), lines("base marker", "new end")).unwrap();
    git(root, &["mv", "old name.txt", "new: name.txt"]);
    std::fs::write(
        root.join("new: name.txt"),
        lines("moved marker", "after move"),
    )
    .unwrap();
    std::fs::write(root.join("added.txt"), "added\n").unwrap();
    git(root, &["rm", "-q", "gone.txt"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "change"]);
}

#[test]
fn a_compare_reads_both_sides_by_object_and_takes_added_and_deleted_files_from_the_patch() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    compare_repository(&root);
    let services = services(temp.path());
    let request = OpenRequest::LocalGit {
        root: root.clone(),
        base: "main".into(),
        head: "HEAD".into(),
    };
    let s = services
        .open(request, Cancellation::default())
        .unwrap()
        .snapshot;
    assert_eq!(
        text(read(&services, &s, "modified.txt", Side::Left)),
        lines("base marker", "old end")
    );
    assert_eq!(
        text(read(&services, &s, "modified.txt", Side::Right)),
        lines("base marker", "new end")
    );

    let renamed = file(&s, "new: name.txt");
    assert_eq!(renamed.old_path.as_ref().unwrap().display(), "old name.txt");
    let request = Request {
        lens: "test".into(),
        files: s.patch.files.iter().map(|f| f.id.clone()).collect(),
    };
    let loaded = revisions::load(
        &s,
        std::slice::from_ref(&request),
        |f, side| services.read_file(&s, &f.id, side, Cancellation::default()),
        &Cancellation::default(),
    )
    .unwrap();
    use revisions::RevisionFiles;
    let at = |side, path: &str| {
        loaded
            .file(side, &RepoPath::new(path.into()).unwrap())
            .cloned()
    };
    assert_eq!(
        at(Side::Left, "old name.txt").and_then(|f| f.text().map(String::from)),
        Some(lines("moved marker", "before move"))
    );
    assert_eq!(
        at(Side::Right, "new: name.txt").and_then(|f| f.text().map(String::from)),
        Some(lines("moved marker", "after move"))
    );
    assert_eq!(at(Side::Left, "new: name.txt"), None);
    assert_eq!(at(Side::Left, "added.txt"), Some(FileRead::Absent));
    assert_eq!(at(Side::Right, "gone.txt"), Some(FileRead::Absent));
    assert_eq!(loaded.problem(&s, &request), None);

    // With the repository gone, the sides the patch holds still read, so they never touched Git.
    std::fs::rename(root.join(".git"), temp.path().join("moved-git")).unwrap();
    assert_eq!(
        text(read(&services, &s, "added.txt", Side::Right)),
        "added\n"
    );
    assert_eq!(
        read(&services, &s, "added.txt", Side::Left),
        FileRead::Absent
    );
    assert_eq!(
        text(read(&services, &s, "gone.txt", Side::Left)),
        "deleted\r\nlast"
    );
    assert_eq!(
        read(&services, &s, "gone.txt", Side::Right),
        FileRead::Absent
    );
    assert!(matches!(
        read(&services, &s, "modified.txt", Side::Left),
        FileRead::Unavailable(_)
    ));
}

#[test]
fn a_file_only_moved_or_made_executable_reads_one_blob_on_both_sides() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    repository(&root);
    std::fs::write(root.join("moved.txt"), lines("moved", "same")).unwrap();
    std::fs::write(root.join("tool.sh"), lines("tool", "same")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    git(&root, &["checkout", "-b", "change"]);
    git(&root, &["mv", "moved.txt", "renamed.txt"]);
    git(&root, &["update-index", "--chmod=+x", "tool.sh"]);
    git(&root, &["commit", "-m", "move"]);
    let services = services(temp.path());
    let compare = OpenRequest::LocalGit {
        root: root.clone(),
        base: "main".into(),
        head: "HEAD".into(),
    };
    let s = services
        .open(compare, Cancellation::default())
        .unwrap()
        .snapshot;
    let both = |s: &Snapshot, path: &str, marker: &str| {
        let f = file(s, path);
        assert!(f.old_oid.is_none() && f.new_oid.is_none(), "{path}: {f:?}");
        for side in [Side::Left, Side::Right] {
            assert_eq!(
                text(read(&services, s, path, side)),
                lines(marker, "same"),
                "{path} {side:?}"
            );
        }
    };
    both(&s, "renamed.txt", "moved");
    both(&s, "tool.sh", "tool");

    git(&root, &["mv", "renamed.txt", "again.txt"]);
    git(&root, &["update-index", "--chmod=-x", "tool.sh"]);
    let s = services
        .open(
            OpenRequest::LocalIndex(root.clone()),
            Cancellation::default(),
        )
        .unwrap()
        .snapshot;
    both(&s, "again.txt", "moved");
    both(&s, "tool.sh", "tool");
}

#[test]
fn a_working_tree_review_reads_disk_only_while_it_matches_the_capture() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    repository(&root);
    let replaced = ["removed.txt", "linked.txt", "piped.txt"];
    std::fs::write(root.join("kept.txt"), lines("kept", "old")).unwrap();
    std::fs::write(root.join("edited.txt"), lines("edited", "old")).unwrap();
    for name in replaced {
        std::fs::write(root.join(name), lines(name, "old")).unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    std::fs::write(root.join("kept.txt"), lines("kept", "new")).unwrap();
    std::fs::write(root.join("edited.txt"), lines("edited", "new")).unwrap();
    for name in replaced {
        std::fs::write(root.join(name), lines(name, "new")).unwrap();
    }
    std::fs::write(root.join("untracked.txt"), "fresh\nfile").unwrap();
    let services = services(temp.path());
    let s = services
        .open(
            OpenRequest::LocalWorktree(root.clone()),
            Cancellation::default(),
        )
        .unwrap()
        .snapshot;
    std::fs::write(root.join("edited.txt"), lines("edited", "later")).unwrap();
    std::fs::remove_file(root.join("removed.txt")).unwrap();
    std::fs::remove_file(root.join("linked.txt")).unwrap();
    std::fs::remove_file(root.join("piped.txt")).unwrap();
    #[cfg(unix)]
    {
        // A link to identical bytes is still not the captured file.
        std::fs::write(root.join("target.txt"), lines("linked.txt", "new")).unwrap();
        std::os::unix::fs::symlink("target.txt", root.join("linked.txt")).unwrap();
        // Opening a FIFO with no writer would block the read.
        let made = Command::new("mkfifo")
            .arg(root.join("piped.txt"))
            .status()
            .unwrap();
        assert!(made.success());
    }
    for name in replaced {
        assert_eq!(
            read(&services, &s, name, Side::Right),
            FileRead::Unavailable(revisions::DISK_CHANGED.into()),
            "{name}"
        );
    }

    assert_eq!(
        text(read(&services, &s, "untracked.txt", Side::Right)),
        "fresh\nfile"
    );
    assert_eq!(
        read(&services, &s, "untracked.txt", Side::Left),
        FileRead::Absent
    );
    assert_eq!(
        text(read(&services, &s, "kept.txt", Side::Left)),
        lines("kept", "old")
    );
    assert_eq!(
        text(read(&services, &s, "kept.txt", Side::Right)),
        lines("kept", "new")
    );
    assert_eq!(
        read(&services, &s, "edited.txt", Side::Right),
        FileRead::Unavailable(revisions::DISK_CHANGED.into())
    );
    assert_eq!(
        text(read(&services, &s, "edited.txt", Side::Left)),
        lines("edited", "old")
    );
}

#[test]
fn a_staged_review_reads_the_index_and_not_the_working_file() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    repository(&root);
    std::fs::write(root.join("doc.txt"), lines("doc", "committed")).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    std::fs::write(root.join("doc.txt"), lines("doc", "staged")).unwrap();
    git(&root, &["add", "doc.txt"]);
    std::fs::write(root.join("doc.txt"), lines("doc", "unstaged")).unwrap();
    let services = services(temp.path());
    let s = services
        .open(
            OpenRequest::LocalIndex(root.clone()),
            Cancellation::default(),
        )
        .unwrap()
        .snapshot;
    assert_eq!(
        text(read(&services, &s, "doc.txt", Side::Left)),
        lines("doc", "committed")
    );
    assert_eq!(
        text(read(&services, &s, "doc.txt", Side::Right)),
        lines("doc", "staged")
    );
}

#[test]
fn a_resumed_review_keeps_an_unusual_root_and_saves_no_file_contents() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("a \"quoted\": repo");
    compare_repository(&root);
    let root = root.canonicalize().unwrap();
    let services = services(temp.path());
    let request = OpenRequest::LocalGit {
        root: root.clone(),
        base: "main".into(),
        head: "HEAD".into(),
    };
    let fresh = services
        .open(request, Cancellation::default())
        .unwrap()
        .snapshot;
    let before = read(&services, &fresh, "modified.txt", Side::Left);
    let resumed = services
        .open(
            OpenRequest::Resume(fresh.id.clone()),
            Cancellation::default(),
        )
        .unwrap();
    let saved = resumed.snapshot;
    assert_eq!(saved.id, fresh.id);
    assert_eq!(saved.local.as_ref().unwrap().root, root);
    assert_eq!(saved.local.as_ref().unwrap().capture, LocalCapture::Compare);
    assert_eq!(saved.local, fresh.local);
    assert!(saved.local.as_ref().unwrap().base.is_some());
    assert_eq!(read(&services, &saved, "modified.txt", Side::Left), before);
    assert_eq!(
        text(read(&services, &saved, "modified.txt", Side::Right)),
        lines("base marker", "new end")
    );
    // The markers sit outside every hunk, so only a whole-file read has seen them.
    let stored = serde_json::to_string(&(&saved, &resumed.view, &resumed.drafts)).unwrap();
    assert!(!stored.contains("base marker"), "{stored}");
    assert!(!stored.contains("moved marker"));
}

#[test]
fn a_local_review_saved_without_its_root_keeps_its_id_and_asks_to_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    compare_repository(&root);
    let services = services(temp.path());
    let request = OpenRequest::LocalGit {
        root,
        base: "main".into(),
        head: "HEAD".into(),
    };
    let current = services
        .open(request, Cancellation::default())
        .unwrap()
        .snapshot;
    let mut saved = serde_json::to_value(&current).unwrap();
    assert!(saved["local"].is_object());
    saved.as_object_mut().unwrap().remove("local");
    let older: Snapshot = serde_json::from_value(saved).unwrap();
    assert!(older.verify_identity());
    assert_eq!(older.id, current.id);
    assert_eq!(
        read(&services, &older, "modified.txt", Side::Right),
        FileRead::Unavailable(revisions::REOPEN.into())
    );
    // The patch still answers for an added file.
    assert_eq!(
        text(read(&services, &older, "added.txt", Side::Right)),
        "added\n"
    );
}

#[test]
fn a_patch_file_review_has_added_files_but_not_modified_ones() {
    let temp = tempfile::tempdir().unwrap();
    let patch = temp.path().join("change.patch");
    std::fs::write(
        &patch,
        "diff --git a/new.txt b/new.txt\nnew file mode 100644\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n\
diff --git a/old.txt b/old.txt\n--- a/old.txt\n+++ b/old.txt\n@@ -3 +3 @@\n-a\n+b\n",
    )
    .unwrap();
    let services = services(temp.path());
    let s = services
        .open(OpenRequest::Patch(patch), Cancellation::default())
        .unwrap()
        .snapshot;
    assert_eq!(
        text(read(&services, &s, "new.txt", Side::Right)),
        "one\ntwo\n"
    );
    let request = Request {
        lens: "test".into(),
        files: s.patch.files.iter().map(|f| f.id.clone()).collect(),
    };
    let loaded = revisions::load(
        &s,
        std::slice::from_ref(&request),
        |f, side| services.read_file(&s, &f.id, side, Cancellation::default()),
        &Cancellation::default(),
    )
    .unwrap();
    assert_eq!(
        loaded.problem(&s, &request).as_deref(),
        Some(revisions::NEEDS_CONTENTS)
    );
}

/// A hosted review whose provider serves files from memory and records each read.
struct Hosted {
    files: Vec<(&'static str, String, Vec<u8>)>,
    reads: Arc<Mutex<Vec<(String, String)>>>,
}
struct Rules;
impl ReviewRules for Rules {
    fn id(&self) -> ProviderId {
        ProviderId::new("Hosted")
    }
    fn name(&self) -> &str {
        "Hosted"
    }
    fn open_label(&self) -> &str {
        ""
    }
    fn address_label(&self) -> &str {
        ""
    }
    fn address_hint(&self) -> &str {
        ""
    }
    fn address_help(&self) -> &str {
        ""
    }
    fn write_flag(&self) -> &str {
        ""
    }
    fn reopen_address(&self, _: &RemoteTarget) -> String {
        String::new()
    }
    fn line_url(&self, _: &RemoteTarget, _: &str, _: &str, _: u32) -> String {
        String::new()
    }
    fn payload(&self, _: &PreparedReview) -> Box<RawValue> {
        RawValue::from_string("{}".into()).unwrap()
    }
}
const BASE: &str = "1111111111111111111111111111111111111111";
const HEAD: &str = "2222222222222222222222222222222222222222";
impl ReviewProvider for Hosted {
    fn rules(&self) -> Arc<dyn ReviewRules> {
        Arc::new(Rules)
    }
    fn open(&self, _: &str, _: Cancellation) -> diffz_adapters::Result<Snapshot> {
        let mut bytes = b"diff --git a/old.rs b/new.rs\nsimilarity index 90%\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -5 +5 @@\n-a\n+b\n\
diff --git a/big.rs b/big.rs\n--- a/big.rs\n+++ b/big.rs\n@@ -1 +1 @@\n-a\n+b\n"
            .to_vec();
        // An added file whose text GitHub left out of its per-file listing.
        bytes.extend(diffz_adapters::github::patch_from_files(&[
            serde_json::json!({
                "filename": "Cargo.lock",
                "status": "added",
                "changes": 4035,
            }),
        ]));
        let patch = parse_patch(&bytes, Default::default())?;
        let target = RemoteTarget {
            provider: ProviderId::new("Hosted"),
            repository: RepositoryKey {
                host: "example.com".into(),
                id: 1,
                owner: "o".into(),
                name: "r".into(),
            },
            account: String::new(),
            pr: 1,
            target_tip: BASE.into(),
            comparison_base: BASE.into(),
            head: HEAD.into(),
            open: true,
            draft: false,
            merged: false,
            pending_review: false,
            compare: None,
            entire: None,
        };
        Ok(Snapshot::with_origin(
            "o/r#1".into(),
            patch,
            Some(target),
            vec![],
            "hosted".into(),
        ))
    }
    fn accepts(&self, _: &str) -> bool {
        true
    }
    fn source(
        &self,
        _: &RemoteTarget,
        path: &str,
        revision: &str,
        _: Cancellation,
    ) -> diffz_adapters::Result<Vec<u8>> {
        self.reads
            .lock()
            .unwrap()
            .push((path.into(), revision.into()));
        self.files
            .iter()
            .find(|(p, r, _)| *p == path && r == revision)
            .map(|(_, _, bytes)| bytes.clone())
            .ok_or_else(|| "not found".into())
    }
    fn remote(&self) -> diffz_adapters::Result<Arc<dyn ReviewRemote>> {
        Err("read-only".into())
    }
}

#[test]
fn a_hosted_review_reads_the_base_and_head_revisions_within_the_cap() {
    let temp = tempfile::tempdir().unwrap();
    let mut services = services(temp.path());
    let reads = Arc::new(Mutex::new(vec![]));
    services.register(
        Arc::new(Hosted {
            files: vec![
                ("old.rs", BASE.into(), b"base text\n".to_vec()),
                ("new.rs", HEAD.into(), b"head text\n".to_vec()),
                (
                    "big.rs",
                    HEAD.into(),
                    vec![b'x'; revisions::MAX_FILE_BYTES + 1],
                ),
                ("big.rs", BASE.into(), b"bin\0ary".to_vec()),
                ("Cargo.lock", HEAD.into(), b"[[package]]\n".to_vec()),
            ],
            reads: reads.clone(),
        }),
        false,
    );
    let request = OpenRequest::Remote {
        provider: ProviderId::new("Hosted"),
        address: "o/r#1".into(),
    };
    let s = services
        .open(request, Cancellation::default())
        .unwrap()
        .snapshot;
    assert_eq!(
        text(read(&services, &s, "new.rs", Side::Left)),
        "base text\n"
    );
    assert_eq!(
        text(read(&services, &s, "new.rs", Side::Right)),
        "head text\n"
    );
    assert_eq!(
        read(&services, &s, "big.rs", Side::Right),
        FileRead::TooLarge
    );
    assert!(matches!(
        read(&services, &s, "big.rs", Side::Left),
        FileRead::Unavailable(_)
    ));
    assert_eq!(
        read(&services, &s, "Cargo.lock", Side::Left),
        FileRead::Absent
    );
    assert_eq!(
        text(read(&services, &s, "Cargo.lock", Side::Right)),
        "[[package]]\n"
    );
    assert_eq!(
        reads.lock().unwrap()[..2],
        [
            ("old.rs".to_string(), BASE.to_string()),
            ("new.rs".to_string(), HEAD.to_string())
        ]
    );
}
