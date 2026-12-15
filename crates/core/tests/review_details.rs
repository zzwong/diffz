use diffz_core::{
    domain::Snapshot,
    patch::{ParseLimits, parse_patch},
    review_details::*,
};
#[test]
fn removes_hidden_metadata_and_keeps_code_examples() {
    assert_eq!(
        visible_markdown("<!-- secret -->Hello **there**"),
        "Hello **there**"
    );
    assert_eq!(
        visible_markdown("```html\n<!-- example -->\n```"),
        "```html\n<!-- example -->\n```"
    );
    assert!(!visible_markdown("![pixel](https://example.com/x)").contains("!["));
}
#[test]
fn provider_markdown_keeps_inline_code_and_following_paragraphs() {
    for body in [
        "Use `<!--` to begin an HTML comment.\n\nDo not remove this paragraph.",
        "Keep `<!-- example -->` literal.",
        "The `<img src=\"sample.png\">` tag is an example.",
        "Use `![alt](sample.png)` for an image.",
        "Use `` `<!--` ![alt](sample.png) `` with a longer delimiter.",
        "Use `<!--\nexample -->` across lines.",
        "Пример `<!--` и `![画面](sample.png)` stays literal. 🦀",
    ] {
        assert_eq!(visible_markdown(body), body, "{body}");
    }
}
#[test]
fn provider_markdown_keeps_fence_lengths_and_literal_contents() {
    for body in [
        "```markdown\n![alt](sample.png)\n```",
        "````html\n```\n<!-- example -->\n````",
        "~~~~html\n~~~\n<!-- example -->\n~~~~",
        "```html\n```not-a-closing-fence\n<!-- example -->\n```",
        "```html\n<!-- example -->\n![alt](sample.png)\n",
        "```html\r\n<!-- example -->\r\n```\r\n",
    ] {
        assert_eq!(visible_markdown(body), body, "{body}");
    }
}
#[test]
fn provider_markdown_keeps_indented_and_nested_code() {
    for body in [
        "    <!-- example -->\n    ![alt](sample.png)  \n",
        "\t<img src=\"sample.png\">\n",
        "> ```html\n> <!-- example -->\n> ![alt](sample.png)\n> ```",
        "- Example:\n\n  ```html\n  <!-- example -->\n  ![alt](sample.png)\n  ```",
        "- Example:\n\n      <!-- example -->\n      ![alt](sample.png)\n",
    ] {
        assert_eq!(visible_markdown(body), body, "{body}");
    }
}
#[test]
fn provider_markdown_still_hides_real_metadata_and_html_images() {
    assert_eq!(
        visible_markdown("Before <!-- hidden\nmetadata -->after"),
        "Before after"
    );
    assert_eq!(
        visible_markdown("Before <IMG src=\"sample.png\"> after"),
        "Before [image] after"
    );
    assert_eq!(
        visible_markdown("Before <!-- hidden\nrest of hidden metadata"),
        "Before "
    );
    assert_eq!(
        visible_markdown("`<!-- literal -->` <!-- hidden -->tail"),
        "`<!-- literal -->` tail"
    );
}
#[test]
fn quoted_attributes_do_not_open_hidden_regions() {
    for tag in [
        r#"<img alt="<!--" src="grid.png">"#,
        "<IMG title='a > b <!--' src='grid.png'>",
        "<img\nalt='<!--'\nsrc='grid.png'>",
    ] {
        let body = format!("Before {tag} after.<!-- secret -->\n\nReview the changes below.");
        assert_eq!(
            visible_markdown(&body),
            "Before [image] after.\n\nReview the changes below."
        );
    }
    let text = "<span title='<!--'>Visible</span>";
    assert_eq!(visible_markdown(&format!("{text}<!-- hidden `code`")), text);
    assert_eq!(
        visible_markdown("Start <!-- <img alt='<!--'> hidden\n\nStill hidden"),
        "Start "
    );
}
#[test]
fn provider_markdown_suppresses_images_created_by_comment_removal() {
    assert_eq!(
        visible_markdown("!<!-- hidden -->[alt](sample.png)"),
        "[image: alt](sample.png)"
    );
    assert_eq!(
        visible_markdown("![alt][picture]\n\n[picture]: sample.png"),
        "[image: alt][picture]\n\n[picture]: sample.png"
    );
    assert_eq!(
        visible_markdown("![picture]\n\n[picture]: sample.png"),
        "[image: picture]\n\n[picture]: sample.png"
    );
}
#[test]
fn provider_markdown_keeps_legacy_hidden_state_across_code_ranges() {
    assert_eq!(
        visible_markdown("Before <!-- hidden `secret` rest"),
        "Before "
    );
    assert_eq!(
        visible_markdown("Unmatched ` then <!-- hidden -->visible."),
        "Unmatched ` then visible."
    );
}
#[test]
fn provider_markdown_does_not_join_code_delimiters_when_hiding_metadata() {
    for (body, expected) in [
        (
            "``![alt](sample.png)``<!-- hidden -->`x`",
            "``![alt](sample.png)``<!---->`x`",
        ),
        (
            "`one`<!-- first --><!-- second -->`two`",
            "`one`<!---->`two`",
        ),
        (
            "`one`<!-- hidden\nmetadata -->``two``",
            "`one`<!---->``two``",
        ),
    ] {
        assert_eq!(visible_markdown(body), expected);
    }
}
#[test]
fn old_cached_snapshot_deserializes_without_overview() {
    let s = Snapshot::new(
        "test".into(),
        parse_patch(
            include_bytes!("../../../fixtures/split-asymmetric/change.patch"),
            ParseLimits::default(),
        )
        .unwrap(),
        None,
        vec![],
    );
    let mut value = serde_json::to_value(&s).unwrap();
    value.as_object_mut().unwrap().remove("overview");
    let old: Snapshot = serde_json::from_value(value).unwrap();
    assert!(old.overview.description.is_none());
    assert!(old.verify_identity());
}
#[test]
fn momentum_does_not_skip_files() {
    let mut gate = BoundaryScroll::default();
    assert_eq!(gate.update(1, 1., false), None);
    for _ in 0..20 {
        assert_eq!(gate.update(1, 12., false), None);
    }
    // A fresh gesture pulls against the edge and turns once it has come far enough.
    assert_eq!(gate.update(1, 12., true), None);
    let mut turned = None;
    for _ in 0..20 {
        turned = gate.update(1, 12., false);
        if turned.is_some() {
            break;
        }
    }
    assert_eq!(turned, Some(1));
    assert_eq!(gate.update(1, 12., false), None);
    // Reversing at the other edge first arms it, then one fresh pull turns.
    assert_eq!(gate.update(-1, -12., true), None);
    assert_eq!(gate.update(-1, -12., true), None);
    let mut turned = None;
    for _ in 0..20 {
        turned = gate.update(-1, -12., false);
        if turned.is_some() {
            break;
        }
    }
    assert_eq!(turned, Some(-1));
}

#[test]
fn unified_context_finds_threads_from_the_other_side() {
    use diffz_core::domain::*;
    let mut snapshot = Snapshot::new(
        "test".into(),
        parse_patch(
            include_bytes!("../../../fixtures/review-flow/change.patch"),
            ParseLimits::default(),
        )
        .unwrap(),
        None,
        vec![],
    );
    let file = snapshot.patch.files[0].id.clone();
    snapshot.comments.push(ThreadComment {
        id: 1,
        root_id: 1,
        path: "src/review.rs".into(),
        side: Some(Side::Left),
        line: Some(1),
        start_line: None,
        start_side: None,
        gitlab_refs: None,
        file_level: Some(false),
        body: "text".into(),
        author: "reviewer".into(),
        commit_id: String::new(),
        created_at: None,
    });
    let point = SourcePoint {
        snapshot: snapshot.id.clone(),
        file,
        side: Side::Right,
        line: 1,
        byte_column: 0,
    };
    assert_eq!(thread_roots_at(&snapshot, &point), vec![1]);
}

#[test]
fn file_thread_has_a_location_and_appears_in_file_panel() {
    use diffz_core::domain::*;
    let mut snapshot = Snapshot::new(
        "test".into(),
        parse_patch(
            include_bytes!("../../../fixtures/review-flow/change.patch"),
            ParseLimits::default(),
        )
        .unwrap(),
        None,
        vec![],
    );
    let file = snapshot.patch.files[0].id.clone();
    let root = ThreadComment {
        id: 12,
        root_id: 12,
        path: "src/review.rs".into(),
        side: Some(Side::Right),
        line: None,
        start_line: None,
        start_side: None,
        gitlab_refs: None,
        file_level: Some(true),
        body: "file note".into(),
        author: "reviewer".into(),
        commit_id: String::new(),
        created_at: None,
    };
    snapshot.comments.push(root.clone());
    let point = SourcePoint {
        snapshot: snapshot.id.clone(),
        file,
        side: Side::Right,
        line: 0,
        byte_column: 0,
    };
    assert_eq!(
        thread_location(&snapshot, &root),
        ThreadLocation::File(point.clone())
    );
    assert_eq!(thread_roots_at(&snapshot, &point), vec![12]);
    let mut missing_line = root.clone();
    missing_line.file_level = Some(false);
    assert_eq!(
        thread_location(&snapshot, &missing_line),
        ThreadLocation::Outdated
    );
    let mut outdated = root;
    outdated.side = None;
    assert_eq!(
        thread_location(&snapshot, &outdated),
        ThreadLocation::Outdated
    );
}

#[test]
fn legacy_thread_without_anchor_kind_deserializes() {
    let mut value = serde_json::to_value(comment(1, 1, "src/review.rs")).unwrap();
    value.as_object_mut().unwrap().remove("file_level");
    let comment: diffz_core::domain::ThreadComment = serde_json::from_value(value).unwrap();
    assert_eq!(comment.file_level, None);
}

#[test]
fn legacy_line_threads_require_the_exact_side_path_and_revision() {
    use diffz_core::domain::*;
    let patch = parse_patch(b"diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -2 +2,2 @@\n-old\n+new\n+extra\n", ParseLimits::default()).unwrap();
    let mut snapshot = Snapshot::new("test".into(), patch, None, vec![comment(1, 1, "old.rs")]);
    let mut value = serde_json::to_value(&snapshot).unwrap();
    let stored = value["comments"][0].as_object_mut().unwrap();
    stored.remove("file_level");
    stored.remove("created_at");
    snapshot = serde_json::from_value(value).unwrap();
    assert!(snapshot.verify_identity());
    let mut c = snapshot.comments[0].clone();
    c.side = Some(Side::Left);
    c.line = Some(2);
    assert!(matches!(
        thread_location(&snapshot, &c),
        ThreadLocation::Line(_)
    ));
    c.line = Some(3);
    assert_eq!(thread_location(&snapshot, &c), ThreadLocation::Outdated);
    c.side = Some(Side::Right);
    assert_eq!(thread_location(&snapshot, &c), ThreadLocation::Outdated);
    c.path = "new.rs".into();
    assert!(matches!(
        thread_location(&snapshot, &c),
        ThreadLocation::Line(_)
    ));
    c.commit_id = "unverified".into();
    assert_eq!(thread_location(&snapshot, &c), ThreadLocation::Outdated);
}

fn hosted_snapshot() -> diffz_core::domain::Snapshot {
    use diffz_core::domain::*;
    Snapshot::new(
        "test".into(),
        parse_patch(
            include_bytes!("../../../fixtures/review-flow/change.patch"),
            ParseLimits::default(),
        )
        .unwrap(),
        Some(RemoteTarget {
            provider: ProviderId::GITHUB,
            repository: RepositoryKey {
                host: "github.com".into(),
                id: 1,
                owner: "o".into(),
                name: "r".into(),
            },
            account: "reviewer".into(),
            pr: 1,
            target_tip: "c".repeat(40),
            comparison_base: "a".repeat(40),
            head: "b".repeat(40),
            open: true,
            draft: false,
            merged: false,
            pending_review: false,
            compare: None,
            entire: None,
        }),
        vec![],
    )
}

#[test]
fn file_thread_from_an_older_head_is_outdated() {
    use diffz_core::domain::*;
    let mut snapshot = hosted_snapshot();
    let root = ThreadComment {
        id: 12,
        root_id: 12,
        path: "src/review.rs".into(),
        side: Some(Side::Right),
        line: None,
        start_line: None,
        start_side: None,
        gitlab_refs: None,
        file_level: Some(true),
        body: "file note".into(),
        author: "reviewer".into(),
        commit_id: "old-head".into(),
        created_at: None,
    };
    snapshot.comments.push(root.clone());
    let point = SourcePoint {
        snapshot: snapshot.id.clone(),
        file: snapshot.patch.files[0].id.clone(),
        side: Side::Right,
        line: 0,
        byte_column: 0,
    };
    assert_eq!(thread_location(&snapshot, &root), ThreadLocation::Outdated);
    assert!(thread_roots_at(&snapshot, &point).is_empty());
    let mut line = root;
    line.file_level = Some(false);
    line.line = Some(12);
    for side in [Side::Left, Side::Right] {
        line.side = Some(side);
        for revision in [
            "",
            "old-head",
            "base",
            "new-head",
            &"a".repeat(40),
            &"b".repeat(39),
            &"B".repeat(40),
            &"b".repeat(40),
        ] {
            line.commit_id = revision.into();
            assert_eq!(
                matches!(thread_location(&snapshot, &line), ThreadLocation::Line(_)),
                revision == "b".repeat(40) || revision == "B".repeat(40)
            );
        }
    }
}

#[test]
fn renamed_threads_follow_provider_paths_in_the_gutter_and_reader() {
    use diffz_core::domain::*;
    let patch = parse_patch(b"diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -10,2 +10,2 @@\n context\n-old\n+new\n", ParseLimits::default()).unwrap();
    for (provider, path, wrong) in [
        (ProviderId::GITHUB, "new.rs", "old.rs"),
        (ProviderId::GITLAB, "old.rs", "new.rs"),
    ] {
        let mut target = hosted_snapshot().remote.unwrap();
        target.provider = provider;
        let mut root = comment(1, 1, path);
        root.side = Some(Side::Left);
        root.line = Some(11);
        root.start_side = root.side;
        root.start_line = Some(10);
        root.commit_id = target.head.clone();
        if target.provider == ProviderId::GITLAB {
            root.gitlab_refs = Some(GitlabRefs {
                base_sha: target.comparison_base.clone(),
                start_sha: target.target_tip.clone(),
                ..Default::default()
            });
        }
        let mut s = Snapshot::new(
            "test".into(),
            patch.clone(),
            Some(target),
            vec![root.clone()],
        );
        let point = SourcePoint {
            snapshot: s.id.clone(),
            file: s.patch.files[0].id.clone(),
            side: Side::Left,
            line: 11,
            byte_column: 0,
        };
        let index = ThreadIndex::new(&s);
        assert_eq!(index.location(1), ThreadLocation::Line(point.clone()));
        assert!(index.markers(&point.file).contains(&(Side::Left, 11)));
        assert_eq!(index.counts().get("new.rs"), Some(&1));
        assert_eq!(thread_roots_at(&s, &point), [1]);
        let context = SourcePoint {
            side: Side::Right,
            line: 10,
            ..point.clone()
        };
        assert_eq!(thread_roots_at(&s, &context), [1]);
        let mut reply = root.clone();
        reply.id = 2;
        s.comments.push(reply);
        for invalid in [
            ThreadComment {
                path: wrong.into(),
                ..root.clone()
            },
            ThreadComment {
                start_line: Some(9),
                ..root.clone()
            },
            ThreadComment {
                start_side: Some(Side::Right),
                ..root.clone()
            },
            ThreadComment {
                commit_id: "d".repeat(40),
                ..root.clone()
            },
        ] {
            s.comments[0] = invalid;
            let index = ThreadIndex::new(&s);
            assert_eq!(index.location(1), ThreadLocation::Outdated);
            assert!(index.markers(&point.file).is_empty());
            assert!(index.roots_at(&s, &point).is_empty());
        }
    }
}

#[test]
fn gitlab_coordinates_and_paths_must_describe_one_change_after_resume() {
    use diffz_core::domain::*;
    let patch = parse_patch(b"diff --git a/old.rs b/new.rs\nrename from old.rs\nrename to new.rs\n--- a/old.rs\n+++ b/new.rs\n@@ -1,3 +1,4 @@\n context\n-old\n+new\n+extra\n last\n", Default::default()).unwrap();
    let mut target = hosted_snapshot().remote.unwrap();
    target.provider = ProviderId::GITLAB;
    let mut root = comment(1, 1, "new.rs");
    root.commit_id = target.head.clone();
    root.side = Some(Side::Right);
    root.start_side = root.side;
    root.start_line = Some(1);
    root.line = Some(4);
    root.gitlab_refs = Some(GitlabRefs {
        base_sha: target.comparison_base.clone(),
        start_sha: target.target_tip.clone(),
        other_path: Some("old.rs".into()),
        other_line: Some(3),
        other_start_line: Some(1),
        ..Default::default()
    });
    let mut s = Snapshot::new("test".into(), patch, Some(target), vec![root.clone()]);
    let check = |s: &Snapshot, valid: bool| {
        let saved: Snapshot = serde_json::from_slice(&serde_json::to_vec(s).unwrap()).unwrap();
        assert!(saved.verify_identity());
        let index = ThreadIndex::new(&saved);
        assert_eq!(matches!(index.location(1), ThreadLocation::Line(_)), valid);
        assert_eq!(!index.markers(&saved.patch.files[0].id).is_empty(), valid);
    };
    check(&s, true);
    let hash = "0973b0b779533bb9fb584987e16ebcddbfe706f1"; // a.rs, not new.rs
    s.comments[0].gitlab_refs.as_mut().unwrap().line_code = Some(format!("{hash}_3_4"));
    check(&s, false);
    s.comments[0] = root.clone();
    s.comments[0].gitlab_refs.as_mut().unwrap().other_start_line = Some(2);
    check(&s, false);
    root.start_side = None;
    root.start_line = None;
    root.gitlab_refs.as_mut().unwrap().other_start_line = None;
    for (here, there, valid) in [
        (1, 1, true),
        (2, 1, false),
        (2, 2, false),
        (4, 3, true),
        (4, 4, false),
    ] {
        root.line = Some(here);
        root.gitlab_refs.as_mut().unwrap().other_line = Some(there);
        s.comments[0] = root.clone();
        check(&s, valid);
    }
    root.side = Some(Side::Left);
    root.path = "old.rs".into();
    root.line = Some(2);
    root.gitlab_refs.as_mut().unwrap().other_line = None;
    for (path, valid) in [("different.rs", false), ("new.rs", true)] {
        root.gitlab_refs.as_mut().unwrap().other_path = Some(path.into());
        s.comments[0] = root.clone();
        check(&s, valid);
    }
}

#[test]
fn a_replacement_hunk_cannot_create_an_absent_file_side() {
    use diffz_core::domain::*;
    for (old, new, missing) in [
        ("/dev/null", "b/a.rs", Side::Left),
        ("a/a.rs", "/dev/null", Side::Right),
    ] {
        let patch =
            format!("diff --git a/a.rs b/a.rs\n--- {old}\n+++ {new}\n@@ -1 +1 @@\n-old\n+new\n");
        let mut root = comment(1, 1, "a.rs");
        root.side = Some(missing);
        root.line = Some(1);
        root.commit_id = "b".repeat(40);
        let s = Snapshot::new(
            "test".into(),
            parse_patch(patch.as_bytes(), Default::default()).unwrap(),
            hosted_snapshot().remote,
            vec![root],
        );
        let index = ThreadIndex::new(&s);
        assert_eq!(index.location(1), ThreadLocation::Outdated);
        assert!(index.markers(&s.patch.files[0].id).is_empty());
    }
}

#[test]
fn only_full_hex_revisions_are_comparable() {
    use diffz_core::domain::same_object_id;
    for size in [40, 64] {
        assert!(same_object_id(&"a".repeat(size), &"A".repeat(size)));
        assert!(!same_object_id(&"a".repeat(size), &"b".repeat(size)));
    }
    for id in ["", "abc123", "opaque", &"x".repeat(40), &"f".repeat(41)] {
        assert!(!same_object_id(id, id));
        assert!(!same_object_id(id, &id.to_uppercase()));
    }
}

#[test]
fn a_saved_comparison_must_prove_both_ends_and_both_sides() {
    use diffz_core::domain::*;
    let mut s = hosted_snapshot();
    let mut c = comment(1, 1, "src/review.rs");
    c.body = "Keep this".into();
    c.commit_id = "B".repeat(40);
    c.line = Some(12);
    c.side = Some(Side::Left);
    c.start_line = Some(11);
    for side in [None, Some(Side::Right)] {
        c.start_side = side;
        assert_eq!(thread_location(&s, &c), ThreadLocation::Outdated);
    }
    c.start_side = c.side;
    assert!(matches!(thread_location(&s, &c), ThreadLocation::Line(_)));
    let mut remote = s.remote.take().unwrap();
    remote.provider = ProviderId::GITLAB;
    s = Snapshot::new("test".into(), s.patch, Some(remote), vec![c.clone()]);
    let legacy = serde_json::to_value(&s).unwrap();
    assert!(legacy["comments"][0].get("gitlab_refs").is_none());
    let legacy: Snapshot = serde_json::from_value(legacy).unwrap();
    assert!(legacy.verify_identity());
    assert_eq!(legacy.comments[0].body, "Keep this");
    assert_eq!(
        thread_location(&legacy, &legacy.comments[0]),
        ThreadLocation::Outdated
    );
    for (base, start, verified) in [
        ("A", "C", true),
        ("d", "c", false),
        ("a", "d", false),
        ("", "c", false),
        ("a", "", false),
    ] {
        c.gitlab_refs = Some(GitlabRefs {
            base_sha: base.repeat(40),
            start_sha: start.repeat(40),
            ..Default::default()
        });
        s.comments[0] = c.clone();
        let saved: Snapshot = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert!(saved.verify_identity());
        assert_eq!(saved.id, legacy.id);
        assert_eq!(
            matches!(
                thread_location(&saved, &saved.comments[0]),
                ThreadLocation::Line(_)
            ),
            verified
        );
    }
}

#[test]
fn fresh_gesture_after_reaching_boundary_pulls_to_the_threshold() {
    use diffz_core::scroll::PULL_THRESHOLD;
    let mut gate = BoundaryScroll::default();
    assert_eq!(gate.update(0, 100., false), None);
    assert_eq!(gate.update(1, 20., true), None);
    assert!(gate.progress() > 0.);
    assert_eq!(gate.update(1, PULL_THRESHOLD, false), Some(1));
}

#[test]
fn short_timestamp_trims_rfc3339_to_minutes() {
    use diffz_core::review_details::short_timestamp;
    assert_eq!(short_timestamp("2026-09-04T14:22:31Z"), "2026-09-04 14:22");
    assert_eq!(
        short_timestamp("2026-09-04T14:22:31.123+02:00"),
        "2026-09-04 14:22"
    );
    assert_eq!(short_timestamp("yesterday"), "yesterday");
    assert_eq!(short_timestamp(""), "");
}

fn comment(id: u64, root_id: u64, path: &str) -> diffz_core::domain::ThreadComment {
    use diffz_core::domain::ThreadComment;
    ThreadComment {
        id,
        root_id,
        path: path.into(),
        side: None,
        line: None,
        start_line: None,
        start_side: None,
        gitlab_refs: None,
        file_level: None,
        body: String::new(),
        author: "reviewer".into(),
        commit_id: String::new(),
        created_at: None,
    }
}

#[test]
fn suggestion_counts_and_previews_follow_the_provider_across_replies() {
    use diffz_core::domain::ProviderId;
    let mut snapshot = hosted_snapshot();
    let mut root = comment(1, 1, "a.rs");
    root.line = Some(3);
    root.body = concat!(
        "   ````suggestion\r\n```rust\r\n\tfn main() {}\r\n```\r\n  `````\t\r\n",
        "```suggestion:-0+0\nx\n```\n```suggestion:-1+0\n```\n",
        "[Read][ref]\n\n<!-- hidden -->\n\n[ref]: #visible"
    )
    .into();
    let mut reply = comment(2, 1, "a.rs");
    reply.body = "```suggestion:-1+2\nnew\n```".into();
    snapshot.comments = vec![root, reply];
    for (provider, expected) in [(ProviderId::GITLAB, 4), (ProviderId::GITHUB, 1)] {
        snapshot.remote.as_mut().unwrap().provider = provider;
        let index = ThreadIndex::new(&snapshot);
        assert_eq!(
            index.suggestion_count(&snapshot, index.group(1).unwrap()),
            expected
        );
        let prose: String = index
            .message(&snapshot, 0)
            .iter()
            .filter_map(|part| match part {
                ThreadPart::Markdown(text) => Some(text.source.as_str()),
                _ => None,
            })
            .collect();
        assert!(!prose.contains("hidden") && !prose.contains("fn main"));
        assert_eq!(prose.contains(":-0+0"), expected == 1);
        assert!(prose.contains("[Read](#visible)"));
    }
}

#[test]
fn only_line_threads_project_suggestions_and_reloading_the_same_patch_replaces_them() {
    let mut snapshot = hosted_snapshot();
    let mut root = comment(1, 1, "a.rs");
    root.file_level = Some(false);
    let mut reply = comment(2, 1, "a.rs");
    reply.line = Some(4);
    reply.body = format!("```suggestion\n{}\t \n```", "é".repeat(1024));
    snapshot.comments = vec![reply, root];
    let index = ThreadIndex::new(&snapshot);
    let group = index.group(1).unwrap();
    assert!(group.unique_root && group.line_thread);
    assert_eq!(index.location(1), ThreadLocation::Outdated);
    assert_eq!(index.suggestion_count(&snapshot, group), 1);
    let [ThreadPart::Suggestion(code)] = index.message(&snapshot, 0) else {
        panic!()
    };
    assert_eq!(&*code.text, format!("{}\t \n", "é".repeat(1024)));
    snapshot.comments[1].file_level = Some(true);
    let files = ThreadIndex::new(&snapshot);
    assert_eq!(
        files.suggestion_count(&snapshot, files.group(1).unwrap()),
        0
    );
    assert_eq!(
        files.message(&snapshot, 0),
        [ThreadPart::Markdown(
            snapshot.comments[0].body.clone().into()
        )]
    );
    snapshot.comments.truncate(1);
    let orphan = ThreadIndex::new(&snapshot);
    assert!(!orphan.group(1).unwrap().unique_root);
    assert_eq!(orphan.location(1), ThreadLocation::Outdated);
    snapshot
        .comments
        .extend([comment(1, 1, "a.rs"), comment(1, 1, "a.rs")]);
    assert!(!ThreadIndex::new(&snapshot).group(1).unwrap().unique_root);
}

#[test]
fn thread_counts_sums_root_threads_per_file_ignoring_replies() {
    let comments = vec![
        comment(1, 1, "a.rs"),
        comment(2, 2, "a.rs"),
        comment(3, 1, "a.rs"), // reply on thread 1
        comment(4, 4, "b.rs"),
    ];
    let counts = thread_counts(&comments);
    assert_eq!(
        counts,
        std::collections::BTreeMap::from([("a.rs".into(), 2), ("b.rs".into(), 1)])
    );
}

#[test]
fn reviewed_progress_counts_viewed_files_and_total() {
    use std::collections::BTreeMap;
    let viewed = BTreeMap::from([("a.rs".into(), true), ("b.rs".into(), true)]);
    let files = vec!["a.rs".into(), "b.rs".into(), "d.rs".into()];
    assert_eq!(reviewed_progress(&viewed, &files), (2, 3));
    assert_eq!(reviewed_progress(&BTreeMap::new(), &[]), (0, 0));
}
#[test]
fn review_decision_follows_each_reviewer_s_latest_ruling() {
    use diffz_core::review_details::{ReviewDecision, review_decision};
    assert_eq!(
        review_decision([("a", "COMMENTED"), ("b", "PENDING")]),
        None
    );
    assert_eq!(
        review_decision([("a", "APPROVED"), ("b", "CHANGES_REQUESTED")]),
        Some(ReviewDecision::ChangesRequested)
    );
    assert_eq!(
        review_decision([("a", "CHANGES_REQUESTED"), ("a", "APPROVED")]),
        Some(ReviewDecision::Approved)
    );
    assert_eq!(
        review_decision([("a", "APPROVED"), ("a", "DISMISSED")]),
        None
    );
    assert_eq!(
        ReviewDecision::ChangesRequested.label(),
        "changes requested"
    );
}
fn release(tag: &str, shas: &[&str], files: &[(&str, Option<&str>)]) -> Release {
    Release {
        tag: Some(tag.into()),
        commit: shas.last().map_or_else(String::new, |s| s.to_string()),
        date: None,
        commits: shas.len() as u64,
        files: files
            .iter()
            .map(|(path, previous)| ReleaseFile {
                path: path.to_string(),
                additions: 1,
                deletions: 1,
                previous: previous.map(str::to_owned),
            })
            .collect(),
        notes: None,
        url: None,
        shas: shas.iter().map(|s| s.to_string()).collect(),
    }
}
#[test]
fn releases_follow_a_file_renamed_in_the_range() {
    // v2 renames old.rs to new.rs; v3 renames it again to last.rs.
    let releases = [
        release("v1", &["a"], &[("old.rs", None), ("other.rs", None)]),
        release("v2", &["b"], &[("new.rs", Some("old.rs"))]),
        release("v3", &["c"], &[("last.rs", Some("new.rs"))]),
        release("v4", &["d"], &[("last.rs", None)]),
    ];
    let by_path = releases_by_path(&releases);
    assert_eq!(by_path["last.rs"], [0, 1, 2, 3]);
    assert_eq!(by_path["other.rs"], [0]);
    assert!(!by_path.contains_key("old.rs") && !by_path.contains_key("new.rs"));
}
#[test]
fn blame_ranges_map_to_the_release_that_added_their_commit() {
    let releases = [
        release("v1", &["a1", "a2"], &[("f.rs", None)]),
        release("v2", &["b1"], &[("f.rs", None)]),
    ];
    let ranges = [
        (8, 9, "b1".to_string()),
        (1, 3, "before".to_string()),
        (4, 4, "a2".to_string()),
    ];
    let found = attribute(&releases, &ranges);
    assert_eq!(
        found
            .iter()
            .map(|b| (b.start, b.end, b.release))
            .collect::<Vec<_>>(),
        [(4, 4, 0), (8, 9, 1)]
    );
    let mut overview = Overview {
        releases: releases.to_vec(),
        ..Default::default()
    };
    overview.blame.insert("f.rs".into(), Some(found));
    assert_eq!(overview.blamed("f.rs", 9).map(|b| b.release), Some(1));
    for line in [2, 5, 10] {
        assert!(overview.blamed("f.rs", line).is_none(), "{line}");
    }
    assert!(overview.blamed("g.rs", 4).is_none());
}
#[test]
fn only_added_rows_take_a_release() {
    use diffz_core::patch::{PatchRow, RowKind};
    let releases = [
        release("v1", &["a"], &[("f.rs", None)]),
        release("v2", &["b"], &[("f.rs", None)]),
    ];
    let mut overview = Overview {
        releases: releases.to_vec(),
        ..Default::default()
    };
    let blamed = attribute(&releases, &[(1, 10, "b".into())]);
    overview.blame.insert("f.rs".into(), Some(blamed));
    let row = |kind, old_line, new_line| {
        PatchRow::new(
            old_line,
            new_line,
            "x".into(),
            diffz_core::domain::LineEnding::Lf,
            kind,
        )
    };
    let added = row(RowKind::Added, None, Some(3));
    assert_eq!(
        overview
            .row_release("f.rs", added.view())
            .map(|b| b.release),
        Some(1)
    );
    // Blame at the head covers context too, and cannot see removals.
    assert!(
        overview
            .row_release("f.rs", row(RowKind::Context, Some(3), Some(4)).view())
            .is_none()
    );
    assert!(
        overview
            .row_release("f.rs", row(RowKind::Removed, Some(3), None).view())
            .is_none()
    );
    assert_eq!(removed_in(&[]), "Removed in this range");
    assert_eq!(removed_in(&["v2"]), "Removed in v2");
    assert_eq!(removed_in(&["v1", "v2"]), "Removed in one of: v1, v2");
    assert_eq!(
        removed_in(&["v1", "v2", "v3", "v4", "v5"]),
        "Removed in one of 5 releases, v1 to v5"
    );
}
#[test]
fn blame_is_wanted_once_per_file_and_only_across_releases() {
    let s = Snapshot::new(
        "test".into(),
        parse_patch(
            include_bytes!("../../../fixtures/split-asymmetric/change.patch"),
            ParseLimits::default(),
        )
        .unwrap(),
        None,
        vec![],
    );
    let file = &s.patch.files[0];
    let path = file.display_path();
    let mut overview = Overview {
        releases: vec![release("v1", &["a"], &[(&path, None)])],
        ..Default::default()
    };
    assert_eq!(blame_span(&overview, file), None);
    // Releases saved before they carried their commits could attribute nothing.
    overview.releases.push(release("v2", &[], &[(&path, None)]));
    overview.releases[0].shas.clear();
    assert_eq!(blame_span(&overview, file), None);
    overview.releases[1] = release("v2", &["b"], &[(&path, None)]);
    let added: Vec<u32> = file
        .hunks
        .iter()
        .flat_map(|h| h.rows.iter())
        .filter(|r| r.kind == diffz_core::patch::RowKind::Added)
        .filter_map(|r| r.new_line())
        .collect();
    assert_eq!(
        blame_span(&overview, file),
        Some((*added.iter().min().unwrap(), *added.iter().max().unwrap()))
    );
    // A file read once, even one that failed, is not asked for again; failures share one warning.
    overview.blame.insert(path.clone(), None);
    assert_eq!(blame_span(&overview, file), None);
    assert!(overview.unblamed_warning().unwrap().contains(&path));
    overview.blame.insert("b.rs".into(), None);
    overview.blame.insert("c.rs".into(), Some(vec![]));
    let warning = overview.unblamed_warning().unwrap();
    assert!(
        warning.starts_with(UNBLAMED) && warning.contains("2 files"),
        "{warning}"
    );
    // Failures last only the session, so a snapshot saved and read back asks for them again.
    let back: Overview = serde_json::from_str(&serde_json::to_string(&overview).unwrap()).unwrap();
    assert_eq!(back.blame.keys().collect::<Vec<_>>(), ["c.rs"]);
    assert!(back.unblamed_warning().is_none());
    assert!(blame_span(&back, file).is_some());
}
#[test]
fn blame_lands_only_on_the_snapshot_it_was_read_from() {
    use std::sync::Arc;
    let from = Arc::new(Snapshot::new(
        "test".into(),
        parse_patch(
            include_bytes!("../../../fixtures/split-asymmetric/change.patch"),
            ParseLimits::default(),
        )
        .unwrap(),
        None,
        vec![],
    ));
    let found: BlameRead = [("a.rs".to_string(), Some(vec![]))].into();
    let merged = with_blame(&from, found);
    assert!(merged.overview.blame.contains_key("a.rs") && from.overview.blame.is_empty());
    assert!(blame_applies(&from, &from));
    // A reload in between keeps the id but replaces the snapshot, so the read is dropped.
    let reloaded = Arc::new((*from).clone());
    assert_eq!(reloaded.id, from.id);
    assert!(!blame_applies(&reloaded, &from));
}

fn session(id: &str) -> AgentSession {
    AgentSession {
        id: id.into(),
        agent: Some("Claude Code".into()),
        model: None,
        started_at: None,
        last_activity_at: Some("2026-11-05T11:00:00Z".into()),
    }
}
#[test]
fn session_coverage_lines_never_read_as_empty_unless_complete() {
    let rows = vec![session("a"), session("b"), session("c")];
    let line = |coverage, rows: &Vec<AgentSession>| {
        AgentSessions {
            coverage,
            rows: rows.clone(),
            url: None,
        }
        .coverage_line()
    };
    let empty = "Entire reports no indexed sessions for this range. This does not rule out unrecorded work.";
    assert_eq!(line(SessionCoverage::Complete, &vec![]), empty);
    assert_eq!(
        line(SessionCoverage::Complete, &rows),
        "All indexed sessions for this range"
    );
    assert_eq!(
        line(SessionCoverage::More, &rows),
        "More sessions exist; showing 3"
    );
    for coverage in [
        SessionCoverage::More,
        SessionCoverage::Incomplete,
        SessionCoverage::Unavailable,
    ] {
        assert_ne!(line(coverage, &vec![]), empty, "{coverage:?}");
    }
    assert_eq!(
        line(SessionCoverage::Incomplete, &vec![]),
        "Session history is incomplete"
    );
    assert_eq!(
        line(SessionCoverage::Unavailable, &vec![]),
        "Session metadata is unavailable"
    );
}
#[test]
fn session_coverage_from_a_newer_release_loads_as_unavailable() {
    let got: AgentSessions =
        serde_json::from_str(r#"{"coverage":"partially_indexed","rows":[{"id":"s1"}]}"#).unwrap();
    assert_eq!(got.coverage, SessionCoverage::Unavailable);
    assert_eq!(got.rows[0].agent, None);
}
#[test]
fn overviews_without_sessions_serialize_as_before() {
    let old = r#"{"description":null,"author":null,"decision":null,"checks":[],"notices":["Entire session s1 · Claude Code"],"captured_at":null,"conversation":[]}"#;
    let overview: Overview = serde_json::from_str(old).unwrap();
    assert!(overview.sessions.is_none());
    assert_eq!(serde_json::to_string(&overview).unwrap(), old);
}
#[test]
fn short_session_ids_keep_the_leading_characters() {
    assert_eq!(session("session-1").short_id(), "session-1");
    assert_eq!(
        session("0193a7b2-4c1d-7e8f-9a0b-1c2d3e4f5a6b").short_id(),
        "0193a7b2-4c1…"
    );
}
