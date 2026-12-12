#![cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;

use diffz_adapters::{
    github::{GithubProvider, GithubReader},
    service::Services,
};
use diffz_core::{
    domain::*,
    patch::{ContentKind, parse_patch},
    provider::*,
    revisions::BlobRead,
};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

fn services(dir: &Path) -> Services {
    let gh = dir.join("gh");
    fake_cli::write_executable(&gh, include_str!("support/fake_github_images.py"));
    fs::write(dir.join("mode"), "200").unwrap();
    let mut services = Services::new(&dir.join("state"), false).unwrap();
    let reader = Arc::new(GithubReader::new(gh));
    services.register(Arc::new(GithubProvider::new(Some(reader))), false);
    services
}

fn open(dir: &Path) -> (Services, Snapshot) {
    let services = services(dir);
    let request = OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: "demo/art#7".into(),
    };
    let review = services.open(request, Cancellation::default()).unwrap();
    (services, review.snapshot)
}

fn read(services: &Services, snapshot: &Snapshot, index: usize, side: Side) -> BlobRead {
    services.read_blob(
        snapshot,
        &snapshot.patch.files[index].id,
        side,
        128,
        Cancellation::default(),
    )
}

#[test]
fn fork_pr_uses_the_frozen_merge_base_and_head_in_the_pr_repository() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = open(dir.path());
    assert!(snapshot.verify_identity());
    let files = &snapshot.patch.files;
    for file in &files[..4] {
        assert_eq!(
            file.content,
            ContentKind::Text,
            "no binary marker in the fallback"
        );
        assert!(
            file.image_proof
                .as_ref()
                .unwrap()
                .matches(&snapshot.id, &file.id)
        );
    }
    assert!(files[4].empty_note().unwrap().contains("left out"));
    for (i, file) in files.iter().enumerate().skip(4) {
        assert_eq!(file.content, ContentKind::Text);
        assert!(matches!(
            read(&services, &snapshot, i, Side::Right),
            BlobRead::Unavailable(_)
        ));
    }
    assert_eq!(files[5].additions(), 1);
    assert_eq!(files[6].additions(), 1);
    assert_eq!(read(&services, &snapshot, 2, Side::Left), BlobRead::Missing);
    assert_eq!(
        read(&services, &snapshot, 3, Side::Right),
        BlobRead::Missing
    );
    let mut expected = vec![];
    for (index, side, path, revision) in [
        (0, Side::Left, "scene.png", "b"),
        (0, Side::Right, "scene.png", "c"),
        (1, Side::Left, "dark/100%25%3F.png", "b"),
        (1, Side::Right, "light/%C3%A9t%C3%A9%20%231.png", "c"),
        (2, Side::Right, "new.jpg", "c"),
        (3, Side::Left, "gone.png", "b"),
    ] {
        assert!(
            matches!(read(&services, &snapshot, index, side), BlobRead::Bytes(b) if b.ends_with(b"\0image-payload-marker"))
        );
        expected.push(serde_json::json!([
            "api",
            "--hostname",
            "github.com",
            "--include",
            "--method",
            "GET",
            "-H",
            "Accept: application/vnd.github.raw+json",
            "-H",
            "X-GitHub-Api-Version: 2026-03-10",
            format!("repos/demo/art/contents/{path}?ref={}", revision.repeat(40))
        ]));
    }
    let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
    let calls: Vec<serde_json::Value> = calls
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(calls, expected);
    let resumed = services
        .open(OpenRequest::Resume(snapshot.id), Cancellation::default())
        .unwrap();
    assert!(resumed.snapshot.verify_identity());
    let marker = b"image-payload-marker";
    for entry in fs::read_dir(dir.path().join("state")).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            assert!(
                !fs::read(path)
                    .unwrap()
                    .windows(marker.len())
                    .any(|w| w == marker)
            );
        }
    }
}

#[test]
fn no_requests_for_unproven_revisions_paths_or_other_providers() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = open(dir.path());
    let mut changed = snapshot.clone();
    changed.remote.as_mut().unwrap().head = "d".repeat(40);
    let reject = |s: &Snapshot| {
        for side in [Side::Left, Side::Right] {
            assert!(matches!(
                read(&services, s, 0, side),
                BlobRead::Unavailable(_)
            ));
        }
    };
    reject(&changed);
    // A valid source identity alone must not authorize a transplanted listing.
    let moved = Snapshot::new(changed.title, changed.patch, changed.remote, vec![]);
    assert!(moved.verify_identity());
    reject(&moved);
    let mut sibling = snapshot.clone();
    sibling.patch.files[0].image_proof = snapshot.patch.files[1].image_proof.clone();
    assert!(sibling.verify_identity());
    reject(&sibling);
    let mut raw = serde_json::to_value(&snapshot).unwrap();
    raw["patch"]["files"][0]["image_proof"]["empty"] = serde_json::json!("Right");
    let tampered: Snapshot = serde_json::from_value(raw).unwrap();
    assert!(tampered.verify_identity());
    reject(&tampered);
    let unverified = parse_patch(
        b"diff --git a/scene.png b/scene.png\nBinary files differ\n",
        Default::default(),
    )
    .unwrap();
    reject(&Snapshot::new(
        "old session".into(),
        unverified,
        snapshot.remote.clone(),
        vec![],
    ));
    // Bind each proof to the modified source so a stale binding cannot mask
    // a missing provider, revision, path or file-mode check.
    let reject_with_proof = |mut invalid: Snapshot| {
        let file = &mut invalid.patch.files[0];
        file.image_proof = Some(diffz_core::patch::ImageProof::new(
            &invalid.id,
            &file.id,
            false,
            None,
        ));
        reject(&invalid);
    };
    for change in [
        |t: &mut RemoteTarget| t.provider = ProviderId::GITLAB,
        |t: &mut RemoteTarget| t.provider = ProviderId::ENTIRE,
        |t: &mut RemoteTarget| t.pr = 0,
        |t: &mut RemoteTarget| {
            t.compare = Some(CompareRefs {
                base: "main".into(),
                head: "topic".into(),
                direct: false,
            })
        },
        |t: &mut RemoteTarget| t.repository.host = "github.com/other".into(),
        |t: &mut RemoteTarget| t.repository.name = "..".into(),
        |t: &mut RemoteTarget| t.repository.id = 0,
        |t: &mut RemoteTarget| t.head = "0".repeat(40),
        |t: &mut RemoteTarget| t.comparison_base.clear(),
        |t: &mut RemoteTarget| t.head = "main".into(),
    ] {
        let mut target = snapshot.remote.clone().unwrap();
        change(&mut target);
        reject_with_proof(Snapshot::new(
            "review".into(),
            snapshot.patch.clone(),
            Some(target),
            vec![],
        ));
    }
    for patch in [
        "diff --git a/link.png b/link.png\nindex 1111111..2222222 120000\nBinary files differ\n",
        "diff --git a/sub.png b/sub.png\nindex 1111111..2222222 160000\nBinary files differ\n",
        "diff --git a/file.bin b/file.bin\nBinary files differ\n",
        "diff --git \"a/\\377.png\" \"b/\\377.png\"\nBinary files differ\n",
    ] {
        let patch = parse_patch(patch.as_bytes(), Default::default()).unwrap();
        reject_with_proof(Snapshot::new(
            "review".into(),
            patch,
            snapshot.remote.clone(),
            vec![],
        ));
    }
    assert!(!dir.path().join("calls").exists());
}

fn scenario(dir: &Path, case: &str) -> (Services, Snapshot) {
    fs::write(dir.join("case"), case).unwrap();
    open(dir)
}

#[test]
fn incomplete_moves_only_read_the_proven_head_path() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = scenario(dir.path(), "incomplete");
    let original = parse_patch(
        b"diff --git a/renamed.png b/renamed.png\ndiff --git a/copied.png b/copied.png\n",
        Default::default(),
    )
    .unwrap();
    assert_eq!(
        snapshot.id,
        Snapshot::new(String::new(), original, snapshot.remote.clone(), vec![]).id
    );
    let mut expected = Vec::new();
    for (index, status) in ["renamed", "copied"].into_iter().enumerate() {
        let file = &snapshot.patch.files[index];
        assert!(file.image_path(Side::Left).is_none());
        assert_eq!(file.image_path(Side::Right), file.new_path.as_ref());
        assert!(matches!(
            read(&services, &snapshot, index, Side::Left),
            BlobRead::Unavailable(_)
        ));
        assert!(matches!(
            read(&services, &snapshot, index, Side::Right),
            BlobRead::Bytes(_)
        ));
        expected.push(format!(
            "repos/demo/art/contents/{status}.png?ref={}",
            "c".repeat(40)
        ));
    }
    let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
    let endpoints: Vec<_> = calls
        .lines()
        .map(|l| {
            serde_json::from_str::<Vec<String>>(l)
                .unwrap()
                .pop()
                .unwrap()
        })
        .collect();
    assert_eq!(endpoints, expected);
}

#[test]
fn only_unique_matching_patch_and_listing_identities_allow_reads() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = scenario(dir.path(), "unified");
    assert_eq!(snapshot.patch.files[0].content, ContentKind::Binary);
    assert!(snapshot.verify_identity());
    let resumed = services
        .open(OpenRequest::Resume(snapshot.id), Cancellation::default())
        .unwrap()
        .snapshot;
    assert_eq!(resumed.patch.files.len(), 6);
    for index in 1..resumed.patch.files.len() {
        for side in [Side::Left, Side::Right] {
            assert!(
                matches!(
                    read(&services, &resumed, index, side),
                    BlobRead::Unavailable(_)
                ),
                "{index} {side:?}"
            );
        }
    }
    assert!(!dir.path().join("calls").exists());
    assert!(matches!(
        read(&services, &resumed, 0, Side::Left),
        BlobRead::Bytes(_)
    ));
}

#[test]
fn incomplete_moves_keep_only_verified_empty_heads_without_contents_calls() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = scenario(dir.path(), "empty-moves");
    let saved = services
        .open(
            OpenRequest::Resume(snapshot.id.clone()),
            Cancellation::default(),
        )
        .unwrap()
        .snapshot;
    for review in [&snapshot, &saved] {
        assert!(review.verify_identity());
        assert_eq!(review.patch.files.len(), 5);
        for (index, file) in review.patch.files.iter().enumerate() {
            let proof = diffz_core::revisions::github_image(review, file).unwrap();
            assert!(file.image_path(Side::Left).is_none());
            assert!(!file.is_empty_on(Side::Left));
            assert!(matches!(
                read(&services, review, index, Side::Left),
                BlobRead::Unavailable(_)
            ));
            let verified = matches!(file.display_path().as_str(), "renamed.png" | "copied.png");
            assert_eq!(proof.empty_on(Side::Right), verified);
            assert_eq!(file.is_empty_on(Side::Right), verified);
            if verified {
                assert_eq!(
                    read(&services, review, index, Side::Right),
                    BlobRead::Bytes(vec![])
                );
            }
        }
    }
    assert!(!dir.path().join("calls").exists());
}

#[test]
fn known_empty_images_keep_the_empty_note_without_a_read() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = scenario(dir.path(), "empty");
    let snapshot = services
        .open(OpenRequest::Resume(snapshot.id), Cancellation::default())
        .unwrap()
        .snapshot;
    assert!(snapshot.verify_identity());
    let file = &snapshot.patch.files[0];
    let proof = file
        .image_proof
        .as_ref()
        .expect("the listing proved the empty blob");
    assert!(proof.matches(&snapshot.id, &file.id) && proof.empty_on(Side::Right));
    assert_eq!(
        diffz_core::revisions::from_patch(file, Side::Right)
            .unwrap()
            .text(),
        Some("")
    );
    assert_eq!(file.empty_note().as_deref(), Some("Empty file."));
    assert_eq!(file.content, ContentKind::Text);
    assert!(matches!(
        read(&services, &snapshot, 0, Side::Right),
        BlobRead::Unavailable(_)
    ));
    assert!(!dir.path().join("calls").exists());
}

#[test]
fn complete_empty_object_ids_survive_resume_and_skip_only_the_proven_side() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = scenario(dir.path(), "indexed");
    let saved = services
        .open(OpenRequest::Resume(snapshot.id), Cancellation::default())
        .unwrap()
        .snapshot;
    assert!(saved.verify_identity());
    for (index, empty) in [(0, Side::Left), (1, Side::Right)] {
        assert!(saved.patch.files[index].is_empty_on(empty));
        assert_eq!(
            read(&services, &saved, index, empty),
            BlobRead::Bytes(vec![])
        );
    }
    assert!(!dir.path().join("calls").exists());
    assert!(matches!(read(&services, &saved, 0, Side::Right), BlobRead::Bytes(b) if !b.is_empty()));
    let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
    let args: Vec<String> = serde_json::from_str(&calls).unwrap();
    assert_eq!(
        args.last().unwrap(),
        &format!("repos/demo/art/contents/grown.png?ref={}", "c".repeat(40))
    );
}

#[test]
fn abbreviated_absent_and_unsupported_sides_do_not_supply_zero_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = scenario(dir.path(), "indexed");
    for index in 3..=5 {
        assert!(snapshot.patch.files[index].image_proof.is_none());
        for side in [Side::Left, Side::Right] {
            assert!(matches!(
                read(&services, &snapshot, index, side),
                BlobRead::Unavailable(_)
            ));
        }
    }
    for (index, side) in [(6, Side::Left), (7, Side::Right)] {
        assert!(!snapshot.patch.files[index].is_empty_on(side));
        assert_eq!(read(&services, &snapshot, index, side), BlobRead::Missing);
    }
    assert!(!dir.path().join("calls").exists());
    for side in [Side::Left, Side::Right] {
        assert!(!snapshot.patch.files[2].is_empty_on(side));
        assert!(matches!(read(&services, &snapshot, 2, side), BlobRead::Bytes(b) if !b.is_empty()));
    }
}

#[test]
fn truncated_image_only_reads_the_previous_version() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = scenario(dir.path(), "truncated");
    let resumed = services
        .open(OpenRequest::Resume(snapshot.id), Cancellation::default())
        .unwrap()
        .snapshot;
    assert_eq!(
        read(&services, &resumed, 0, Side::Right),
        BlobRead::Bytes(vec![])
    );
    assert!(!dir.path().join("calls").exists());
    assert!(
        matches!(read(&services, &resumed, 0, Side::Left), BlobRead::Bytes(b) if !b.is_empty())
    );
    let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
    let args: Vec<String> = serde_json::from_str(&calls).unwrap();
    assert_eq!(
        args.last().unwrap(),
        &format!("repos/demo/art/contents/empty.png?ref={}", "b".repeat(40))
    );
}

#[test]
fn reopening_a_pre_preview_review_keeps_progress_selection_draft_and_summary() {
    let dir = tempfile::tempdir().unwrap();
    let (_, current) = open(tempfile::tempdir().unwrap().path());
    // Reconstruct the saved source without any listing evidence, as in earlier releases.
    let mut legacy = serde_json::to_value(&current.patch).unwrap();
    for file in legacy["files"].as_array_mut().unwrap() {
        file.as_object_mut().unwrap().remove("image_proof");
    }
    let old = Snapshot::new(
        current.title,
        serde_json::from_value(legacy).unwrap(),
        current.remote,
        vec![],
    );
    assert_eq!(
        old.id.0,
        "082d10fc10af86a706e03e45e7db4600f97afdb3f1e091102ce67ac82dedb5f6"
    );
    let store = diffz_adapters::store::Store::open(&dir.path().join("state")).unwrap();
    store.put_snapshot(&old).unwrap();
    drop(store);
    let services = services(dir.path());
    let file = old.patch.files[1].id.clone();
    let mut view = SavedView {
        revision: 3,
        selected_file: Some(file.clone()),
        review_summary: "Review summary".into(),
        ..Default::default()
    };
    view.preferences.viewed.insert(file.0.clone(), true);
    services.save_view(&old.id, view).unwrap();
    services
        .save_draft(Draft {
            id: DraftId("comment".into()),
            snapshot: old.id.clone(),
            file: file.clone(),
            side: Side::Right,
            start_line: 0,
            line: 0,
            file_level: true,
            body: "Check the colors.".into(),
            version: 1,
            saved_version: 0,
            published: false,
        })
        .unwrap();
    let previous = services
        .open(OpenRequest::Resume(old.id.clone()), Cancellation::default())
        .unwrap();
    assert!(matches!(
        read(&services, &previous.snapshot, 0, Side::Right),
        BlobRead::Unavailable(_)
    ));
    let fresh = services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::GITHUB,
                address: "demo/art#7".into(),
            },
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(fresh.snapshot.id, old.id);
    assert_eq!(services.recent().unwrap().len(), 1);
    assert_eq!(fresh.view.selected_file.as_ref(), Some(&file));
    assert_eq!(fresh.view.preferences.viewed.get(&file.0), Some(&true));
    assert_eq!(fresh.view.review_summary, "Review summary");
    assert_eq!(fresh.drafts.len(), 1);
    assert_eq!(fresh.drafts[0].file, file);
    assert_eq!(fresh.drafts[0].body, "Check the colors.");
    assert!(!dir.path().join("calls").exists());
    assert!(matches!(
        read(&services, &fresh.snapshot, 0, Side::Right),
        BlobRead::Bytes(_)
    ));
}

#[test]
fn metadata_has_no_raw_bytes_or_known_size_even_above_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = open(dir.path());
    for mime in [
        "application/vnd.github+json; charset=utf-8",
        "Application/Problem+JSON",
        "application/json",
        "text/json",
        "application/octet-stream; metadata",
        "application/vnd.github.raw+json; charset=utf-8",
    ] {
        fs::write(dir.path().join("mode"), format!("mime:{mime}")).unwrap();
        for cap in [8, 128] {
            let result = services.read_blob(
                &snapshot,
                &snapshot.patch.files[0].id,
                Side::Left,
                cap,
                Cancellation::default(),
            );
            assert!(
                matches!(result, BlobRead::Unavailable(_)),
                "{mime}: {result:?}"
            );
        }
    }
    for mime in [
        "image/png",
        "application/octet-stream",
        "application/vnd.github.raw+json",
    ] {
        fs::write(dir.path().join("mode"), format!("mime:{mime}")).unwrap();
        assert!(
            matches!(
                read(&services, &snapshot, 0, Side::Right),
                BlobRead::Bytes(_)
            ),
            "{mime}"
        );
    }
}

#[test]
fn errors_are_distinct_and_never_echo_the_response() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = open(dir.path());
    let read_mode = |mode| {
        fs::write(dir.path().join("mode"), mode).unwrap();
        read(&services, &snapshot, 0, Side::Right)
    };
    for (mode, expected) in [
        ("401", "denied"),
        ("403", "denied"),
        ("404", "could not find"),
        ("413", "too large"),
        ("overflow", "too large"),
        ("malformed", "could not return"),
        ("html", "could not return"),
        ("302", "could not return"),
    ] {
        let result = read_mode(mode);
        assert!(
            matches!(&result, BlobRead::Unavailable(m) if m.contains(expected)),
            "{mode}"
        );
        assert!(!format!("{result:?}").contains("payload"));
    }
    assert!(matches!(read_mode("empty"), BlobRead::Bytes(b) if b.is_empty()));
    assert!(matches!(read_mode("lf"), BlobRead::Bytes(b) if b.starts_with(b"\x89PNG\r\n\r\n")));
    let result = read_mode("200");
    assert!(!format!("{result:?}").contains("payload"));
    let BlobRead::Bytes(body) = result else {
        panic!("expected image bytes")
    };
    let size = body.len() as u64;
    let capped = |cap| {
        services.read_blob(
            &snapshot,
            &snapshot.patch.files[0].id,
            Side::Left,
            cap,
            Cancellation::default(),
        )
    };
    assert_eq!(capped(size - 1), BlobRead::TooLarge { bytes: size });
    assert!(matches!(capped(size), BlobRead::Bytes(_)));
}

#[test]
fn cancelling_a_review_stops_a_running_gh_read() {
    let dir = tempfile::tempdir().unwrap();
    let (services, snapshot) = open(dir.path());
    fs::write(dir.path().join("mode"), "wait").unwrap();
    let cancel = Cancellation::default();
    std::thread::scope(|scope| {
        let read = scope.spawn(|| {
            services.read_blob(
                &snapshot,
                &snapshot.patch.files[0].id,
                Side::Right,
                128,
                cancel.clone(),
            )
        });
        let start = Instant::now();
        while !dir.path().join("calls").exists() && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        cancel.cancel();
        assert_eq!(read.join().unwrap(), BlobRead::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(dir.path().join("calls").exists());
    });
}
