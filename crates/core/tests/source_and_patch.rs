use diffz_core::domain::{
    LineEnding, RepoPath, Side, Snapshot, SourceDocument, SourcePoint, SourceSelection,
};
use diffz_core::inline::word_diff;
use diffz_core::patch::{ChangeKind, ContentKind, ParseLimits, PatchError, parse_patch};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/../../fixtures/{name}/change.patch",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}
#[test]
fn source_bytes_and_endings_are_not_normalized() {
    let d = SourceDocument::from_utf8(b"a\r\nb".to_vec()).unwrap();
    assert_eq!(d.raw_bytes(), b"a\r\nb");
    assert_eq!(d.line_text(1), Some("a"));
    assert_eq!(d.lines()[0].ending, LineEnding::CrLf);
    assert_eq!(d.lines()[1].ending, LineEnding::None);
    assert_eq!(d.line_text(0), None);
}
#[test]
fn no_phantom_eof_line() {
    for (s, n) in [("", 0), ("\n", 1), ("a\n", 1), ("a\n\n", 2), ("a\nb", 2)] {
        assert_eq!(
            SourceDocument::from_utf8(s.as_bytes().to_vec())
                .unwrap()
                .lines()
                .len(),
            n
        );
    }
}
#[test]
fn source_rejects_invalid_utf8() {
    assert!(SourceDocument::from_utf8(vec![255]).is_err());
}
#[test]
fn source_positions_validate_boundaries() {
    let d = SourceDocument::from_utf8("é\t中\r\nz".as_bytes().to_vec()).unwrap();
    assert!(d.offset(1, 1).is_err());
    assert_eq!(d.offset(1, 2).unwrap(), 2);
    assert_eq!(d.offset(2, 0).unwrap(), 8);
}
#[test]
fn ordinary_fixture_patches_parse() {
    for name in [
        "markdown-prose",
        "markdown-url",
        "unicode",
        "crlf-to-lf",
        "eof-newline",
        "markdown-whitespace",
        "split-asymmetric",
        "quoted-path",
        "mode-only",
        "rename-only",
        "large-line",
        "many-lines",
    ] {
        let p = parse_patch(&fixture(name), ParseLimits::default())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!p.files.is_empty(), "{name}");
    }
}
#[test]
fn malformed_counts_are_not_complete() {
    assert!(matches!(
        parse_patch(&fixture("malformed-hunk"), ParseLimits::default()),
        Err(PatchError::Malformed { .. })
    ));
}
#[test]
fn combined_is_explicitly_unsupported() {
    assert!(matches!(
        parse_patch(&fixture("combined-diff"), ParseLimits::default()),
        Err(PatchError::Unsupported(_))
    ));
}
#[test]
fn parser_limits_fail_before_dropping_rows() {
    let limits = ParseLimits {
        max_rows: 1,
        ..ParseLimits::default()
    };
    assert!(matches!(
        parse_patch(&fixture("markdown-prose"), limits),
        Err(PatchError::Limit(_))
    ));
}
#[test]
fn eof_metadata_survives() {
    let p = parse_patch(&fixture("eof-newline"), ParseLimits::default()).unwrap();
    assert!(
        p.files[0]
            .hunks
            .iter()
            .flat_map(|h| h.rows.iter())
            .any(|r| r.ending == LineEnding::None)
    );
}
#[test]
fn rename_and_mode_only_are_visible() {
    let p = parse_patch(&fixture("rename-only"), ParseLimits::default()).unwrap();
    assert_eq!(p.files[0].kind, ChangeKind::Renamed);
    let p = parse_patch(&fixture("mode-only"), ParseLimits::default()).unwrap();
    assert_ne!(p.files[0].old_mode, p.files[0].new_mode);
}
#[test]
fn binary_is_not_a_text_change() {
    let p = parse_patch(
        b"diff --git a/p.png b/p.png\nindex a..b 100644\nBinary files a/p.png and b/p.png differ\n",
        ParseLimits::default(),
    )
    .unwrap();
    assert_eq!(p.files[0].content, ContentKind::Binary);
}
#[test]
fn counted_hunk_ignores_header_looking_source() {
    let p = parse_patch(
        b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n--- source\n+++ source\n",
        ParseLimits::default(),
    )
    .unwrap();
    assert_eq!(p.files[0].hunks[0].rows.at(0).text(), "-- source");
    assert_eq!(p.files[0].hunks[0].rows.at(1).text(), "++ source");
}
#[test]
fn duplicate_paths_are_rejected() {
    let patch = b"diff --git a/a b/a\nold mode 100644\nnew mode 100755\n";
    assert!(
        parse_patch(
            &[patch.as_slice(), patch.as_slice()].concat(),
            ParseLimits::default()
        )
        .is_err()
    );
}
#[test]
fn line_counts_cannot_overflow() {
    assert!(
        parse_patch(
            b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -4294967295,2 +1 @@\n-a\n-b\n+c\n",
            ParseLimits::default()
        )
        .is_err()
    );
}
#[test]
fn c_quoted_paths_preserve_raw_bytes() {
    assert_eq!(
        RepoPath::from_git_token(br#""a/na\303\257ve\tname""#)
            .unwrap()
            .bytes(),
        "a/naïve\tname".as_bytes()
    );
    assert!(RepoPath::from_git_token(br#""bad\999""#).is_err());
}
#[test]
fn side_coordinate_is_source_not_visual_index() {
    let p = parse_patch(&fixture("markdown-prose"), ParseLimits::default()).unwrap();
    let f = &p.files[0];
    for h in &f.hunks {
        for r in h.rows.iter() {
            if let Some(n) = r.new_line() {
                assert_eq!(f.line(Side::Right, n).unwrap().text(), r.text());
            }
        }
    }
}
#[test]
fn word_highlighting_is_bounded_and_utf8_safe() {
    let (a, b) = word_diff("let naïve = 1;", "let brave = 1;");
    assert!(!a.is_empty() && !b.is_empty());
    for r in a {
        assert!("let naïve = 1;".get(r).is_some());
    }
    assert_eq!(word_diff(&"x".repeat(4097), "x"), (vec![], vec![]));
}

#[test]
fn identical_local_patches_in_different_repositories_do_not_share_drafts() {
    let p = diffz_core::patch::parse_patch(b"", diffz_core::patch::ParseLimits::default()).unwrap();
    let a = diffz_core::domain::Snapshot::with_origin(
        "A".into(),
        p.clone(),
        None,
        vec![],
        "local:/a:staged".into(),
    );
    let b = diffz_core::domain::Snapshot::with_origin(
        "B".into(),
        p,
        None,
        vec![],
        "local:/b:staged".into(),
    );
    assert_ne!(a.id, b.id);
    assert!(a.verify_identity());
}

#[test]
fn marker_separator_is_not_part_of_quoted_path() {
    let patch = parse_patch(&fixture("quoted-path"), ParseLimits::default()).unwrap();
    assert_eq!(
        patch.files[0].old_path.as_ref().unwrap().bytes(),
        "docs/quote \"name\" ü.md".as_bytes()
    );
    assert_eq!(
        patch.files[0].new_path.as_ref().unwrap().bytes(),
        "docs/quote \"name\" ü.md".as_bytes()
    );
}

#[test]
fn utf8_paths_serialize_as_strings() {
    let path = RepoPath::new("src/café.rs".as_bytes().to_vec()).unwrap();
    let json = serde_json::to_string(&path).unwrap();
    assert_eq!(json, r#""src/café.rs""#);
    assert_eq!(serde_json::from_str::<RepoPath>(&json).unwrap(), path);
}

#[test]
fn non_utf8_paths_round_trip_as_bytes() {
    let path = RepoPath::new(b"bad\xffname.txt".to_vec()).unwrap();
    let json = serde_json::to_string(&path).unwrap();
    assert_eq!(json, "[98,97,100,255,110,97,109,101,46,116,120,116]");
    assert_eq!(serde_json::from_str::<RepoPath>(&json).unwrap(), path);
}

#[test]
fn byte_array_paths_still_deserialize() {
    let path: RepoPath = serde_json::from_str("[115,114,99,47,97,46,114,115]").unwrap();
    assert_eq!(path.bytes(), b"src/a.rs");
}

#[test]
fn deserialized_paths_are_validated() {
    for json in [
        r#""""#,
        r#""/etc/passwd""#,
        r#""a/../b""#,
        r#""a//b""#,
        "[]",
        "[47,97]",
        "[46,46]",
        "[97,0]",
        "[97,256]",
        "7",
    ] {
        assert!(serde_json::from_str::<RepoPath>(json).is_err(), "{json}");
    }
}

/// A snapshot stored before paths serialized as strings, with the identity that version computed.
const LEGACY_SNAPSHOT: &str = r#"{"id":"e9f9e69558cc92ad55d3edd2deead6745cbea6f71db6e910f92b1b2e57138a0a","title":"t","origin":"patch-bytes","patch":{"files":[{"id":"7a9bf10293bbeb436abafedd786744ba636ead0b1950021d36d8daf66373c637","old_path":[98,97,100,255,110,97,109,101,46,116,120,116],"new_path":[115,114,99,47,99,97,102,195,169,46,114,115],"kind":"Renamed","content":"Text","old_mode":null,"new_mode":null,"old_oid":null,"new_oid":null,"hunks":[{"old_start":1,"old_count":1,"new_start":1,"new_count":1,"section":"","rows":[{"old_line":1,"new_line":null,"text":"old","ending":"Lf","kind":"Removed"},{"old_line":null,"new_line":1,"text":"new","ending":"Lf","kind":"Added"}]}],"metadata":["similarity index 50%"]}]},"remote":null,"comments":[],"overview":{"description":null,"author":null,"decision":null,"checks":[],"notices":[],"captured_at":null,"conversation":[]},"warnings":[]}"#;
const LEGACY_PATCH: &[u8] = b"diff --git \"a/bad\\377name.txt\" b/src/caf\xc3\xa9.rs\nsimilarity index 50%\nrename from \"bad\\377name.txt\"\nrename to src/caf\xc3\xa9.rs\n--- \"a/bad\\377name.txt\"\n+++ b/src/caf\xc3\xa9.rs\n@@ -1 +1 @@\n-old\n+new\n";

#[test]
fn stored_snapshots_keep_their_identity_across_path_encodings() {
    use diffz_core::domain::Snapshot;
    let legacy: Snapshot = serde_json::from_str(LEGACY_SNAPSHOT).unwrap();
    assert!(legacy.verify_identity());

    let fresh = Snapshot::new(
        "t".into(),
        parse_patch(LEGACY_PATCH, ParseLimits::default()).unwrap(),
        None,
        vec![],
    );
    assert_eq!(fresh.id, legacy.id);

    let json = serde_json::to_string(&fresh).unwrap();
    assert!(json.contains(r#""new_path":"src/café.rs""#), "{json}");
    assert!(json.contains(r#""old_path":[98,97,100,255,"#), "{json}");
    let restored: Snapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(restored.id, legacy.id);
    assert!(restored.verify_identity());
    assert_eq!(
        restored.patch.files[0].old_path,
        legacy.patch.files[0].old_path
    );
    assert_eq!(
        restored.patch.files[0].new_path,
        legacy.patch.files[0].new_path
    );
}

fn full_patch(hunk: &[u8]) -> Vec<u8> {
    [
        b"diff --git a/source.txt b/source.txt\n--- a/source.txt\n+++ b/source.txt\n".as_slice(),
        hunk,
    ]
    .concat()
}

#[test]
fn terminal_cr_patch_rows_match_source_bytes() {
    type PatchCase<'a> = (&'a str, &'a [u8], &'a [u8], &'a [u8]);
    let cases: &[PatchCase<'_>] = &[
        (
            "added",
            b"@@ -0,0 +1 @@\n+new\r\n\\ No newline at end of file\n",
            b"",
            b"new\r",
        ),
        (
            "removed",
            b"@@ -1 +0,0 @@\n-old\r\n\\ No newline at end of file\n",
            b"old\r",
            b"",
        ),
        (
            "both marker paths",
            b"@@ -1 +1 @@\n-old\r\n\\ No newline at end of file\n+new\r\n\\ No newline at end of file\n",
            b"old\r",
            b"new\r",
        ),
        (
            "context",
            b"@@ -1,2 +1,2 @@\n-old\n+new\n tail\r\n\\ No newline at end of file\n",
            b"old\ntail\r",
            b"new\ntail\r",
        ),
        (
            "only added CR",
            b"@@ -1 +1 @@\n-same\n\\ No newline at end of file\n+same\r\n\\ No newline at end of file\n",
            b"same",
            b"same\r",
        ),
        (
            "only removed CR",
            b"@@ -1 +1 @@\n-same\r\n\\ No newline at end of file\n+same\n\\ No newline at end of file\n",
            b"same\r",
            b"same",
        ),
        (
            "CR only",
            b"@@ -0,0 +1 @@\n+\r\n\\ No newline at end of file\n",
            b"",
            b"\r",
        ),
        (
            "multiple CRs",
            b"@@ -1 +1 @@\n-old\r\r\n\\ No newline at end of file\n+new\r\r\n\\ No newline at end of file\n",
            b"old\r\r",
            b"new\r\r",
        ),
        (
            "CRLF control",
            b"@@ -1 +1 @@\n-old\r\n+new\r\n",
            b"old\r\n",
            b"new\r\n",
        ),
        (
            "unterminated control",
            b"@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n",
            b"old",
            b"new",
        ),
    ];
    for &(name, hunk, before, after) in cases {
        let parsed = parse_patch(&full_patch(hunk), ParseLimits::default()).unwrap();
        let file = &parsed.files[0];
        for (side, expected) in [(Side::Left, before), (Side::Right, after)] {
            let original = SourceDocument::from_utf8(expected.to_vec()).unwrap();
            let mut reconstructed = Vec::new();
            let rows: Vec<_> = file.hunks[0]
                .rows
                .iter()
                .filter(|r| r.number(side).is_some())
                .collect();
            assert_eq!(rows.len(), original.lines().len(), "{name}: {side:?}");
            for row in rows {
                let line = row.number(side).unwrap();
                assert_eq!(
                    row.text(),
                    original.line_text(line).unwrap(),
                    "{name}: {side:?} line {line}"
                );
                assert_eq!(
                    row.ending,
                    original.lines()[line as usize - 1].ending,
                    "{name}: {side:?}"
                );
                reconstructed.extend_from_slice(row.text().as_bytes());
                reconstructed.extend_from_slice(row.ending.bytes());
            }
            assert_eq!(reconstructed, expected, "{name}: {side:?}");
        }
    }
}

#[test]
fn copy_selection_keeps_terminal_cr() {
    let patch = parse_patch(
        &full_patch(b"@@ -1 +1 @@\n-old\r\n\\ No newline at end of file\n+new\r\n\\ No newline at end of file\n"),
        ParseLimits::default(),
    )
    .unwrap();
    let snapshot = Snapshot::new("terminal CR".into(), patch, None, vec![]);
    let file = &snapshot.patch.files[0];
    for (side, expected) in [(Side::Left, b"old\r"), (Side::Right, b"new\r")] {
        let row = file.line(side, 1).unwrap();
        assert_eq!(row.ending, LineEnding::None);
        let point = |byte_column| SourcePoint {
            snapshot: snapshot.id.clone(),
            file: file.id.clone(),
            side,
            line: 1,
            byte_column,
        };
        let selection = SourceSelection {
            start: point(0),
            end: point(row.text().len()),
        };
        assert_eq!(
            snapshot.copy_selection(&selection).unwrap().as_bytes(),
            expected
        );
    }
}

#[test]
fn orphan_and_duplicate_eof_markers_remain_malformed() {
    for hunk in [
        b"@@ -1 +1 @@\n\\ No newline at end of file\n-old\n+new\n".as_slice(),
        b"@@ -0,0 +0,0 @@\n\\ No newline at end of file\n".as_slice(),
        b"@@ -1 +1 @@\n-old\r\n\\ No newline at end of file\n\\ No newline at end of file\n+new\n"
            .as_slice(),
        b"@@ -0,0 +1 @@\n+new\r\n\\ No newline at end of file\n\\ No newline at end of file\n"
            .as_slice(),
    ] {
        assert!(matches!(
            parse_patch(&full_patch(hunk), ParseLimits::default()),
            Err(PatchError::Malformed { .. })
        ));
    }
}

#[test]
fn comment_ranges_require_every_coordinate_in_one_hunk() {
    let mut f = parse_patch(
        b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n@@ -8 +8 @@\n-z\n+Z\n",
        ParseLimits::default(),
    ).unwrap().files.remove(0);
    for side in [Side::Left, Side::Right] {
        assert!(f.eligible(side, 1, 3));
        assert!(f.eligible(side, 8, 8));
        assert!(!f.eligible(side, 0, 1));
        assert!(!f.eligible(side, 3, 2));
        assert!(!f.eligible(side, 3, 8));
    }
    // Never use an untrusted extent alone, or count duplicates as a missing line.
    f.hunks[0].rows.make_mut()[2].set_new_line(Some(1));
    f.hunks[1].rows.make_mut()[1].set_new_line(Some(2));
    assert!(!f.eligible(Side::Right, 1, 3));
    assert!(f.eligible(Side::Left, 1, 3));
    f.content = ContentKind::Binary;
    assert!(!f.eligible(Side::Left, 1, 3));
}

#[test]
fn comment_range_matches_row_membership_for_sparse_and_unordered_rows() {
    let mut f = parse_patch(
        b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-x\n+y\n",
        ParseLimits::default(),
    )
    .unwrap()
    .files
    .remove(0);
    let template = f.hunks[0].rows.at(1).into_owned();
    // Exhaust all four-row sequences over an absent coordinate and lines 1..=3.
    for mask in 0u32..256 {
        f.hunks[0].rows = (0..4)
            .map(|i| {
                let n = (mask >> (2 * i)) & 3u32;
                let mut row = template.clone();
                row.set_new_line((n != 0).then_some(n));
                row
            })
            .collect();
        for start in 1..=3 {
            for end in start..=3 {
                let expected =
                    (start..=end).all(|n| f.hunks[0].rows.iter().any(|r| r.new_line() == Some(n)));
                assert_eq!(
                    f.eligible(Side::Right, start, end),
                    expected,
                    "{mask} {start}..={end}"
                );
            }
        }
    }
    // Reverse order forces the bounded fallback even for a full-length selection.
    f.hunks[0].rows = (1..=10_002)
        .rev()
        .map(|n| {
            let mut row = template.clone();
            row.set_new_line(Some(n));
            row
        })
        .collect();
    assert!(f.eligible(Side::Right, 1, 10_001));
    assert!(!f.eligible(Side::Right, 1, 10_002));
    f.hunks[0].rows.make_mut()[0].set_new_line(Some(u32::MAX));
    f.hunks[0].rows.make_mut()[1].set_new_line(Some(u32::MAX - 1));
    assert!(f.eligible(Side::Right, u32::MAX - 1, u32::MAX));
}
