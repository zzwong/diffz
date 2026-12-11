//! Raw file bytes from local Git, for content that is not text: both sides of every kind of
//! change, the working tree, the size cap, and what a session leaves in the state directory.
use diffz_adapters::service::Services;
use diffz_core::{
    domain::*,
    patch::FileChange,
    provider::*,
    revisions::{self, BlobRead},
};
use std::{path::Path, process::Command};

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
const MARKER: &[u8] = b"pixels-that-must-stay-out-of-the-state-directory";
/// Bytes that start like a PNG and hold NULs, a marker and a seed, so two pictures differ.
fn picture(seed: u8, len: usize) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    bytes.extend_from_slice(MARKER);
    bytes.push(0);
    while bytes.len() < len {
        bytes.push((bytes.len() as u8).wrapping_mul(seed) ^ seed);
    }
    bytes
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
const CAP: u64 = 1024 * 1024;
fn blob(services: &Services, snapshot: &Snapshot, path: &str, side: Side) -> BlobRead {
    blob_capped(services, snapshot, path, side, CAP)
}
fn blob_capped(
    services: &Services,
    snapshot: &Snapshot,
    path: &str,
    side: Side,
    cap: u64,
) -> BlobRead {
    services.read_blob(
        snapshot,
        &file(snapshot, path).id,
        side,
        cap,
        Cancellation::default(),
    )
}
fn open(services: &Services, request: OpenRequest) -> Snapshot {
    services
        .open(request, Cancellation::default())
        .unwrap()
        .snapshot
}

#[test]
fn a_compare_reads_each_side_of_a_modified_added_deleted_and_renamed_image() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    repository(&root);
    std::fs::write(root.join("changed.png"), picture(3, 600)).unwrap();
    std::fs::write(root.join("gone.png"), picture(5, 300)).unwrap();
    std::fs::write(root.join("old name.png"), picture(7, 400)).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    git(&root, &["checkout", "-b", "change"]);
    std::fs::write(root.join("changed.png"), picture(4, 700)).unwrap();
    std::fs::write(root.join("new.png"), picture(9, 200)).unwrap();
    git(&root, &["rm", "-q", "gone.png"]);
    git(&root, &["mv", "old name.png", "new name.png"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "change"]);
    let services = services(&temp.path().join("state"));
    let s = open(
        &services,
        OpenRequest::LocalGit {
            root: root.clone(),
            base: "main".into(),
            head: "HEAD".into(),
        },
    );

    assert_eq!(
        blob(&services, &s, "changed.png", Side::Left),
        BlobRead::Bytes(picture(3, 600))
    );
    assert_eq!(
        blob(&services, &s, "changed.png", Side::Right),
        BlobRead::Bytes(picture(4, 700))
    );
    assert_eq!(
        blob(&services, &s, "new.png", Side::Left),
        BlobRead::Missing
    );
    assert_eq!(
        blob(&services, &s, "new.png", Side::Right),
        BlobRead::Bytes(picture(9, 200))
    );
    assert_eq!(
        blob(&services, &s, "gone.png", Side::Left),
        BlobRead::Bytes(picture(5, 300))
    );
    assert_eq!(
        blob(&services, &s, "gone.png", Side::Right),
        BlobRead::Missing
    );

    let renamed = file(&s, "new name.png");
    assert!(renamed.old_oid.is_none() && renamed.new_oid.is_none());
    for side in [Side::Left, Side::Right] {
        assert_eq!(
            blob(&services, &s, "new name.png", side),
            BlobRead::Bytes(picture(7, 400)),
            "{side:?}"
        );
    }
    assert!(picture(3, 600).contains(&0));
}

#[test]
fn a_blob_over_the_cap_reports_its_size_and_returns_no_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    repository(&root);
    std::fs::write(root.join("big.png"), picture(3, 5000)).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    std::fs::write(root.join("big.png"), picture(4, 6000)).unwrap();
    std::fs::write(root.join("untracked.png"), picture(6, 7000)).unwrap();
    git(&root, &["add", "big.png"]);
    git(&root, &["commit", "-m", "change"]);
    std::fs::write(root.join("big.png"), picture(8, 8000)).unwrap();
    let services = services(&temp.path().join("state"));
    let committed = open(
        &services,
        OpenRequest::LocalGit {
            root: root.clone(),
            base: "HEAD~1".into(),
            head: "HEAD".into(),
        },
    );
    assert_eq!(
        blob_capped(&services, &committed, "big.png", Side::Left, 4999),
        BlobRead::TooLarge { bytes: 5000 }
    );
    assert_eq!(
        blob_capped(&services, &committed, "big.png", Side::Right, 5999),
        BlobRead::TooLarge { bytes: 6000 }
    );
    assert_eq!(
        blob_capped(&services, &committed, "big.png", Side::Left, 5000),
        BlobRead::Bytes(picture(3, 5000))
    );

    let worktree = open(&services, OpenRequest::LocalWorktree(root.clone()));
    assert_eq!(
        blob_capped(&services, &worktree, "big.png", Side::Right, 100),
        BlobRead::TooLarge { bytes: 8000 }
    );
    assert_eq!(
        blob_capped(&services, &worktree, "untracked.png", Side::Right, 100),
        BlobRead::TooLarge { bytes: 7000 }
    );
}

#[test]
fn a_working_tree_review_reads_disk_while_it_matches_the_capture() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    repository(&root);
    for name in ["kept.png", "edited.png", "removed.png", "linked.png"] {
        std::fs::write(root.join(name), picture(3, 500)).unwrap();
    }
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    for name in ["kept.png", "edited.png", "removed.png", "linked.png"] {
        std::fs::write(root.join(name), picture(4, 650)).unwrap();
    }
    std::fs::write(root.join("fresh.png"), picture(6, 333)).unwrap();
    let services = services(&temp.path().join("state"));
    let s = open(&services, OpenRequest::LocalWorktree(root.clone()));

    assert_eq!(
        blob(&services, &s, "kept.png", Side::Left),
        BlobRead::Bytes(picture(3, 500))
    );
    assert_eq!(
        blob(&services, &s, "kept.png", Side::Right),
        BlobRead::Bytes(picture(4, 650))
    );
    assert_eq!(
        blob(&services, &s, "fresh.png", Side::Left),
        BlobRead::Missing
    );
    assert_eq!(
        blob(&services, &s, "fresh.png", Side::Right),
        BlobRead::Bytes(picture(6, 333))
    );

    std::fs::write(root.join("edited.png"), picture(5, 650)).unwrap();
    std::fs::remove_file(root.join("removed.png")).unwrap();
    std::fs::remove_file(root.join("linked.png")).unwrap();
    #[cfg(unix)]
    {
        std::fs::write(root.join("target.png"), picture(4, 650)).unwrap();
        std::os::unix::fs::symlink("target.png", root.join("linked.png")).unwrap();
    }
    std::fs::write(root.join("fresh.png"), picture(7, 333)).unwrap();
    let changed = BlobRead::Unavailable(revisions::DISK_CHANGED.into());
    for name in ["edited.png", "removed.png", "fresh.png"] {
        assert_eq!(blob(&services, &s, name, Side::Right), changed, "{name}");
    }
    #[cfg(unix)]
    assert_eq!(blob(&services, &s, "linked.png", Side::Right), changed);
    assert_eq!(
        blob(&services, &s, "edited.png", Side::Left),
        BlobRead::Bytes(picture(3, 500))
    );
}

#[test]
fn a_staged_review_reads_the_index_and_not_the_working_file() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    repository(&root);
    std::fs::write(root.join("a.png"), picture(3, 500)).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    std::fs::write(root.join("a.png"), picture(4, 600)).unwrap();
    git(&root, &["add", "a.png"]);
    std::fs::write(root.join("a.png"), picture(5, 700)).unwrap();
    let services = services(&temp.path().join("state"));
    let s = open(&services, OpenRequest::LocalIndex(root.clone()));
    assert_eq!(
        blob(&services, &s, "a.png", Side::Right),
        BlobRead::Bytes(picture(4, 600))
    );
}

#[test]
fn reviews_without_a_repository_have_no_blobs() {
    let temp = tempfile::tempdir().unwrap();
    let services = services(temp.path());
    let patch = temp.path().join("one.patch");
    std::fs::write(
        &patch,
        "diff --git a/new.png b/new.png\nnew file mode 100644\nindex 0000000..e69de29\nBinary files /dev/null and b/new.png differ\n\
         diff --git a/old.png b/old.png\nindex 1111111..2222222 100644\nBinary files a/old.png and b/old.png differ\n",
    )
    .unwrap();
    let s = open(&services, OpenRequest::Patch(patch));
    assert_eq!(
        blob(&services, &s, "new.png", Side::Left),
        BlobRead::Missing
    );
    assert!(matches!(
        blob(&services, &s, "new.png", Side::Right),
        BlobRead::Unavailable(_)
    ));
    assert!(matches!(
        blob(&services, &s, "old.png", Side::Left),
        BlobRead::Unavailable(_)
    ));
}

fn files_under(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push(path);
        }
    }
}

#[test]
fn reading_blobs_leaves_no_image_bytes_in_the_state_directory() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("repo");
    let state = temp.path().join("state");
    repository(&root);
    std::fs::write(root.join("a.png"), picture(3, 500)).unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-m", "base"]);
    std::fs::write(root.join("a.png"), picture(4, 600)).unwrap();
    std::fs::write(root.join("b.png"), picture(6, 333)).unwrap();
    let services = services(&state);
    let s = open(&services, OpenRequest::LocalWorktree(root.clone()));
    for (name, side) in [
        ("a.png", Side::Left),
        ("a.png", Side::Right),
        ("b.png", Side::Right),
    ] {
        assert!(matches!(
            blob(&services, &s, name, side),
            BlobRead::Bytes(_)
        ));
    }
    drop(services);
    let mut files = vec![];
    files_under(&state, &mut files);
    assert!(!files.is_empty());
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        assert!(
            !bytes.windows(MARKER.len()).any(|w| w == MARKER),
            "{} holds image bytes",
            path.display()
        );
    }
}
