use super::*;
use diffz_core::{
    domain::{LocalCapture, LocalRepository, ProviderId, RemoteTarget, RepositoryKey},
    media::{ImageFacts, ImageFormat},
    patch::parse_patch,
};

fn review(paths: &[&str], local: bool) -> Snapshot {
    let mut patch = String::new();
    for path in paths {
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\nBinary files a/{path} and b/{path} differ\n"
        ));
    }
    let report = parse_patch(patch.as_bytes(), Default::default()).unwrap();
    let mut snapshot = Snapshot::new("images".into(), report, None, vec![]);
    if local {
        snapshot.local = Some(LocalRepository {
            root: "/var/empty/repo".into(),
            capture: LocalCapture::Compare,
            base: None,
        });
    }
    snapshot
}

pub(crate) fn hosted(paths: &[&str]) -> Snapshot {
    let snapshot = review(paths, false);
    let target = RemoteTarget {
        provider: ProviderId::GITHUB,
        repository: RepositoryKey {
            host: "github.com".into(),
            id: 1,
            owner: "owner".into(),
            name: "repo".into(),
        },
        account: "alice".into(),
        pr: 1,
        target_tip: "a".repeat(40),
        comparison_base: "b".repeat(40),
        head: "c".repeat(40),
        open: true,
        draft: false,
        merged: false,
        pending_review: false,
        compare: None,
        entire: None,
    };
    let mut snapshot = Snapshot::new(snapshot.title, snapshot.patch, Some(target), vec![]);
    for file in &mut snapshot.patch.files {
        file.image_proof = Some(diffz_core::patch::ImageProof::new(
            &snapshot.id,
            &file.id,
            false,
            None,
        ));
    }
    snapshot
}

fn ready(width: u32, height: u32, bytes: u64) -> ImageState {
    let decoded = diffz_core::media::Decoded {
        facts: ImageFacts {
            format: ImageFormat::Png,
            width,
            height,
        },
        preview: media::PreviewSize { width, height },
        animated: false,
        rgba: vec![0; width as usize * height as usize * 4],
    };
    ImageState::Ready(Ready {
        image: crate::design::texture(&decoded).unwrap(),
        facts: decoded.facts,
        preview: decoded.preview,
        animated: decoded.animated,
        source_digest: None,
        bytes,
    })
}

#[test]
fn reduced_cards_describe_the_source_but_retire_by_padded_preview_bytes() {
    let bytes = include_bytes!("../../gallery/tall.png");
    let decoded = media::decode_preview(bytes, &Budget::default(), &Default::default()).unwrap();
    let picture = || Ready {
        image: crate::design::texture(&decoded).unwrap(),
        facts: decoded.facts,
        preview: decoded.preview,
        animated: false,
        source_digest: None,
        bytes: bytes.len() as u64,
    };
    let state = ImageState::Ready(picture());
    assert_eq!(
        facts_line(&state).unwrap(),
        format!("600 × 10000 · {}", format_bytes(bytes.len() as u64))
    );
    assert_eq!(kind(&state), Some("PNG"));
    assert!(a11y_label(MediaSide::After, "tall.png", &state).contains("600 by 10000 pixels"));
    assert!(a11y_label(MediaSide::After, "tall.png", &state).ends_with(", reduced preview"));
    assert_eq!(
        dimension_change(&ready(3, 2, 1), &state, false).unwrap(),
        "Dimensions changed: 3 × 2 → 600 × 10000"
    );
    assert_eq!(
        dimension_change(&ready(3, 2, 1), &state, true).unwrap(),
        "3 × 2 → 600 × 10000"
    );

    let one = crate::design::texture_bytes(246, 4096);
    let mut store = MediaStore::new(
        diffz_core::domain::SnapshotId("review".into()),
        1,
        3 * one - 1,
    );
    for file in ["first", "second"] {
        let jobs = store.show(&FileId(file.into()));
        for job in jobs {
            store.finish(job.generation, &job.key, Outcome::Decoded(picture()));
        }
        assert_eq!(store.retained(), 2 * one);
    }
    assert_eq!(store.take_retired().len(), 2);
    assert_eq!(store.close().len(), 2);
}

#[test]
fn comparison_needs_two_equal_unreduced_stills() {
    use comparison::eligible;
    let full = ready(40, 20, 10);
    let ImageState::Ready(mut small) = ready(20, 10, 8) else {
        unreachable!()
    };
    small.facts.width = 40;
    small.facts.height = 20;
    let reduced = ImageState::Ready(small);
    assert!(eligible(&full, &full).is_ok());
    for (a, b) in [(&full, &reduced), (&reduced, &full), (&reduced, &reduced)] {
        assert!(eligible(a, b).unwrap_err().contains("reduced"));
    }
    assert!(
        eligible(&full, &ready(40, 21, 10))
            .unwrap_err()
            .contains("equal sizes")
    );
    assert!(
        eligible(&full, &ImageState::Missing)
            .unwrap_err()
            .contains("both")
    );
    let ImageState::Ready(mut animated) = full.clone() else {
        unreachable!()
    };
    animated.animated = true;
    assert!(eligible(&full, &ImageState::Ready(animated)).is_err());
}

#[test]
fn pair_identity_includes_each_texture_the_file_and_the_generation() {
    use comparison::PairId;
    let snapshot = review(&["a.png", "b.png"], true);
    let image = || match ready(4, 3, 20) {
        ImageState::Ready(r) => r,
        _ => unreachable!(),
    };
    let a = image();
    let b = image();
    let pair = |generation, file: &FileId, left: &Ready, right: &Ready| {
        let mut store = MediaStore::new(snapshot.id.clone(), generation, RETAINED_BYTES);
        for (job, ready) in store.show(file).into_iter().zip([left, right]) {
            store.finish(generation, &job.key, Outcome::Decoded(ready.clone()));
        }
        PairId::current(&store, file).unwrap()
    };
    let file = &snapshot.patch.files[0].id;
    let original = pair(1, file, &a, &b);
    assert!(original == pair(1, file, &a, &b));
    assert!(original != pair(2, file, &a, &b));
    assert!(original != pair(1, &snapshot.patch.files[1].id, &a, &b));
    assert!(original != pair(1, file, &image(), &b));
    assert!(original != pair(1, file, &a, &image()));
}

#[gpui_kit::test]
fn replacing_a_review_does_not_release_running_decodes(cx: &mut gpui_kit::TestAppContext) {
    use smol::{block_on, future::poll_once};
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };

    let mut view = cx.update(MediaView::new);
    let first = review(&["first.gif"], true);
    let second = review(&["second.gif"], true);
    let old = view.store_for(&first).show(&first.patch.files[0].id);
    assert_eq!(old.len(), 2);
    let active = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    let gate = Barrier::new(3);
    let decode = |hold| {
        peak.fetch_max(active.fetch_add(1, SeqCst) + 1, SeqCst);
        // A synchronous call cannot see cancellation while it is blocked.
        if hold {
            gate.wait();
            gate.wait();
        }
        let result = media::decode(
            include_bytes!("../../gallery/dusk.gif"),
            &Budget::default(),
            &Default::default(),
        );
        active.fetch_sub(1, SeqCst);
        result.unwrap();
    };
    std::thread::scope(|scope| {
        for _ in &old {
            let slots = view.slots.clone();
            let decode = &decode;
            scope.spawn(move || block_on(slots.run(|| decode(true))));
        }
        gate.wait();
        view.close();
        let new = view.store_for(&second).show(&second.patch.files[0].id);
        let mut pending: Vec<_> = new
            .iter()
            .map(|_| Box::pin(view.slots.run(|| decode(false))))
            .collect();
        let started = pending
            .iter_mut()
            .filter_map(|job| block_on(poll_once(job)))
            .count();
        gate.wait();
        assert!(old.iter().all(|job| job.cancel.cancelled()));
        assert_eq!(pending.len(), 2);
        assert_eq!(started, 0, "neither replacement may start early");
        for job in pending {
            block_on(job);
        }
    });
    assert_eq!(peak.load(SeqCst), 2);
    assert_eq!(active.load(SeqCst), 0);
}

#[test]
fn only_supported_binary_images_in_local_reviews_are_drawn() {
    let local = review(
        &[
            "a.png", "b.JPG", "c.jpeg", "d.gif", "e.svg", "f.bin", "g.WebP", "h.GIF",
        ],
        true,
    );
    let drawn: Vec<bool> = local
        .patch
        .files
        .iter()
        .map(|f| candidate(&local, f))
        .collect();
    assert_eq!(drawn, [true, true, true, true, false, false, true, true]);
    let paths = ["a.png", "b.gif", "c.webp"];
    let mut hosted = hosted(&paths);
    assert!(hosted.patch.files.iter().all(|f| candidate(&hosted, f)));
    for provider in [ProviderId::GITLAB, ProviderId::ENTIRE] {
        hosted.remote.as_mut().unwrap().provider = provider;
        assert!(hosted.patch.files.iter().all(|f| !candidate(&hosted, f)));
    }
    for snapshot in [review(&paths, false), hosted] {
        for file in &snapshot.patch.files {
            assert!(!candidate(&snapshot, file));
            let expected = if snapshot.remote.is_some() {
                "Image previews are available for local reviews."
            } else {
                "This review has no repository to read images from."
            };
            assert_eq!(
                unavailable_sentence(&snapshot, file).as_deref(),
                Some(expected)
            );
            assert_eq!(note_for(&snapshot, file).as_deref(), Some(expected));
        }
    }
}

/// A local review of a raw patch.
fn local_patch(patch: &str) -> Snapshot {
    let report = parse_patch(patch.as_bytes(), Default::default()).unwrap();
    let mut snapshot = Snapshot::new("images".into(), report, None, vec![]);
    snapshot.local = Some(LocalRepository {
        root: "/var/empty/repo".into(),
        capture: LocalCapture::Compare,
        base: None,
    });
    snapshot
}

#[test]
fn an_image_path_git_diffs_as_text_keeps_its_lines() {
    let local = local_patch(concat!(
        "diff --git a/pointer.png b/pointer.png
",
        "new file mode 100644
",
        "index 0000000..1111111
",
        "--- /dev/null
",
        "+++ b/pointer.png
",
        "@@ -0,0 +1,3 @@
",
        "+version https://git-lfs.github.com/spec/v1
",
        "+oid sha256:4d7a
",
        "+size 12345
",
        "diff --git a/link.png b/link.png
",
        "new file mode 120000
",
        "index 0000000..2222222
",
        "--- /dev/null
",
        "+++ b/link.png
",
        "@@ -0,0 +1 @@
",
        "+home.png
",
        "\\ No newline at end of file
",
        "diff --git a/old.png b/new.png
",
        "similarity index 100%
",
        "rename from old.png
",
        "rename to new.png
",
    ));
    let files = &local.patch.files;
    assert_eq!(files.len(), 3);
    for file in files {
        assert!(!candidate(&local, file), "{} is drawn", file.display_path());
        assert_eq!(unavailable_sentence(&local, file), None);
    }
    assert_eq!(
        note_for(&local, &files[2]).as_deref(),
        Some("Renamed from old.png. The contents are unchanged (100% similar).")
    );
}

#[test]
fn a_refresh_hint_never_replaces_known_file_contents_or_changes() {
    let snapshot = hosted(&["file.png"]);
    let report = parse_patch(
        concat!(
            "diff --git a/new.png b/new.png\nnew file mode 100644\nindex 0000000..e69de29\n",
            "diff --git a/mode.png b/mode.png\nold mode 100644\nnew mode 100755\n",
            "diff --git a/text.png b/text.png\n@@ -1 +1 @@\n-old\n+new\n",
        )
        .as_bytes(),
        Default::default(),
    )
    .unwrap();
    for file in &report.files {
        assert_eq!(note_for(&snapshot, file), file.empty_note());
    }
    let mut file = parse_patch(
        b"diff --git a/new.png b/new.png\nnew file mode 100644\n",
        Default::default(),
    )
    .unwrap()
    .files
    .remove(0);
    file.metadata.push(format!(
        "8-line change; GitHub {}",
        diffz_core::patch::OMITTED_TEXT
    ));
    assert!(note_for(&snapshot, &file).unwrap().contains("left out"));
    file.metadata.clear();
    file.image_proof = Some(diffz_core::patch::ImageProof::new(
        &snapshot.id,
        &file.id,
        false,
        Some(Side::Right),
    ));
    assert_eq!(note_for(&snapshot, &file).as_deref(), Some("Empty file."));
    assert!(!candidate(&snapshot, &file));
}

pub(crate) fn incomplete_move(empty: bool) -> Snapshot {
    let mut snapshot = Snapshot::new(
        "move".into(),
        parse_patch(b"diff --git a/move.png b/move.png\n", Default::default()).unwrap(),
        hosted(&["move.png"]).remote,
        vec![],
    );
    let file = &mut snapshot.patch.files[0];
    file.image_proof = Some(diffz_core::patch::ImageProof::new(
        &snapshot.id,
        &file.id,
        true,
        empty.then_some(Side::Right),
    ));
    snapshot
}

#[test]
fn an_empty_move_notice_requires_a_matching_github_pr() {
    let snapshot = incomplete_move(true);
    let file = &snapshot.patch.files[0];
    assert!(note_for(&snapshot, file).unwrap().contains("0 B"));
    for provider in [ProviderId::GITLAB, ProviderId::ENTIRE] {
        let mut invalid = snapshot.clone();
        invalid.remote.as_mut().unwrap().provider = provider;
        assert_eq!(note_for(&invalid, file), None);
    }
    let mut invalid = snapshot.clone();
    invalid.remote.as_mut().unwrap().head.clear();
    assert_eq!(note_for(&invalid, file), None);
    invalid.remote = None;
    assert_eq!(note_for(&invalid, file), None);
    let mut stale = snapshot.clone();
    stale.id.0.clear();
    assert_eq!(note_for(&stale, file), None);
}

#[test]
fn a_renamed_image_reads_each_side_from_its_own_path() {
    let local = local_patch(concat!(
        "diff --git a/old.png b/new.png
",
        "similarity index 80%
",
        "rename from old.png
",
        "rename to new.png
",
        "index 1111111..2222222 100644
",
        "Binary files a/old.png and b/new.png differ
",
    ));
    let file = &local.patch.files[0];
    assert!(candidate(&local, file));
    assert_eq!(side_path(file, Side::Left), "old.png");
    assert_eq!(side_path(file, Side::Right), "new.png");
    let added = review(&["a.png"], true);
    assert_eq!(side_path(&added.patch.files[0], Side::Left), "a.png");
}

#[test]
fn files_that_are_not_drawn_say_why() {
    let local = review(&["a.png", "d.gif", "e.webp", "f.bin", "g.bmp"], true);
    let said: Vec<Option<String>> = local
        .patch
        .files
        .iter()
        .map(|f| unavailable_sentence(&local, f))
        .collect();
    assert_eq!(
        said,
        [
            None,
            None,
            None,
            None,
            Some("BMP previews are not available yet.".into()),
        ]
    );
    let mut remote = hosted(&["a.png", "d.gif"]);
    assert_eq!(unavailable_sentence(&remote, &remote.patch.files[0]), None);
    remote.remote.as_mut().unwrap().provider = ProviderId::GITLAB;
    assert_eq!(
        unavailable_sentence(&remote, &remote.patch.files[0]).as_deref(),
        Some("Image previews are available for local reviews.")
    );
    assert_eq!(
        note_for(&remote, &remote.patch.files[0]).as_deref(),
        Some("Image previews are available for local reviews.")
    );
    assert_eq!(
        note_for(&local, &local.patch.files[3]).as_deref(),
        Some("Binary file. diffz does not open binary content.")
    );
    let patch_file = review(&["a.png"], false);
    assert_eq!(
        note_for(&patch_file, &patch_file.patch.files[0]).as_deref(),
        Some("This review has no repository to read images from.")
    );
    assert_eq!(
        note_for(&local, &local.patch.files[4]).as_deref(),
        Some("BMP previews are not available yet.")
    );
    let changed = parse_patch(
        b"diff --git a/d.gif b/d.gif\nold mode 100644\nnew mode 100755\nBinary files a/d.gif and b/d.gif differ\n",
        Default::default(),
    ).unwrap();
    assert_eq!(
        note_for(&remote, &changed.files[0]).as_deref(),
        Some(
            "Image previews are available for local reviews. The file mode changed (100644 → 100755)."
        )
    );
}

#[test]
fn byte_changes_use_known_counts_even_when_a_file_is_empty_or_refused() {
    let empty = ImageState::Refused {
        error: MediaError::Unsupported,
        bytes: Some(0),
        format: None,
    };
    assert_eq!(
        sentence(&empty, MediaSide::After, "empty.png").as_deref(),
        Some("Empty file.")
    );
    assert_eq!(facts_line(&empty).as_deref(), Some("0 B"));
    let image = ready(1, 1, 2048);
    assert_eq!(
        byte_change(&empty, &image).as_deref(),
        Some("Size change: +2 KB")
    );
    assert_eq!(
        byte_change(&image, &empty).as_deref(),
        Some("Size change: −2 KB")
    );
    assert_eq!(
        byte_change(&image, &ready(2, 2, 2048)).as_deref(),
        Some("Size change: 0 B")
    );
    assert_eq!(
        byte_change(&image, &ready(1, 1, 2049)).as_deref(),
        Some("Size change: +1 B")
    );
    for unknown in [
        ImageState::Pending,
        ImageState::Missing,
        ImageState::Failed("Denied".into()),
        ImageState::Refused {
            error: MediaError::Corrupt,
            bytes: None,
            format: None,
        },
    ] {
        assert_eq!(byte_change(&image, &unknown), None);
        assert_eq!(byte_change(&unknown, &image), None);
    }
}

#[test]
fn a_metadata_response_has_no_size_or_delta() {
    let state = ImageState::Failed("GitHub could not return the image.".into());
    assert_eq!(facts_line(&state), None);
    assert_eq!(byte_change(&state, &ready(420, 234, 7654)), None);
}

#[test]
fn sizes_read_the_way_the_cards_say_them() {
    assert_eq!(format_bytes(0), "0 B");
    assert_eq!(format_bytes(512), "512 B");
    assert_eq!(format_bytes(17_818), "17.4 KB");
    assert_eq!(format_bytes(16 * 1024 * 1024), "16 MB");
    assert_eq!(format_bytes(25_270_000), "24.1 MB");
}

#[test]
fn each_refusal_has_its_sentence() {
    let side = |facts: (u32, u32)| ImageState::Refused {
        error: MediaError::TooLarge {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width: facts.0,
                height: facts.1,
            },
        },
        bytes: Some(1000),
        format: Some(ImageFormat::Png),
    };
    let say = |state: &ImageState| sentence(state, MediaSide::After, "shot.png");
    assert_eq!(
        say(&side((1200, 20000))).as_deref(),
        Some(
            "This image is 1200 × 20000 px. Full-resolution previews are limited to 8192 px on a side."
        )
    );
    assert_eq!(
        say(&side((5000, 5000))).as_deref(),
        Some(
            "This image is 5000 × 5000 px. Full-resolution previews are limited to 16 million pixels."
        )
    );
    let big = ImageState::Refused {
        error: MediaError::TooManyBytes { bytes: 25_270_000 },
        bytes: Some(25_270_000),
        format: None,
    };
    assert_eq!(
        say(&big).as_deref(),
        Some("This file is 24.1 MB. diffz reads images up to 16 MB.")
    );
    let workspace = ImageState::Refused {
        error: MediaError::WebPWorkspace {
            facts: ImageFacts {
                format: ImageFormat::WebP,
                width: 64,
                height: 64,
            },
        },
        bytes: Some(4096),
        format: Some(ImageFormat::WebP),
    };
    assert_eq!(
        say(&workspace).as_deref(),
        Some("diffz can’t safely preview this WebP within its memory limit.")
    );
    assert_eq!(facts_line(&workspace).as_deref(), Some("64 × 64 · 4 KB"));
    assert_eq!(kind(&workspace), Some("WebP"));
    let unsupported = ImageState::Refused {
        error: MediaError::Unsupported,
        bytes: None,
        format: None,
    };
    assert_eq!(
        say(&unsupported).as_deref(),
        Some("This file is not a PNG, JPEG, GIF or WebP image.")
    );
    let corrupt = |format| ImageState::Refused {
        error: MediaError::Corrupt,
        bytes: Some(10),
        format,
    };
    assert_eq!(
        say(&corrupt(Some(ImageFormat::Png))).as_deref(),
        Some("Couldn't decode this PNG.")
    );
    assert_eq!(
        sentence(&corrupt(None), MediaSide::After, "photo.jpg").as_deref(),
        Some("Couldn't decode this JPEG.")
    );
    assert_eq!(
        sentence(&ImageState::Missing, MediaSide::Before, "a.png").as_deref(),
        Some("No earlier version")
    );
    assert_eq!(
        sentence(&ImageState::Missing, MediaSide::After, "a.png").as_deref(),
        Some("No later version")
    );
    assert_eq!(say(&ImageState::Pending), None);
    assert_eq!(say(&ready(2, 2, 10)), None);
}

#[test]
fn facts_are_shown_only_when_known() {
    assert_eq!(
        facts_line(&ready(1024, 768, 17_818)).as_deref(),
        Some("1024 × 768 · 17.4 KB")
    );
    assert_eq!(kind(&ready(1024, 768, 17_818)), Some("PNG"));
    let unread = ImageState::Refused {
        error: MediaError::TooManyBytes { bytes: 20 << 20 },
        bytes: Some(20 << 20),
        format: None,
    };
    assert_eq!(facts_line(&unread).as_deref(), Some("20 MB"));
    assert_eq!(kind(&unread), None);
    let refused = |bytes| ImageState::Refused {
        error: MediaError::Corrupt,
        bytes,
        format: Some(ImageFormat::WebP),
    };
    assert_eq!(facts_line(&refused(None)), None);
    assert_eq!(facts_line(&refused(Some(0))).as_deref(), Some("0 B"));
    assert_eq!(
        sentence(&refused(None), MediaSide::After, "wrong.gif").as_deref(),
        Some("Couldn't decode this WebP.")
    );
    assert_eq!(facts_line(&ImageState::Missing), None);
    assert_eq!(facts_line(&ImageState::Pending), None);
}

#[test]
fn a_size_change_is_named_only_when_both_sides_are_drawn() {
    assert_eq!(
        dimension_change(&ready(800, 600, 1), &ready(1024, 768, 1), false).as_deref(),
        Some("Dimensions changed: 800 × 600 → 1024 × 768")
    );
    assert_eq!(
        dimension_change(&ready(8, 6, 1), &ready(8, 6, 2), false),
        None
    );
    assert_eq!(
        dimension_change(&ImageState::Missing, &ready(8, 6, 2), false),
        None
    );
}

#[test]
fn a_card_is_read_with_its_side_path_and_size() {
    assert_eq!(
        a11y_label(MediaSide::Before, "logo.png", &ready(800, 600, 17_818)),
        "Before: logo.png, 800 by 600 pixels, 17.4 KB"
    );
    assert_eq!(
        a11y_label(MediaSide::After, "logo.png", &ImageState::Missing),
        "After: logo.png. No later version"
    );
}
