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

fn open(dir: &Path) -> (Services, Snapshot) {
    let gh = dir.join("gh");
    fake_cli::write_executable(&gh, include_str!("support/fake_github_images.py"));
    fs::write(dir.join("mode"), "200").unwrap();
    let mut services = Services::new(&dir.join("state"), false).unwrap();
    let reader = Arc::new(GithubReader::new(gh));
    services.register(Arc::new(GithubProvider::new(Some(reader))), false);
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
    assert_eq!(files[0].content, ContentKind::Binary);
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
        reject(&Snapshot::new(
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
        reject(&Snapshot::new(
            "review".into(),
            patch,
            snapshot.remote.clone(),
            vec![],
        ));
    }
    assert!(!dir.path().join("calls").exists());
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
