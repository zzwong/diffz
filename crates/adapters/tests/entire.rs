use diffz_adapters::{
    entire::{EntireProvider, EntireReader, EntireRules, TrailAddress, TrailSelection},
    provider::ReviewProvider,
};
use diffz_core::{
    domain::*,
    provider::{Cancellation, ReviewRules},
    review::{PreparedReview, Verdict},
};

const PROJECT: &str = "https://entire.com/et/acme/-/trails/42";
const CHANGE: &str = "https://entire.com/et/acme/-/trails/42/changes/widget/7";
const LEGACY: &str = "https://entire.io/et/acme/widget/trails/7/title-slug";
#[cfg(unix)]
const CHANGE_API: &str = "/api/v1/repos/01JBBBBBBBBBBBBBBBBBBBBBBB/changes/7";

#[test]
fn entire_addresses_keep_project_and_change_numbers_distinct() {
    let project = TrailAddress::parse(PROJECT).unwrap();
    assert_eq!(project.project, "acme");
    assert_eq!(project.forge, "et");
    assert_eq!(
        project.selection,
        TrailSelection::Project {
            number: 42,
            change: None
        }
    );
    let change = TrailAddress::parse(CHANGE).unwrap();
    assert_eq!(
        change.selection,
        TrailSelection::Project {
            number: 42,
            change: Some(("widget".into(), 7))
        }
    );
    let legacy = TrailAddress::parse(LEGACY).unwrap();
    assert_eq!(legacy.host, "entire.io");
    assert_eq!(
        legacy.selection,
        TrailSelection::Repository {
            repo: "widget".into(),
            number: 7
        }
    );
    let github = TrailAddress::parse("https://entire.com/gh/Owner/widget/trails/7/").unwrap();
    assert_eq!(github.forge, "gh");
    assert_eq!(github.project, "owner");
    assert_eq!(
        TrailAddress::parse(&format!("  {CHANGE}#discussion  ")).unwrap(),
        change
    );
}

#[test]
fn malformed_or_ambiguous_entire_urls_never_become_remote_commands() {
    for input in [
        "42",
        "acme/widget#7",
        "entire.com/et/acme/widget/trails/7",
        "http://entire.com/et/acme/widget/trails/7",
        "https://me:secret@entire.com/et/acme/widget/trails/7",
        "https:///entire.com/et/acme/widget/trails/7",
        "https:////entire.com/et/acme/widget/trails/7",
        "https://%65ntire.com/et/acme/widget/trails/7",
        "https://entire.com:443/et/acme/widget/trails/7",
        "https://entire.com.evil.example/et/acme/widget/trails/7",
        "https://api.entire.com/et/acme/widget/trails/7",
        "https://entire.com/et/acme/widget/trails/0",
        "https://entire.com/et/acme/widget/trails/-7",
        "https://entire.com/et/acme/widget/trails/18446744073709551616",
        "https://entire.com/et/acme/other/../widget/trails/7",
        "https://entire.com/et/acme/other/%2e%2e/widget/trails/7",
        "https://entire.com/et/acme/%2e/widget/trails/7",
        "https://entire.com/et/acme/other/.%2E/widget/trails/7",
        "https://entire.com/et/acme/widget%2Fother/trails/7",
        "https://entire.com/et/acme/widget/trails/7?token=secret",
        "https://entire.com/et/acme/widget/trails/7/slug/extra",
        "https://entire.com/et/acme/-/trails/42/changes/widget/0",
        "https://entire.com/et/acme/-/trails/42/changes/widget/7/extra",
        "https://entire.com/unknown/acme/widget/trails/7",
        "https://entire.com/et/acme\\widget/trails/7",
    ] {
        assert!(TrailAddress::parse(input).is_err(), "accepted {input}");
    }
}

#[test]
fn entire_review_rules_require_a_reader_and_never_offer_request_changes() {
    let provider = EntireProvider::new(None);
    assert!(provider.accepts(CHANGE));
    assert!(provider.remote().is_err());
    assert!(
        provider
            .open(CHANGE, Cancellation::default())
            .unwrap_err()
            .to_string()
            .contains("entire login")
    );
    let rules = provider.rules();
    assert_eq!(rules.id(), ProviderId::ENTIRE);
    assert_eq!(rules.write_flag(), "--allow-entire-writes");
    assert!(rules.supports(Verdict::Approve));
    assert!(rules.supports(Verdict::Comment));
    assert!(
        rules
            .check(Verdict::RequestChanges, "summary", &[])
            .is_err()
    );
    assert!(!rules.supports(Verdict::RequestChanges));
}

#[cfg(unix)]
#[path = "support/entire_fixture.rs"]
mod entire_fixture;
#[cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;

#[cfg(unix)]
fn fixture(scenario: &str) -> (tempfile::TempDir, EntireReader) {
    let dir = tempfile::tempdir().unwrap();
    let (entire, curl) = entire_fixture::install(dir.path(), scenario);
    (dir, EntireReader::with_curl(entire, curl))
}

#[cfg(unix)]
fn capture(reader: &EntireReader, address: &str) -> diffz_adapters::Result<Snapshot> {
    reader.snapshot(
        &TrailAddress::parse(address).unwrap(),
        Cancellation::default(),
    )
}

#[cfg(unix)]
fn request_log(dir: &tempfile::TempDir) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Project Trail reads go to the project's region, not the repository's.
#[cfg(unix)]
fn project_trail_read(call: &serde_json::Value) -> bool {
    call["args"][6]
        .as_str()
        .is_some_and(|path| path.contains("/acme/trails/"))
}

#[test]
#[cfg(unix)]
fn entire_captures_are_redacted_and_have_provenance() {
    let script = include_str!("support/check_entire_fixtures.py");
    let status = std::process::Command::new("python3")
        .args(["-I", "-c", script])
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/entire"
        ))
        .status()
        .unwrap();
    assert!(status.success(), "Entire fixture hygiene check failed");

    // Verify JWT detection covers unsigned empty-signature tokens,
    // whitespace after '{' in the Base64URL-encoded header, and 3-char '{}' claims,
    // while allowing benign dotted names that merely contain "eyJ".
    let unsigned_jwt = "eyJhbGciOiJub25lIiwidHlwIjoiSldUIn0.eyJzdWIiOiIxMjM0NTY3ODkwIn0.";
    let spaced_header_jwt = "eyAiYWxnIjogIkhTMjU2IiB9.eyAic3ViIjogIjEyMzQ1Njc4OTAiIH0.sig";
    let empty_claims_jwt = "eyAiYWxnIjogIm5vbmUiIH0.e30.";
    for sample in [unsigned_jwt, spaced_header_jwt, empty_claims_jwt] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("manifest.json"),
            r#"{"cli_version":"0.13.7","captured_at":"2026-12-20","files":["bad.json"]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("bad.json"),
            format!(r#"{{"note":"{sample}"}}"#),
        )
        .unwrap();
        let out = std::process::Command::new("python3")
            .args(["-I", "-c", script])
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "hygiene check should reject JWT variant: {sample}"
        );
    }

    let ok_dir = tempfile::tempdir().unwrap();
    std::fs::write(
        ok_dir.path().join("manifest.json"),
        r#"{"cli_version":"0.13.7","captured_at":"2026-12-20","files":["ok.json"]}"#,
    )
    .unwrap();
    std::fs::write(
        ok_dir.path().join("ok.json"),
        r#"{"path":"hockeyJersey.test.rs"}"#,
    )
    .unwrap();
    let ok_out = std::process::Command::new("python3")
        .args(["-I", "-c", script])
        .arg(ok_dir.path())
        .output()
        .unwrap();
    assert!(
        ok_out.status.success(),
        "hygiene check should not reject benign dotted filename: {}",
        String::from_utf8_lossy(&ok_out.stderr)
    );
}

#[test]
#[cfg(unix)]
fn captured_entire_responses_replay_through_the_reader() {
    use diffz_adapters::entire::contract;
    use diffz_core::{
        discussion::{Placement, Unplaced, conversation, place},
        review_details::SessionCoverage,
    };

    let (dir, reader) = fixture("captured");
    let cancel = Cancellation::default();
    // The directory includes its inline origin, so exercise the catalog separately.
    assert_eq!(contract::check_cluster_catalog(&reader).unwrap(), 7);
    let trail = TrailAddress::parse("https://entire.com/et/acme/-/trails/1").unwrap();
    let choices = reader.choices(&trail, cancel.clone()).unwrap();
    assert!(choices.possibly_partial());
    assert_eq!(choices.changes().len(), 2);
    assert_eq!(choices.changes()[0].branch(), Some("change-one"));
    assert_eq!(choices.changes()[1].branch(), None);
    let snapshot = reader.snapshot_choice(&choices, 0, cancel.clone()).unwrap();
    assert!(snapshot.verify_identity());
    assert!(snapshot.warnings.is_empty());
    let target = snapshot.remote.as_ref().unwrap();
    assert!(target.open && target.draft && !target.merged);
    assert_eq!(target.account, "01J02CCCCCCCCCCCCCCCCCCCCC");
    assert_eq!(
        target.target_tip,
        "0001aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    );
    assert_eq!(
        target.comparison_base,
        "0002bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    );
    assert_eq!(target.head, "0003cccccccccccccccccccccccccccccccccccc");
    assert_eq!(
        snapshot.overview.trail.as_ref().unwrap().title,
        choices.title()
    );
    assert_eq!(snapshot.overview.checks.len(), 3);
    assert!(
        snapshot
            .overview
            .checks
            .iter()
            .all(|c| c.conclusion.as_deref() == Some("skipped"))
    );
    let sessions = snapshot.overview.sessions.as_ref().unwrap();
    assert!(sessions.rows.is_empty());
    assert_eq!(sessions.coverage, SessionCoverage::Incomplete);
    assert_eq!(
        sessions.url.as_deref(),
        Some(choices.changes()[0].address())
    );
    assert_eq!(snapshot.patch.files.len(), 4);
    assert_eq!(
        snapshot.patch.files[2].kind,
        diffz_core::patch::ChangeKind::Deleted
    );
    assert_eq!(
        snapshot.patch.files[3].old_path.as_ref().unwrap().display(),
        "old_name.txt"
    );
    assert_eq!(
        reader
            .source(target, "config.json", &target.head, cancel.clone())
            .unwrap(),
        include_bytes!("fixtures/entire/raw_config.json")
    );

    let findings = reader.findings(target, cancel.clone()).unwrap();
    let discussions = reader.discussions(target, cancel.clone()).unwrap();
    assert_eq!(findings.event_cursors, ["8"]);
    assert_eq!(discussions.event_cursors, ["0", "0"]);
    assert_eq!(conversation(&findings, &discussions).len(), 1);
    let finding = &findings.items[0];
    assert_eq!(finding.location.file_path.as_deref(), Some("notes.rs"));
    assert_eq!(finding.location.start_line, Some(12));
    assert_eq!(finding.location.end_line, None);
    assert_eq!(finding.stale_outcome, "current");
    assert_eq!(
        place(finding, &findings.versions, &snapshot, &target.head),
        Placement::Unplaced(Unplaced::OtherVersion(
            "0004dddddddddddddddddddddddddddddddddddd".into()
        ))
    );
    let summary = &discussions.items[0];
    assert_eq!(summary.kind, "code_review");
    assert_eq!(summary.review_comment_id.as_ref(), Some(&finding.id));
    let detail = reader
        .discussion(target, &summary.id, cancel.clone())
        .unwrap();
    assert_eq!(detail.discussion.review_comment["id"], finding.id);
    assert!(detail.messages.is_empty());
    assert!(reader.approvals(target, cancel.clone()).unwrap().is_empty());
    let checkpoints = reader.checkpoints(target, cancel.clone()).unwrap();
    assert!(checkpoints.is_complete() && checkpoints.rows.is_empty());

    // The second capture ends at Change detail. Check the exact pinned request
    // and stop at the missing comparison instead of borrowing Change 1's diff.
    let resolutions = calls_to(&dir, "/merge-base").len();
    let err = reader.snapshot_choice(&choices, 1, cancel).unwrap_err();
    assert!(
        err.to_string().contains("cannot find a branch or commit"),
        "{err}"
    );
    assert_eq!(calls_to(&dir, "/merge-base").len(), resolutions);
    let comparisons = calls_to(&dir, "/compare?");
    assert_eq!(comparisons.len(), 2);
    let request = comparisons[1]["args"][6].as_str().unwrap();
    assert!(request.ends_with(&format!(
        "/compare?base={}&head={}&includeStats=true",
        target.comparison_base, target.target_tip
    )));
}

#[test]
#[cfg(unix)]
fn entire_capture_uses_processing_primary_and_frozen_refs_without_writes() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, PROJECT).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    let entire = target.entire.as_ref().unwrap();
    assert_eq!(target.provider, ProviderId::ENTIRE);
    assert_eq!(target.repository.id, 0);
    assert_eq!(target.pr, 7);
    assert_eq!(entire.placement_id, "01JBBBBBBBBBBBBBBBBBBBBBBB");
    assert_eq!(entire.change_id, "01JEEEEEEEEEEEEEEEEEEEEEEE");
    assert_eq!(
        entire.project_trail_id.as_deref(),
        Some("01JDDDDDDDDDDDDDDDDDDDDDDD")
    );
    assert_eq!(entire.api_origin, "https://aws-eu-west-1.api.entire.io");
    assert_eq!(entire.address, CHANGE);
    assert_eq!(target.target_tip, "a".repeat(40));
    assert_eq!(target.comparison_base, "c".repeat(40));
    assert_eq!(target.head, "b".repeat(40));
    assert_eq!(target.account, "account_1");
    assert_eq!(snapshot.patch.files.len(), 5);
    assert_eq!(
        snapshot.patch.files[1].old_path.as_ref().unwrap().display(),
        "old.txt"
    );
    assert_eq!(snapshot.patch.files[1].display_path(), "new.txt");
    assert_eq!(
        snapshot.patch.files[2].content,
        diffz_core::patch::ContentKind::Binary
    );
    assert_eq!(
        snapshot.patch.files[3].kind,
        diffz_core::patch::ChangeKind::Added
    );
    assert_eq!(snapshot.patch.files[4].new_mode.as_deref(), Some("100755"));
    assert_eq!(
        snapshot.overview.description.as_deref(),
        Some("Describe intent")
    );
    assert_eq!(snapshot.overview.author.as_deref(), Some("reviewer"));
    assert!(snapshot.overview.captured_at.is_some());
    assert!(snapshot.warnings.is_empty(), "{:?}", snapshot.warnings);
    assert!(snapshot.verify_identity());
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(!calls.contains("signature"));
    assert!(!calls.contains("/merge-base"));
    let api: Vec<serde_json::Value> = calls
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert!(
        api.iter()
            .filter(|v| v["args"][0] == "api")
            .all(|v| v["args"][5] == "GET")
    );
    assert!(
        api.iter()
            .any(|v| v["api_origin"] == "https://aws-us-east-2.api.entire.io")
    );
    assert!(
        api.iter()
            .any(|v| v["api_origin"] == "https://aws-eu-west-1.api.entire.io")
    );
}

#[test]
#[cfg(unix)]
fn null_change_bases_pin_the_diff_sessions_and_raw_source() {
    let (dir, reader) = fixture("resolve-open");
    let snapshot = capture(&reader, CHANGE).unwrap();
    assert!(snapshot.verify_identity());
    assert_eq!(snapshot.patch.files.len(), 5);
    assert_eq!(snapshot.overview.sessions.unwrap().rows.len(), 1);
    let target = snapshot.remote.unwrap();
    assert!(target.open);
    assert_eq!(target.target_tip, "a".repeat(40));
    assert_eq!(target.comparison_base, "c".repeat(40));
    assert_eq!(target.head, "b".repeat(40));
    for revision in [&target.head, &target.comparison_base] {
        assert_eq!(
            reader
                .source(&target, "data.json", revision, Cancellation::default())
                .unwrap(),
            br#"{"value":2,"nested":{"x":3}}"#
        );
    }
    let calls = calls_to(&dir, "/merge-base");
    assert_eq!(calls.len(), 2);
    for call in calls {
        assert_eq!(
            call["api_origin"],
            target.entire.as_ref().unwrap().api_origin
        );
        assert!(call["args"][6].as_str().unwrap().ends_with(&format!(
            "/merge-base?commitA=release%2Fwork%2Btest%26more&commitB={}",
            target.head
        )));
    }
}

#[test]
#[cfg(unix)]
fn merge_base_retries_transient_failures_before_comparing() {
    let (dir, reader) = fixture("resolve-lag");
    capture(&reader, CHANGE).unwrap();
    assert_eq!(calls_to(&dir, "/merge-base").len(), 4);
    assert_eq!(calls_to(&dir, "/compare").len(), 1);
}

#[test]
#[cfg(unix)]
fn a_resolved_base_move_before_a_diff_retry_restarts_capture() {
    let (dir, reader) = fixture("resolve-move-before-retry");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    assert_eq!(target.target_tip, "d".repeat(40));
    assert_eq!(calls_to(&dir, "/compare").len(), 2);
    assert_eq!(calls_to(&dir, "/diff?").len(), 2);
}

#[test]
#[cfg(unix)]
fn unresolved_or_conflicting_change_pins_stop_before_compare() {
    for scenario in [
        "resolve-missing",
        "resolve-empty",
        "resolve-bad-head",
        "resolve-merged",
        "resolve-closed",
        "resolve-branch-tilde",
        "resolve-branch-dotdot",
        "resolve-branch-double-slash",
        "resolve-branch-head",
    ] {
        let (dir, reader) = fixture(scenario);
        assert!(capture(&reader, CHANGE).is_err(), "{scenario}");
        assert!(calls_to(&dir, "/merge-base").is_empty(), "{scenario}");
        assert!(calls_to(&dir, "/compare").is_empty(), "{scenario}");
    }
    for scenario in [
        "resolve-short",
        "resolve-wrong-head",
        "resolve-base-conflict",
        "resolve-merge-conflict",
    ] {
        let (dir, reader) = fixture(scenario);
        let error = capture(&reader, CHANGE).unwrap_err().to_string();
        assert!(error.contains("merge-base"), "{scenario}: {error}");
        assert_eq!(calls_to(&dir, "/merge-base").len(), 1);
        assert!(calls_to(&dir, "/compare").is_empty(), "{scenario}");
    }
}

#[test]
#[cfg(unix)]
fn on_demand_reads_recheck_both_resolved_bases() {
    let (dir, reader) = fixture("resolve-open");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let cancel = Cancellation::default();
    let findings = reader.findings(&target, cancel.clone()).unwrap();
    let discussions = reader.discussions(&target, cancel.clone()).unwrap();
    let thread = reader
        .discussion(&target, "discussion_1", cancel.clone())
        .unwrap();
    let approvals = reader.approvals(&target, cancel.clone()).unwrap();
    let checkpoints = reader.checkpoints(&target, cancel.clone()).unwrap();
    assert_eq!(findings.items.len(), 2);
    assert_eq!(discussions.items.len(), 2);
    assert_eq!(thread.discussion.id, "discussion_1");
    assert_eq!(approvals.len(), 3);
    assert_eq!(checkpoints.rows.len(), 2);
    assert_eq!(calls_to(&dir, "/merge-base").len(), 12);

    for scenario in [
        "resolve-moving-base",
        "resolve-moving-merge",
        "resolve-supplied-base-moved",
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let before_calls = calls_to(&dir, "/merge-base").len();
        for error in [
            reader.findings(&target, cancel.clone()).unwrap_err(),
            reader.discussions(&target, cancel.clone()).unwrap_err(),
            reader
                .discussion(&target, "discussion_1", cancel.clone())
                .unwrap_err(),
            reader.approvals(&target, cancel.clone()).unwrap_err(),
            reader.checkpoints(&target, cancel.clone()).unwrap_err(),
        ] {
            assert!(
                error.to_string().contains("Entire Change moved"),
                "{scenario}: {error}"
            );
        }
        if scenario == "resolve-supplied-base-moved" {
            assert_eq!(calls_to(&dir, "/merge-base").len(), before_calls);
        }
    }
}

#[test]
#[cfg(unix)]
fn omitted_placement_origins_use_a_bounded_core_catalog_without_changing_identity() {
    for forge in ["et", "gh"] {
        let address = CHANGE.replace("/et/", &format!("/{forge}/"));
        let normal = if forge == "gh" { "gh-normal" } else { "normal" };
        let (inline_dir, inline_reader) = fixture(normal);
        let inline = capture(&inline_reader, &address).unwrap();
        let inline_calls = std::fs::read_to_string(inline_dir.path().join("calls.jsonl")).unwrap();
        assert!(!inline_calls.contains("/api/v1/clusters"));
        for scenario in [
            "catalog",
            "catalog-reordered",
            "catalog-cell",
            "catalog-empty-slug",
            "catalog-empty-cell",
            "catalog-slug-cell-conflict",
        ] {
            let scenario = if forge == "gh" {
                format!("gh-{scenario}")
            } else {
                scenario.into()
            };
            let (dir, reader) = fixture(&scenario);
            let snapshot = capture(&reader, &address).unwrap();
            assert_eq!(snapshot.id, inline.id, "{scenario}");
            assert!(snapshot.verify_identity());
            let target = snapshot.remote.as_ref().unwrap();
            let entire = target.entire.as_ref().unwrap();
            assert_eq!(entire.placement_id, "01JBBBBBBBBBBBBBBBBBBBBBBB");
            assert_eq!(entire.api_origin, "https://aws-eu-west-1.api.entire.io");
            assert_eq!(
                reader
                    .source(target, "data.json", &target.head, Cancellation::default())
                    .unwrap(),
                br#"{"value":2,"nested":{"x":3}}"#
            );
            let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
            let calls: Vec<serde_json::Value> = calls
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let catalogs: Vec<_> = calls
                .iter()
                .filter(|call| call["args"][6] == "/api/v1/clusters")
                .collect();
            assert_eq!(catalogs.len(), 2, "capture must revalidate the catalog");
            assert!(catalogs.iter().all(|call| {
                call["args"][2] == "core"
                    && call["api_origin"].is_null()
                    && call["has_token"] == true
            }));
            assert!(
                calls
                    .iter()
                    .filter(|call| call["args"][0] == "api")
                    .all(|call| call["args"][5] == "GET")
            );
            assert!(
                calls
                    .iter()
                    .filter(|call| call["args"][2] == "cell" && !project_trail_read(call))
                    .all(|call| call["api_origin"] == "https://aws-eu-west-1.api.entire.io")
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn invalid_catalog_routing_fails_before_reading_change_or_diff() {
    for forge in ["et", "gh"] {
        for scenario in [
            "catalog-missing",
            "catalog-ambiguous",
            "catalog-normalized-ambiguous",
            "catalog-missing-api",
            "catalog-invalid-origin",
            "catalog-malformed",
            "catalog-too-many",
            "catalog-bytes",
            "catalog-denied",
            "catalog-invalid-inline",
            "catalog-null-inline",
        ] {
            let scenario = if forge == "gh" {
                format!("gh-{scenario}")
            } else {
                scenario.into()
            };
            let (dir, reader) = fixture(&scenario);
            let address = CHANGE.replace("/et/", &format!("/{forge}/"));
            let err = capture(&reader, &address).unwrap_err().to_string();
            assert!(!err.contains("signature"));
            assert!(!err.contains("evil.example"));
            let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
            assert!(!calls.contains("/api/v1/repos/"), "{scenario}");
            assert!(!calls.contains("/api/v1/git/"), "{scenario}");
            if scenario.ends_with("inline") {
                assert!(!calls.contains("/api/v1/clusters"), "{scenario}");
            } else {
                assert_eq!(calls.matches("/api/v1/clusters").count(), 1, "{scenario}");
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn catalog_origin_changes_abort_capture_without_reading_the_replacement_region() {
    for scenario in ["catalog-switch", "gh-catalog-switch"] {
        let (dir, reader) = fixture(scenario);
        let address = if scenario.starts_with("gh-") {
            CHANGE.replace("/et/", "/gh/")
        } else {
            CHANGE.into()
        };
        let err = capture(&reader, &address).unwrap_err().to_string();
        assert!(
            err.contains("identity or primary placement changed"),
            "{err}"
        );
        let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
        assert_eq!(calls.matches("/api/v1/clusters").count(), 2);
        assert!(
            request_log(&dir)
                .iter()
                .filter(|call| !project_trail_read(call))
                .all(|call| call["api_origin"] != "https://aws-us-east-2.api.entire.io")
        );
    }
}

#[test]
#[cfg(unix)]
fn inline_catalog_transitions_preserve_identity_only_when_the_origin_is_unchanged() {
    for forge in ["et", "gh"] {
        let address = CHANGE.replace("/et/", &format!("/{forge}/"));
        let normal = if forge == "gh" { "gh-normal" } else { "normal" };
        let (_dir, reader) = fixture(normal);
        let expected = capture(&reader, &address).unwrap();
        for transition in ["catalog-inline-to-catalog", "catalog-to-inline"] {
            for changed in [false, true] {
                let scenario = format!(
                    "{}{transition}{}",
                    if forge == "gh" { "gh-" } else { "" },
                    if changed { "-switch" } else { "" }
                );
                let (dir, reader) = fixture(&scenario);
                let result = capture(&reader, &address);
                if changed {
                    let err = result.unwrap_err().to_string();
                    assert!(
                        err.contains("identity or primary placement changed"),
                        "{err}"
                    );
                } else {
                    let snapshot = result.unwrap();
                    assert_eq!(snapshot.id, expected.id, "{scenario}");
                    assert!(snapshot.verify_identity());
                    let target = snapshot.remote.as_ref().unwrap();
                    assert_eq!(
                        target.entire.as_ref().unwrap().api_origin,
                        "https://aws-eu-west-1.api.entire.io"
                    );
                    assert_eq!(
                        reader
                            .source(target, "data.json", &target.head, Cancellation::default())
                            .unwrap(),
                        br#"{"value":2,"nested":{"x":3}}"#
                    );
                }
                let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
                let calls: Vec<serde_json::Value> = calls
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                let catalogs: Vec<_> = calls
                    .iter()
                    .filter(|call| call["args"][6] == "/api/v1/clusters")
                    .collect();
                assert_eq!(catalogs.len(), 1, "{scenario}");
                assert_eq!(catalogs[0]["args"][2], "core");
                assert!(catalogs[0]["api_origin"].is_null());
                assert_eq!(catalogs[0]["has_token"], true);
                assert_eq!(
                    std::fs::read_to_string(dir.path().join("directory.count")).unwrap(),
                    "2",
                    "{scenario}"
                );
                assert!(
                    calls
                        .iter()
                        .filter(|call| call["args"][2] == "cell" && !project_trail_read(call))
                        .all(|call| call["api_origin"] == "https://aws-eu-west-1.api.entire.io"),
                    "{scenario}"
                );
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn cancellation_during_cluster_catalog_read_aborts_capture() {
    let (dir, reader) = fixture("catalog-wait");
    let cancel = Cancellation::default();
    let worker_cancel = cancel.clone();
    let worker = std::thread::spawn(move || {
        reader.snapshot(&TrailAddress::parse(CHANGE).unwrap(), worker_cancel)
    });
    let started = std::time::Instant::now();
    while !dir.path().join("catalog-waiting").exists()
        && started.elapsed() < std::time::Duration::from_secs(10)
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cancel.cancel();
    let result = worker.join().unwrap();
    assert!(dir.path().join("catalog-waiting").exists());
    assert!(result.unwrap_err().to_string().contains("cancelled"));
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(!calls.contains("/api/v1/repos/"));
}

#[test]
#[cfg(unix)]
fn incomplete_repository_lookups_stop_before_regional_reads() {
    for scenario in [
        "directory-incomplete",
        "directory-truncated",
        "directory-next-page",
    ] {
        let (dir, reader) = fixture(scenario);
        let err = capture(&reader, CHANGE).unwrap_err().to_string();
        assert!(err.contains("lookup was incomplete"), "{scenario}: {err}");
        let calls = request_log(&dir);
        assert_eq!(
            calls
                .iter()
                .filter(|call| {
                    call["args"][6]
                        .as_str()
                        .is_some_and(|path| path.starts_with("/api/v1/repos?filter="))
                })
                .count(),
            1,
            "{scenario}"
        );
        assert!(
            calls.iter().all(|call| call["args"][2] != "cell"),
            "{scenario}"
        );
    }
}

#[test]
#[cfg(unix)]
fn project_with_exactly_one_complete_change_reopens_the_selected_change() {
    let (_dir, reader) = fixture("normal");
    let project = capture(&reader, PROJECT).unwrap();
    let child = capture(&reader, CHANGE).unwrap();
    assert_eq!(project.id, child.id);
    assert_eq!(
        EntireRules.reopen_address(project.remote.as_ref().unwrap()),
        CHANGE
    );
    let alias = CHANGE.replace("entire.com", "entire.io");
    assert_eq!(capture(&reader, &alias).unwrap().id, child.id);
    let legacy = capture(&reader, LEGACY).unwrap();
    assert_eq!(legacy.id, child.id);
    assert_eq!(
        EntireRules.reopen_address(legacy.remote.as_ref().unwrap()),
        CHANGE
    );
}

#[test]
#[cfg(unix)]
fn explicit_change_reads_need_only_repository_access_and_a_verified_parent() {
    let (dir, reader) = fixture("repo-only");
    let child = capture(&reader, CHANGE).unwrap();
    assert_eq!(capture(&reader, LEGACY).unwrap().id, child.id);
    // The parent Trail is optional context. Without project access the Change
    // still opens, with no Trail intent and no error about it.
    assert_eq!(child.overview.trail, None);
    assert!(
        !child
            .overview
            .notices
            .iter()
            .any(|n| n.text().contains("denied") || n.text().contains("parent Trail")),
        "{:?}",
        child.overview.notices
    );
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(!calls.contains("/api/v1/et/acme/trails/"));
    assert!(
        capture(&reader, PROJECT)
            .unwrap_err()
            .to_string()
            .contains("denied")
    );
}

#[test]
#[cfg(unix)]
fn undiscoverable_parents_preserve_the_repository_entry_point() {
    let (_dir, reader) = fixture("missing-parent");
    let snapshot = capture(&reader, LEGACY).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    assert!(target.entire.as_ref().unwrap().project_trail_id.is_none());
    assert_eq!(
        EntireRules.reopen_address(target),
        "https://entire.com/et/acme/widget/trails/7"
    );
    assert!(
        capture(&reader, CHANGE)
            .unwrap_err()
            .to_string()
            .contains("repository-scoped URL")
    );
}

#[test]
#[cfg(unix)]
fn reopen_destinations_must_still_be_valid_entire_identities() {
    let (_dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let mut target = snapshot.remote.unwrap();
    for address in [
        "https://evil.example/",
        "javascript:alert(1)",
        "https:///entire.com/et/acme/widget/trails/7",
    ] {
        target.entire.as_mut().unwrap().address = address.into();
        assert_eq!(EntireRules.reopen_address(&target), "");
    }
    target.entire.as_mut().unwrap().address = LEGACY.into();
    assert_eq!(
        EntireRules.reopen_address(&target),
        "https://entire.com/et/acme/widget/trails/7"
    );
}

#[test]
#[cfg(unix)]
fn ambiguous_or_access_filtered_projects_require_an_explicit_change() {
    for scenario in ["multiple", "partial"] {
        let (_dir, reader) = fixture(scenario);
        let err = capture(&reader, PROJECT).unwrap_err().to_string();
        assert!(err.contains("Open an explicit Change URL"), "{err}");
        assert!(err.contains(CHANGE), "{err}");
        assert!(capture(&reader, CHANGE).is_ok(), "explicit {scenario}");
    }
}

#[test]
#[cfg(unix)]
fn project_partial_flag_uses_the_released_optional_boolean_contract() {
    let (_dir, reader) = fixture("omitted-partial-flag");
    assert!(capture(&reader, PROJECT).is_ok());
    let (_dir, reader) = fixture("malformed-partial-flag");
    assert!(
        capture(&reader, PROJECT)
            .unwrap_err()
            .to_string()
            .contains("access-filtering marker")
    );
}

#[test]
#[cfg(unix)]
fn source_is_exact_including_compact_json_and_no_final_newline() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    let bytes = reader
        .source(target, "data.json", &target.head, Cancellation::default())
        .unwrap();
    assert_eq!(bytes, br#"{"value":2,"nested":{"x":3}}"#);
    assert_eq!(
        reader
            .source(
                target,
                "odd name?#.json",
                &target.comparison_base,
                Cancellation::default()
            )
            .unwrap(),
        br#"{"exact":"special path"}"#
    );
    let calls = std::fs::read_to_string(dir.path().join("curl-calls.jsonl")).unwrap();
    assert!(!calls.contains("signature"));
    assert!(!calls.contains("Bearer"));
    assert!(calls.contains("odd%20name%3F%23.json"));
    assert!(
        reader
            .source(target, "data.json", "main", Cancellation::default())
            .is_err()
    );
    assert!(
        reader
            .source(
                target,
                "data.json",
                &"f".repeat(40),
                Cancellation::default()
            )
            .is_err()
    );
    assert!(
        reader
            .source(target, "../outside", &target.head, Cancellation::default())
            .is_err()
    );
}

#[test]
#[cfg(unix)]
fn raw_source_refuses_redirects_and_error_bodies() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    for scenario in ["source-redirect", "source-404"] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        assert!(
            reader
                .source(target, "data.json", &target.head, Cancellation::default())
                .is_err()
        );
    }
}

#[test]
#[cfg(unix)]
fn whole_capture_rejects_identity_races_missing_pins_and_untrusted_placements() {
    for (scenario, fragment) in [
        ("moving", "moved throughout capture"),
        ("moving-base", "moved throughout capture"),
        ("resolve-moving-base", "moved throughout capture"),
        ("resolve-moving-merge", "moved throughout capture"),
        ("moving-parent", "moved throughout capture"),
        ("missing-pin", "/head_sha"),
        ("unknown-status", "lifecycle"),
        ("repository-switch", "identity or primary placement changed"),
        ("account-switch", "account changed"),
        ("wrong-parent", "parent identity"),
        ("wrong-parent-number", "different project Trail number"),
        ("wrong-parent-path", "parent identity"),
        ("foreign-placement", "trusted HTTPS API"),
        ("primary-missing", "processing primary"),
        ("primary-not-ready", "not ready"),
        ("empty-diff", "empty diff"),
        ("missing-status", "API read failed"),
    ] {
        let (_dir, reader) = fixture(scenario);
        let err = capture(&reader, CHANGE).unwrap_err().to_string();
        assert!(err.contains(fragment), "{scenario}: {err}");
    }
}

#[test]
#[cfg(unix)]
fn bare_project_selection_also_confirms_the_resolved_parent_id() {
    let (_dir, reader) = fixture("wrong-parent-id");
    assert!(
        capture(&reader, PROJECT)
            .unwrap_err()
            .to_string()
            .contains("parent identity")
    );
}

#[test]
#[cfg(unix)]
fn terminal_changes_use_the_frozen_snapshot_even_without_a_branch() {
    let (_dir, reader) = fixture("merged");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    assert!(target.merged);
    assert!(!target.draft);
    assert!(!target.open);
    assert_eq!(target.target_tip, "a".repeat(40));
    assert_eq!(target.head, "b".repeat(40));
}

#[test]
#[cfg(unix)]
fn directory_accepts_a_forge_qualified_identity_without_guessing_its_provider() {
    let (_dir, reader) = fixture("qualified-directory");
    let snapshot = capture(&reader, CHANGE).unwrap();
    assert_eq!(snapshot.remote.as_ref().unwrap().repository.name, "widget");
}

#[test]
#[cfg(unix)]
fn github_mirrors_keep_their_own_namespace_and_processing_primary() {
    let address = CHANGE.replace("/et/", "/gh/");
    for scenario in ["gh-normal", "gh-qualified", "gh-mixed-parent-case"] {
        let (_dir, reader) = fixture(scenario);
        let snapshot = capture(&reader, &address).unwrap();
        let target = snapshot.remote.as_ref().unwrap();
        assert_eq!(target.provider, ProviderId::ENTIRE);
        assert_eq!(target.entire.as_ref().unwrap().forge, "gh");
        assert_eq!(
            target.entire.as_ref().unwrap().placement_id,
            "01JBBBBBBBBBBBBBBBBBBBBBBB"
        );
        assert_eq!(EntireRules.reopen_address(target), address);
        assert_eq!(
            reader
                .source(target, "data.json", &target.head, Cancellation::default())
                .unwrap(),
            br#"{"value":2,"nested":{"x":3}}"#
        );
    }
    for scenario in [
        "gh-conflict",
        "gh-unqualified-missing-provider",
        "gh-mismatched-qualified",
    ] {
        let (_dir, reader) = fixture(scenario);
        let err = capture(&reader, &address).unwrap_err().to_string();
        assert!(err.contains("forge-qualified"), "{scenario}: {err}");
    }
}

#[test]
#[cfg(unix)]
fn a_complete_null_file_listing_and_empty_diff_are_a_valid_empty_change() {
    let (_dir, reader) = fixture("null-files");
    let snapshot = capture(&reader, CHANGE).unwrap();
    assert!(snapshot.patch.files.is_empty());
    assert!(snapshot.warnings.is_empty());
    assert!(snapshot.verify_identity());
}

#[test]
#[cfg(unix)]
fn comparison_limits_and_missing_coverage_remain_visible() {
    for (scenario, fragment) in [
        ("truncated", "truncated"),
        ("large", "size-limited"),
        ("coverage", "coverage disagrees"),
    ] {
        let (_dir, reader) = fixture(scenario);
        let snapshot = capture(&reader, CHANGE).unwrap();
        assert!(
            snapshot.warnings.iter().any(|w| w.contains(fragment)),
            "{:?}",
            snapshot.warnings
        );
    }
}

#[test]
#[cfg(unix)]
fn session_context_is_bounded_optional_and_never_persists_prompt_content() {
    use diffz_core::review_details::SessionCoverage;
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let sessions = snapshot.overview.sessions.as_ref().unwrap();
    assert_eq!(sessions.coverage, SessionCoverage::Complete);
    assert_eq!(sessions.rows.len(), 1);
    assert_eq!(sessions.rows[0].id, "session-one");
    assert_eq!(sessions.rows[0].agent.as_deref(), Some("Claude Code"));
    assert_eq!(sessions.rows[0].model.as_deref(), Some("claude-sonnet"));
    assert_eq!(
        sessions.url.as_deref(),
        Some("https://entire.com/et/acme/widget/changes/7")
    );
    assert!(
        !snapshot
            .overview
            .notices
            .iter()
            .any(|n| n.text().to_lowercase().contains("session")),
        "{:?}",
        snapshot.overview.notices
    );
    let serialized = serde_json::to_string(&snapshot).unwrap();
    assert!(!serialized.contains("PRIVATE SESSION PROMPT"));
    assert!(!serialized.contains("PRIVATE DISPLAY NAME"));
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert_eq!(
        calls
            .lines()
            .filter(|line| line.contains("/sessions?"))
            .count(),
        1
    );
    assert!(!calls.contains("/sessions/session-one"));
    assert!(!calls.contains("/transcript"));
    for scenario in ["sessions-denied", "sessions-absent"] {
        let (_dir, reader) = fixture(scenario);
        let snapshot = capture(&reader, CHANGE).unwrap();
        let sessions = snapshot.overview.sessions.as_ref().unwrap();
        assert_eq!(
            sessions.coverage,
            SessionCoverage::Unavailable,
            "{scenario}"
        );
        assert!(sessions.rows.is_empty(), "{scenario}");
        assert_eq!(snapshot.patch.files.len(), 5);
    }
    let (_dir, reader) = fixture("sessions-partial");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let sessions = snapshot.overview.sessions.as_ref().unwrap();
    assert_eq!(sessions.coverage_line(), "More sessions exist; showing 1");
}

#[test]
#[cfg(unix)]
fn change_links_from_another_host_fall_back_to_the_canonical_address() {
    let (_dir, reader) = fixture("foreign-url");
    let snapshot = capture(&reader, CHANGE).unwrap();
    assert_eq!(snapshot.overview.sessions.as_ref().unwrap().url, None);
    assert!(
        !serde_json::to_string(&snapshot)
            .unwrap()
            .contains("evil.example")
    );
    let target = snapshot.remote.as_ref().unwrap();
    assert_eq!(EntireRules.reopen_address(target), CHANGE);
}

#[test]
#[cfg(unix)]
fn session_context_must_match_the_captured_repository() {
    use diffz_core::review_details::SessionCoverage;
    for forge in ["et", "gh"] {
        let address = CHANGE.replace("/et/", &format!("/{forge}/"));
        for scenario in [
            "sessions-wrong-owner",
            "sessions-wrong-repository",
            "sessions-wrong-empty",
            "sessions-wrong-placement",
            "sessions-lowercase-placement",
        ] {
            let scenario = if forge == "gh" {
                format!("gh-{scenario}")
            } else {
                scenario.into()
            };
            let (dir, reader) = fixture(&scenario);
            let snapshot = capture(&reader, &address).unwrap();
            assert_eq!(snapshot.patch.files.len(), 5);
            assert!(snapshot.verify_identity());
            let sessions = snapshot.overview.sessions.as_ref().unwrap();
            assert_eq!(
                sessions.coverage,
                SessionCoverage::Unavailable,
                "{scenario}"
            );
            assert!(sessions.rows.is_empty(), "{scenario}");
            let serialized = serde_json::to_string(&snapshot).unwrap();
            assert!(!serialized.contains("session-one"), "{scenario}");
            let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
            assert!(!calls.contains("/transcript"));
        }
        for scenario in ["sessions-repository-case", "sessions-repository-placement"] {
            let scenario = if forge == "gh" {
                format!("gh-{scenario}")
            } else {
                scenario.into()
            };
            let (_dir, reader) = fixture(&scenario);
            let snapshot = capture(&reader, &address).unwrap();
            let sessions = snapshot.overview.sessions.as_ref().unwrap();
            assert_eq!(sessions.rows[0].id, "session-one", "{scenario}");
        }
    }
}

#[test]
#[cfg(unix)]
fn cancellation_during_optional_session_context_aborts_capture() {
    let (dir, reader) = fixture("sessions-wait");
    let cancel = Cancellation::default();
    let worker_cancel = cancel.clone();
    let worker = std::thread::spawn(move || {
        reader.snapshot(&TrailAddress::parse(CHANGE).unwrap(), worker_cancel)
    });
    let started = std::time::Instant::now();
    while !dir.path().join("sessions-waiting").exists()
        && started.elapsed() < std::time::Duration::from_secs(10)
    {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cancel.cancel();
    let result = worker.join().unwrap();
    assert!(
        dir.path().join("sessions-waiting").exists(),
        "fixture never reached optional context"
    );
    assert!(result.unwrap_err().to_string().contains("cancelled"));
}

#[test]
#[cfg(unix)]
fn authentication_errors_cannot_disclose_token_bytes() {
    for scenario in [
        "bad-token",
        "foreign-token",
        "nested-core-audience",
        "unauthorized",
    ] {
        let (dir, reader) = fixture(scenario);
        let err = capture(&reader, CHANGE).unwrap_err().to_string();
        assert!(!err.contains("signature"), "{err}");
        assert!(!err.contains("secret"), "{err}");
        assert!(!err.contains("evil.example"), "{err}");
        let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
        if scenario != "unauthorized" {
            assert_eq!(calls.lines().count(), 1);
        }
    }
}

#[test]
#[cfg(unix)]
fn cli_core_audience_form_is_supported_within_entire_domains() {
    let (_dir, reader) = fixture("core-audience");
    assert!(capture(&reader, CHANGE).is_ok());
}

#[test]
#[cfg(unix)]
fn cancelling_before_capture_never_starts_a_cli() {
    let (dir, reader) = fixture("normal");
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(
        reader
            .snapshot(&TrailAddress::parse(CHANGE).unwrap(), cancel)
            .is_err()
    );
    assert!(!dir.path().join("calls.jsonl").exists());
}

#[test]
#[cfg(unix)]
fn entire_opaque_ids_are_stored_and_bound_to_snapshot_identity() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("signature"));
    let restored: Snapshot = serde_json::from_slice(&bytes).unwrap();
    assert!(restored.verify_identity());
    assert_eq!(restored.remote, snapshot.remote);
    for field in [
        "repository_id",
        "placement_id",
        "change_id",
        "project_trail_id",
    ] {
        let mut value = serde_json::to_value(&snapshot).unwrap();
        value["remote"]["entire"][field] =
            serde_json::Value::String("different_opaque_identity".into());
        let tampered: Snapshot = serde_json::from_value(value).unwrap();
        assert!(!tampered.verify_identity(), "unbound {field}");
    }
    let store = diffz_adapters::store::Store::open(&dir.path().join("db")).unwrap();
    store.put_snapshot(&snapshot).unwrap();
    let draft = Draft {
        id: DraftId("entire-local-note".into()),
        snapshot: snapshot.id.clone(),
        file: snapshot.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 1,
        line: 1,
        file_level: false,
        body: "Explain this change".into(),
        version: 1,
        saved_version: 0,
        published: false,
    };
    store.save_draft(draft.clone()).unwrap();
    assert_eq!(store.drafts(&snapshot.id).unwrap().len(), 1);
    assert!(
        PreparedReview::prepare(
            &EntireRules,
            OperationId("never-send".into()),
            &snapshot,
            vec![draft],
            Verdict::Comment,
            "Local review".into()
        )
        .is_err()
    );
    let point = SourcePoint {
        snapshot: snapshot.id.clone(),
        file: snapshot.patch.files[0].id.clone(),
        side: Side::Right,
        line: 1,
        byte_column: 0,
    };
    let err =
        diffz_core::source_link::source_link(&snapshot, &point, Some(&EntireRules)).unwrap_err();
    assert!(err.contains("immutable source links"));
}

#[test]
#[cfg(unix)]
fn entire_typed_discovery_does_not_fetch_a_diff_and_opens_an_explicit_choice() {
    for scenario in ["multiple", "partial"] {
        let (dir, reader) = fixture(scenario);
        let choices = reader
            .choices(
                &TrailAddress::parse(PROJECT).unwrap(),
                Cancellation::default(),
            )
            .unwrap();
        assert_eq!(choices.title(), "Project intent");
        assert_eq!(choices.possibly_partial(), scenario == "partial");
        assert_eq!(choices.changes()[0].number(), 7);
        let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
        assert!(!calls.contains("/diff?"));
        assert!(!calls.contains("/compare?"));
        assert!(!calls.contains("/sessions?"));
        let snapshot = reader
            .snapshot_choice(&choices, 0, Cancellation::default())
            .unwrap();
        let entire = snapshot.remote.as_ref().unwrap().entire.as_ref().unwrap();
        assert_eq!(entire.change_id, "01JEEEEEEEEEEEEEEEEEEEEEEE");
        assert_eq!(entire.address, CHANGE);
        assert!(snapshot.verify_identity());
    }
}

#[test]
#[cfg(unix)]
fn entire_choice_replacement_or_removal_fails_before_fetching_diff() {
    for scenario in [
        "choice-replaced",
        "choice-removed",
        "choice-project-switch",
        "choice-placement-switch",
    ] {
        let (dir, reader) = fixture(scenario);
        let choices = reader
            .choices(
                &TrailAddress::parse(PROJECT).unwrap(),
                Cancellation::default(),
            )
            .unwrap();
        assert!(
            reader
                .snapshot_choice(&choices, 0, Cancellation::default())
                .is_err()
        );
        let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
        assert!(!calls.contains("/diff?"));
    }
}

#[test]
#[cfg(unix)]
fn entire_choice_rejects_account_switch_and_invalid_index() {
    let (dir, reader) = fixture("normal");
    let choices = reader
        .choices(
            &TrailAddress::parse(PROJECT).unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(
        reader
            .snapshot_choice(&choices, usize::MAX, Cancellation::default())
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap(),
        calls
    );
    std::fs::write(dir.path().join("scenario"), "account-switch").unwrap();
    assert!(
        reader
            .snapshot_choice(&choices, 0, Cancellation::default())
            .unwrap_err()
            .to_string()
            .contains("account changed")
    );
    assert!(
        !std::fs::read_to_string(dir.path().join("calls.jsonl"))
            .unwrap()
            .contains("/diff?")
    );
}

#[test]
#[cfg(unix)]
fn entire_choice_rechecks_duplicate_identity_at_capture_end() {
    let (_dir, reader) = fixture("choice-final-duplicate");
    let choices = reader
        .choices(
            &TrailAddress::parse(PROJECT).unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    assert!(
        reader
            .snapshot_choice(&choices, 0, Cancellation::default())
            .unwrap_err()
            .to_string()
            .contains("duplicate")
    );
}

#[test]
#[cfg(unix)]
fn entire_discovery_rejects_explicit_urls_without_running_cli() {
    let (dir, reader) = fixture("normal");
    assert!(
        reader
            .choices(
                &TrailAddress::parse(CHANGE).unwrap(),
                Cancellation::default()
            )
            .is_err()
    );
    assert!(!dir.path().join("calls.jsonl").exists());
}

#[test]
#[cfg(unix)]
fn service_preserves_typed_choices_and_persists_only_the_selected_snapshot() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::{OpenRequest, WorkbenchServices};
    use std::sync::Arc;
    for scenario in ["multiple", "partial"] {
        let (dir, reader) = fixture(scenario);
        let mut services = Services::new(&dir.path().join("state"), false).unwrap();
        services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
        let error = services
            .open(
                OpenRequest::Remote {
                    provider: ProviderId::ENTIRE,
                    address: PROJECT.into(),
                },
                Cancellation::default(),
            )
            .unwrap_err();
        let choices = error.choices.unwrap();
        assert_eq!(choices.title(), "Project intent");
        assert!(choices.entries()[0].label.contains("feature/work"));
        assert_eq!(choices.possibly_partial(), scenario == "partial");
        assert!(services.recent().unwrap().is_empty());
        let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
        let cancel = Cancellation::default();
        cancel.cancel();
        assert!(choices.open(0, cancel).is_err());
        assert!(choices.open(usize::MAX, Cancellation::default()).is_err());
        assert_eq!(
            calls,
            std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap()
        );
        let opened = choices.open(0, Cancellation::default()).unwrap();
        assert_eq!(
            opened
                .snapshot
                .remote
                .as_ref()
                .unwrap()
                .entire
                .as_ref()
                .unwrap()
                .address,
            CHANGE
        );
        assert_eq!(
            choices.entries()[0].request,
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address: CHANGE.into()
            }
        );
        assert_eq!(services.recent().unwrap().len(), 1);
        let resumed = services
            .open(
                OpenRequest::Resume(opened.snapshot.id.clone()),
                Cancellation::default(),
            )
            .unwrap();
        assert_eq!(resumed.snapshot.id, opened.snapshot.id);
        assert!(!services.writes_enabled_for(&ProviderId::ENTIRE));
    }
}

#[test]
#[cfg(unix)]
fn service_auto_opens_complete_single_change_and_rejects_stale_selection() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::{OpenRequest, WorkbenchServices};
    use std::sync::Arc;
    let (dir, reader) = fixture("normal");
    let mut services = Services::new(&dir.path().join("state"), false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    assert!(
        services
            .open(
                OpenRequest::Remote {
                    provider: ProviderId::ENTIRE,
                    address: PROJECT.into()
                },
                Cancellation::default()
            )
            .is_ok()
    );
    std::fs::write(dir.path().join("scenario"), "multiple").unwrap();
    let choices = services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address: PROJECT.into(),
            },
            Cancellation::default(),
        )
        .unwrap_err()
        .choices
        .unwrap();
    std::fs::write(dir.path().join("scenario"), "account-switch").unwrap();
    assert!(choices.open(0, Cancellation::default()).is_err());
    assert_eq!(services.recent().unwrap().len(), 1);
}

#[test]
#[cfg(unix)]
fn project_threads_use_their_own_region_cursor_and_identity() {
    use diffz_core::discussion::{ConversationKind, DiscussionScope, conversation};
    let (dir, reader) = fixture("trail-threads");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let cancel = Cancellation::default();
    let list = reader.discussions(&target, cancel.clone()).unwrap();
    assert_eq!(list.event_cursors, ["5", "6", "7", "8"]);
    assert_eq!(list.items.len(), 4);
    assert!(!list.has_more);
    let findings = reader.findings(&target, cancel.clone()).unwrap();
    let rows = conversation(&findings, &list);
    let row = rows
        .iter()
        .find(|r| r.discussion_id.as_deref() == Some("standalone"))
        .unwrap();
    assert_eq!(row.kind, ConversationKind::Discussion);
    assert_eq!(row.author, "Alice");
    assert_eq!(
        Some(&row.discussion_owner),
        target.entire.as_ref().unwrap().project_trail_id.as_ref()
    );
    let detail = reader
        .scoped_discussion(
            &target,
            DiscussionScope::Trail,
            "standalone",
            cancel.clone(),
        )
        .unwrap();
    assert_eq!(detail.messages[0].body, "Retry timeouts?");
    assert_eq!(detail.event_cursor, "9");
    for scenario in [
        "trail-threads-cross",
        "trail-threads-loop",
        "moving-parent",
        "wrong-parent-id",
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        assert!(
            reader.discussions(&target, cancel.clone()).is_err(),
            "{scenario}"
        );
    }
    std::fs::write(dir.path().join("scenario"), "trail-threads-cross").unwrap();
    assert!(
        reader
            .scoped_discussion(
                &target,
                DiscussionScope::Trail,
                "standalone",
                cancel.clone()
            )
            .is_err()
    );
    for scenario in ["repo-only", "trail-threads-denied"] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        assert_eq!(
            reader
                .discussions(&target, cancel.clone())
                .unwrap()
                .items
                .len(),
            2
        );
    }
}

#[test]
#[cfg(unix)]
fn discussion_lists_preserve_identity_pagination_and_unanchored_finding_context() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    let list = reader.discussions(target, Cancellation::default()).unwrap();
    assert!(!list.has_more);
    assert_eq!(list.items.len(), 2);
    assert_eq!(list.event_cursors, ["5", "6", "0"]);
    assert_eq!(list.items[0].id, "discussion_1");
    assert_eq!(list.items[0].etag.as_deref(), Some("summary-etag"));
    assert_eq!(list.items[0].last_message_author.as_deref(), Some("agent"));
    assert_eq!(
        list.items[0].last_message_at.as_deref(),
        Some("2026-11-08T00:01:00Z")
    );
    assert_eq!(list.items[0].participants[0].login, "alice");
    assert_eq!(list.items[0].participants[0].identity["kind"], "user");
    assert_eq!(
        list.items[0].participants[0].actor_account_id.as_deref(),
        Some("account_1")
    );
    assert_eq!(list.items[1].kind, "review_comment");
    assert!(list.items[1].resolved);
    assert_eq!(
        list.items[1].review_comment_id.as_deref(),
        Some("finding_2")
    );
    assert_eq!(
        list.items[1].review_comment["code_version_id"],
        "version_old"
    );
    let detail = reader
        .discussion(target, "discussion_1", Cancellation::default())
        .unwrap();
    assert_eq!(detail.messages[0].id, "message_1");
    assert_eq!(detail.messages[0].etag.as_deref(), Some("message-etag"));
    assert_eq!(detail.messages[0].replies[0].id, "reply_1");
    assert_eq!(detail.messages[0].replies[0].identity["kind"], "agent");
    assert_eq!(detail.messages[0].replies[0].body, "");
    let calls = request_log(&dir);
    let endpoints: Vec<_> = calls
        .iter()
        .filter_map(|call| call["args"][6].as_str())
        .collect();
    assert!(endpoints.contains(&CHANGE_API));
    let discussions = format!("{CHANGE_API}/discussions");
    assert!(endpoints.iter().any(|endpoint| {
        endpoint
            .split_once('?')
            .is_some_and(|(path, _)| path == discussions)
    }));
    assert!(endpoints.contains(&format!("{discussions}/discussion_1").as_str()));
    assert!(!endpoints.iter().any(|endpoint| {
        endpoint
            .strip_prefix("/api/v1/repos/")
            .and_then(|path| path.split('/').nth(1))
            == Some("trails")
    }));
    assert!(
        endpoints
            .iter()
            .all(|endpoint| !endpoint.contains("include_messages"))
    );
    for scenario in [
        "discussion-denied",
        "discussion-malformed",
        "discussion-overflow",
        "discussion-bad-cursor",
        "discussion-cross",
        "discussion-duplicate",
        "discussion-loop",
        "discussion-moving",
        "account-switch",
        "foreign-placement",
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        assert!(
            reader.discussions(target, Cancellation::default()).is_err(),
            "{scenario}"
        );
    }
}

#[test]
#[cfg(unix)]
fn discussion_limits_empty_results_and_lazy_detail_errors_are_explicit() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    for scenario in [
        "discussion-duplicate-message",
        "discussion-missing-body",
        "discussion-large-body",
        "discussion-too-many-messages",
        "discussion-wrong-id",
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        assert!(
            reader
                .discussion(target, "discussion_1", Cancellation::default())
                .is_err(),
            "{scenario}"
        );
    }
    std::fs::write(dir.path().join("scenario"), "discussion-cap").unwrap();
    let limited = reader.discussions(target, Cancellation::default()).unwrap();
    assert_eq!(limited.items.len(), 10);
    assert!(limited.has_more);
    std::fs::write(dir.path().join("scenario"), "discussion-empty").unwrap();
    let empty = reader.discussions(target, Cancellation::default()).unwrap();
    assert!(empty.items.is_empty());
    assert!(!empty.has_more);
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(reader.discussions(target, cancelled).is_err());
    assert!(
        reader
            .discussion(target, "../bad", Cancellation::default())
            .is_err()
    );
}

#[test]
#[cfg(unix)]
fn discussion_raw_byte_limits_reject_padding_escapes_and_aggregate_pages() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    for scenario in [
        "discussion-byte-padding",
        "discussion-byte-escapes",
        "discussion-byte-cumulative",
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let error = reader
            .discussions(target, Cancellation::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains("output limit"), "{scenario}: {error}");
    }
    std::fs::write(
        dir.path().join("scenario"),
        "discussion-detail-byte-padding",
    )
    .unwrap();
    let error = reader
        .discussion(target, "discussion_1", Cancellation::default())
        .unwrap_err()
        .to_string();
    assert!(error.contains("output limit"), "{error}");
}

#[test]
#[cfg(unix)]
fn discussion_service_dispatch_is_lazy_nonpersisting_and_preserves_shared_metadata() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::WorkbenchServices;
    use std::sync::Arc;
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let mut services = Services::new(&dir.path().join("service-state"), false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    let list = services
        .discussions(&target, Cancellation::default())
        .unwrap();
    let json = serde_json::to_value(&list).unwrap();
    let shared: diffz_core::discussion::DiscussionList =
        serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(shared).unwrap(), json);
    assert_eq!(list.items[0].id, "discussion_1");
    let detail = services
        .discussion(&target, "discussion_1", Cancellation::default())
        .unwrap();
    assert_eq!(detail.messages[0].replies[0].id, "reply_1");
    let json = serde_json::to_value(&detail).unwrap();
    let shared: diffz_core::discussion::DiscussionDetail =
        serde_json::from_value(json.clone()).unwrap();
    assert_eq!(serde_json::to_value(shared).unwrap(), json);
    assert!(
        services.recent().unwrap().is_empty(),
        "metadata reads never store a snapshot"
    );
    let before = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(services.discussions(&target, cancel.clone()).is_err());
    assert!(
        services
            .discussion(&target, "discussion_1", cancel)
            .is_err()
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap(),
        before
    );
    std::fs::write(dir.path().join("scenario"), "discussion-denied").unwrap();
    assert!(
        services
            .discussions(&target, Cancellation::default())
            .is_err()
    );
    std::fs::write(dir.path().join("scenario"), "discussion-empty").unwrap();
    assert!(
        services
            .discussions(&target, Cancellation::default())
            .unwrap()
            .items
            .is_empty()
    );
}

#[test]
#[cfg(unix)]
fn discussion_service_rejects_success_returned_after_cancellation() {
    use diffz_adapters::{provider::ReviewRemote, service::Services};
    use diffz_core::provider::WorkbenchServices;
    use std::sync::Arc;
    struct Cancelling;
    impl ReviewProvider for Cancelling {
        fn rules(&self) -> Arc<dyn ReviewRules> {
            Arc::new(EntireRules)
        }
        fn accepts(&self, _: &str) -> bool {
            false
        }
        fn open(&self, _: &str, _: Cancellation) -> diffz_adapters::Result<Snapshot> {
            panic!("unexpected open")
        }
        fn source(
            &self,
            _: &RemoteTarget,
            _: &str,
            _: &str,
            _: Cancellation,
        ) -> diffz_adapters::Result<Vec<u8>> {
            panic!("unexpected source")
        }
        fn remote(&self) -> diffz_adapters::Result<Arc<dyn ReviewRemote>> {
            panic!("unexpected writes")
        }
        fn discussions(
            &self,
            _: &RemoteTarget,
            cancel: Cancellation,
        ) -> diffz_adapters::Result<diffz_core::discussion::DiscussionList> {
            cancel.cancel();
            Ok(diffz_core::discussion::DiscussionList {
                items: vec![],
                has_more: false,
                event_cursors: vec![],
            })
        }
    }
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let mut services = Services::new(&dir.path().join("service-state"), false).unwrap();
    services.register(Arc::new(Cancelling), false);
    assert!(
        services
            .discussions(&target, Cancellation::default())
            .is_err()
    );
    // Default unsupported detail must remain an error, not an empty result.
    assert!(
        services
            .discussion(&target, "discussion_1", Cancellation::default())
            .is_err()
    );
    assert!(services.recent().unwrap().is_empty());
}

#[cfg(unix)]
const BODY_TEXT: &str = "BODY TEXT MUST NOT APPEAR";

#[cfg(unix)]
fn calls_to(dir: &tempfile::TempDir, route: &str) -> Vec<serde_json::Value> {
    request_log(dir)
        .into_iter()
        .filter(|call| call["args"][6].as_str().is_some_and(|e| e.contains(route)))
        .collect()
}

#[test]
#[cfg(unix)]
fn each_read_failure_has_its_own_message_without_body_text() {
    let cases = [
        (
            "diff-404-type-ref-not-found",
            "cannot find a branch or commit",
        ),
        ("diff-404-type-repo-gone", "empty or has been deleted"),
        ("diff-404-type-path-not-found", "cannot find this path"),
        (
            "diff-404-type-something-new",
            "could not find this resource",
        ),
        ("diff-404", "could not find this resource"),
        ("diff-404-empty", "could not find this resource"),
        ("diff-401", "did not accept this login"),
        ("diff-403", "denied this login access"),
        ("diff-429", "rate limiting these reads; try again later"),
        (
            "diff-429-after-30",
            "rate limiting these reads; try again in 30 seconds",
        ),
        (
            "diff-503",
            "temporarily unavailable or its code host is rate limiting it; try again later",
        ),
        ("diff-503-after-600", "try again in about 10 minutes"),
        ("diff-500", "could not answer this read (HTTP 500)"),
        ("diff-502", "could not answer this read (HTTP 502)"),
        ("diff-409", "refused this read (HTTP 409)"),
    ];
    let mut messages = std::collections::BTreeSet::new();
    for (scenario, fragment) in cases {
        let (dir, reader) = fixture(scenario);
        let err = capture(&reader, CHANGE).unwrap_err().to_string();
        assert!(err.contains(fragment), "{scenario}: {err}");
        assert!(!err.contains(BODY_TEXT), "{scenario}: {err}");
        // None of these is worth another attempt within the wait budget.
        assert_eq!(calls_to(&dir, "/diff?").len(), 1, "{scenario}");
        messages.insert(err);
    }
    // Same-meaning cases share a message; the rest are distinct.
    assert_eq!(messages.len(), cases.len() - 2);
}

#[test]
#[cfg(unix)]
fn a_lagging_replica_is_read_again_then_given_up_on() {
    let (dir, reader) = fixture("diff-lag-once");
    let snapshot = capture(&reader, CHANGE).unwrap();
    assert_eq!(snapshot.patch.files.len(), 5);
    assert_eq!(calls_to(&dir, "/diff?").len(), 2);

    let (dir, reader) = fixture("diff-404-type-object-missing");
    let started = std::time::Instant::now();
    let err = capture(&reader, CHANGE).unwrap_err().to_string();
    assert!(err.contains("replica has not caught up"), "{err}");
    assert!(!err.contains(BODY_TEXT));
    assert_eq!(calls_to(&dir, "/diff?").len(), 3);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
}

#[test]
#[cfg(unix)]
fn rate_limits_are_retried_only_within_the_wait_budget() {
    let (dir, reader) = fixture("diff-429-once");
    assert!(capture(&reader, CHANGE).is_ok());
    assert_eq!(calls_to(&dir, "/diff?").len(), 2);

    let (dir, reader) = fixture("diff-503-after-1");
    let err = capture(&reader, CHANGE).unwrap_err().to_string();
    assert!(err.contains("try again in 1 second"), "{err}");
    assert_eq!(calls_to(&dir, "/diff?").len(), 3);

    // Waiting 11 seconds would pass the 10-second budget, so the read fails at once.
    let (dir, reader) = fixture("diff-429-after-11");
    let started = std::time::Instant::now();
    let err = capture(&reader, CHANGE).unwrap_err().to_string();
    assert!(err.contains("try again in 11 seconds"), "{err}");
    assert_eq!(calls_to(&dir, "/diff?").len(), 1);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
#[cfg(unix)]
fn a_lagging_read_is_not_sent_again_once_the_change_moves() {
    let (dir, reader) = fixture("diff-lag-moving");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let moved = "d".repeat(40);
    assert_eq!(snapshot.remote.as_ref().unwrap().head, moved);
    let diffs = calls_to(&dir, "/diff?");
    let old_head = format!("head={}", "b".repeat(40));
    assert_eq!(
        diffs
            .iter()
            .filter(|call| call["args"][6].as_str().unwrap().contains(&old_head))
            .count(),
        1,
        "the read for the old head was sent again"
    );
    assert_eq!(diffs.len(), 2);
}

#[test]
#[cfg(unix)]
fn cancellation_ends_a_retry_wait() {
    let (dir, reader) = fixture("diff-wait");
    let cancel = Cancellation::default();
    let worker_cancel = cancel.clone();
    let worker = std::thread::spawn(move || {
        reader.snapshot(&TrailAddress::parse(CHANGE).unwrap(), worker_cancel)
    });
    wait_for(&dir.path().join("diff-waiting"));
    std::thread::sleep(std::time::Duration::from_millis(200));
    let cancelled = std::time::Instant::now();
    cancel.cancel();
    let err = worker.join().unwrap().unwrap_err().to_string();
    assert!(cancelled.elapsed() < std::time::Duration::from_secs(1));
    assert!(err.contains("cancelled"), "{err}");
    assert_eq!(calls_to(&dir, "/diff?").len(), 1);
}

#[cfg(unix)]
fn wait_for(marker: &std::path::Path) {
    let started = std::time::Instant::now();
    while !marker.exists() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{}",
            marker.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn read_source(
    dir: &tempfile::TempDir,
    reader: &EntireReader,
    target: &RemoteTarget,
    scenario: &str,
) -> diffz_adapters::Result<Vec<u8>> {
    std::fs::write(dir.path().join("scenario"), scenario).unwrap();
    reader.source(target, "data.json", &target.head, Cancellation::default())
}

#[test]
#[cfg(unix)]
fn raw_source_failures_name_their_cause() {
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    for (scenario, fragment) in [
        (
            "source-missing-file",
            "does not exist at the captured revision",
        ),
        ("source-ref-not-found", "cannot find a branch or commit"),
        ("source-404", "could not find this resource"),
        ("source-redirect", "refused this read (HTTP 302)"),
        ("source-lag", "replica has not caught up"),
        ("source-429", "try again in 1 second"),
        ("source-too-large", "32 MiB safety limit"),
        ("source-declared-too-large", "32 MiB safety limit"),
    ] {
        let err = read_source(&dir, &reader, &target, scenario)
            .unwrap_err()
            .to_string();
        assert!(err.contains(fragment), "{scenario}: {err}");
        assert!(!err.contains(BODY_TEXT), "{scenario}: {err}");
        assert!(!err.contains("evil.example"), "{scenario}: {err}");
    }
    std::fs::remove_file(dir.path().join("curl.count")).unwrap();
    assert_eq!(
        read_source(&dir, &reader, &target, "source-lag-once").unwrap(),
        br#"{"value":2,"nested":{"x":3}}"#
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("curl.count")).unwrap(),
        "2"
    );
}

#[test]
#[cfg(unix)]
fn raw_source_keeps_crlf_and_binary_bytes() {
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    assert_eq!(
        read_source(&dir, &reader, &target, "source-crlf").unwrap(),
        b"first\r\nsecond\r\nno final newline"
    );
    let mut binary: Vec<u8> = (0..=255).collect();
    binary.extend_from_slice(b"\x00\xff\r\n");
    assert_eq!(
        read_source(&dir, &reader, &target, "source-binary").unwrap(),
        binary
    );
}

#[test]
#[cfg(unix)]
fn cancelling_a_source_read_stops_a_slow_login_or_curl() {
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    for (scenario, marker) in [
        ("login-sleep", "login-sleeping"),
        ("source-sleep", "curl-sleeping"),
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let cancel = Cancellation::default();
        let (worker_cancel, reader, target) = (cancel.clone(), reader.clone(), target.clone());
        let worker = std::thread::spawn(move || {
            reader.source(&target, "data.json", &target.head, worker_cancel)
        });
        wait_for(&dir.path().join(marker));
        let cancelled = std::time::Instant::now();
        cancel.cancel();
        let result = worker.join().unwrap();
        assert!(
            cancelled.elapsed() < std::time::Duration::from_secs(1),
            "{scenario}"
        );
        assert!(
            result.unwrap_err().to_string().contains("cancelled"),
            "{scenario}"
        );
    }
}

#[test]
#[cfg(unix)]
fn service_source_lines_follow_the_callers_cancellation() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::WorkbenchServices;
    use std::sync::Arc;
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let mut services = Services::new(&dir.path().join("service-state"), false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    std::fs::write(dir.path().join("scenario"), "source-crlf").unwrap();
    assert_eq!(
        services
            .source_lines(
                &target,
                "data.json",
                &target.head,
                2,
                5,
                Cancellation::default()
            )
            .unwrap(),
        ["second", "no final newline"]
    );
    std::fs::write(dir.path().join("scenario"), "source-binary").unwrap();
    assert!(
        services
            .source_lines(
                &target,
                "data.json",
                &target.head,
                1,
                5,
                Cancellation::default()
            )
            .is_err()
    );
    std::fs::write(dir.path().join("scenario"), "source-sleep").unwrap();
    let cancel = Cancellation::default();
    let worker_cancel = cancel.clone();
    let worker = std::thread::spawn(move || {
        services.source_lines(&target, "data.json", &target.head, 1, 5, worker_cancel)
    });
    wait_for(&dir.path().join("curl-sleeping"));
    let cancelled = std::time::Instant::now();
    cancel.cancel();
    assert!(worker.join().unwrap().is_err());
    assert!(cancelled.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
#[cfg(unix)]
fn trail_intent_and_reviewer_states_come_with_the_change_without_a_decision() {
    let (dir, reader) = fixture("normal");
    let child = capture(&reader, CHANGE).unwrap();
    let project = capture(&reader, PROJECT).unwrap();
    assert_eq!(child.id, project.id);
    for snapshot in [&child, &project] {
        let trail = snapshot.overview.trail.as_ref().unwrap();
        assert_eq!(trail.number, 42);
        assert_eq!(trail.title, "Project intent");
        assert_eq!(
            trail.intent.as_deref(),
            Some("Ship the widget\n\n- keep JSON byte-exact")
        );
        assert_eq!(
            snapshot.overview.description.as_deref(),
            Some("Describe intent")
        );
        let reviewers: Vec<_> = snapshot
            .overview
            .reviewers
            .as_ref()
            .unwrap()
            .iter()
            .map(|r| (r.login.as_str(), r.stale, r.approved()))
            .collect();
        assert_eq!(
            reviewers,
            [
                ("alice", false, true),
                ("bob", true, false),
                ("carol", false, false)
            ]
        );
        assert_eq!(snapshot.overview.decision, None);
        assert_eq!(
            diffz_core::trail::approval_note(snapshot.remote.as_ref()),
            None
        );
    }
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(calls.contains("intent_document=true"));
    assert!(!calls.contains("/approvals"), "history is read on demand");

    let (_dir, reader) = fixture("gh-normal");
    let mirror = capture(&reader, &CHANGE.replace("/et/", "/gh/")).unwrap();
    assert_eq!(
        diffz_core::trail::approval_note(mirror.remote.as_ref()),
        Some("Entire approvals do not count as GitHub reviews.")
    );
    assert!(mirror.overview.trail.is_some());
    assert_eq!(mirror.overview.decision, None);

    let (_dir, reader) = fixture("no-reviewers");
    let none = capture(&reader, CHANGE).unwrap();
    assert_eq!(none.overview.reviewers, Some(vec![]));
    assert_eq!(none.overview.decision, None);
}

#[test]
#[cfg(unix)]
fn an_unreadable_parent_trail_shows_no_intent_and_no_error() {
    for scenario in ["trail-denied", "trail-other-id", "repo-only"] {
        let (_dir, reader) = fixture(scenario);
        let snapshot = capture(&reader, CHANGE).unwrap();
        assert_eq!(snapshot.overview.trail, None, "{scenario}");
        assert_eq!(snapshot.patch.files.len(), 5, "{scenario}");
        assert!(
            !snapshot
                .overview
                .notices
                .iter()
                .any(|n| n.text().contains("parent Trail") || n.text().contains("denied")),
            "{scenario}: {:?}",
            snapshot.overview.notices
        );
    }
    let (dir, reader) = fixture("missing-parent");
    let legacy = capture(&reader, LEGACY).unwrap();
    assert_eq!(legacy.overview.trail, None);
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(!calls.contains("/api/v1/project-resolver/"));
}

#[test]
#[cfg(unix)]
fn approval_history_is_read_on_demand_as_returned_and_survives_a_missing_route() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::{OpenRequest, WorkbenchServices};
    use std::sync::Arc;
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.clone().unwrap();
    let mut services = Services::new(&dir.path().join("state"), false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    let opened = services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address: CHANGE.into(),
            },
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(opened.snapshot.id, snapshot.id);

    let events = services
        .approvals(&target, Cancellation::default())
        .unwrap();
    let ids: Vec<_> = events.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["approval_1", "approval_2", "approval_3"]);
    assert!(events[0].on_earlier_commit(&target.head));
    assert!(
        events[0]
            .summary(&target.head)
            .ends_with("on an earlier commit")
    );
    assert!(!events[1].on_earlier_commit(&target.head));
    assert_eq!(events[1].body.as_deref(), Some("Looks right"));
    assert_eq!(events[2].action(), "requested changes");
    let calls = request_log(&dir);
    assert!(calls.iter().any(|call| {
        call["args"][6].as_str() == Some(&format!("{CHANGE_API}/approvals"))
            && call["api_origin"] == "https://aws-eu-west-1.api.entire.io"
    }));
    assert!(
        calls
            .iter()
            .filter(|v| v["args"][0] == "api")
            .all(|v| v["args"][5] == "GET")
    );

    std::fs::write(dir.path().join("scenario"), "approvals-empty").unwrap();
    assert!(
        services
            .approvals(&target, Cancellation::default())
            .unwrap()
            .is_empty()
    );

    std::fs::write(dir.path().join("scenario"), "approvals-absent").unwrap();
    let error = services
        .approvals(&target, Cancellation::default())
        .unwrap_err();
    let notice = diffz_core::trail::history_unavailable(&error.message);
    assert!(notice.contains("could not be read"), "{notice}");
    assert!(
        error.message.contains("could not find this resource"),
        "{}",
        error.message
    );
    // The review stays usable: it resumes unchanged with its drafts and view.
    let resumed = services
        .open(
            OpenRequest::Resume(snapshot.id.clone()),
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(resumed.snapshot.id, snapshot.id);
    assert_eq!(resumed.snapshot.patch.files.len(), 5);
    assert_eq!(resumed.snapshot.overview.decision, None);
    assert_eq!(services.recent().unwrap().len(), 1);

    for scenario in ["moving", "account-switch"] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        assert!(
            services
                .approvals(&target, Cancellation::default())
                .is_err(),
            "{scenario}"
        );
    }
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(services.approvals(&target, cancel).is_err());
}

#[test]
#[cfg(unix)]
fn a_review_saved_before_trail_context_loads_with_its_id() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    assert!(snapshot.overview.trail.is_some());
    let mut saved = serde_json::to_value(&snapshot).unwrap();
    let overview = saved["overview"].as_object_mut().unwrap();
    overview.remove("trail").unwrap();
    overview.remove("reviewers").unwrap();
    let legacy: Snapshot = serde_json::from_value(saved).unwrap();
    assert_eq!(legacy.id, snapshot.id);
    assert!(legacy.verify_identity());
    assert_eq!(legacy.overview.trail, None);
    assert_eq!(legacy.overview.reviewers, None);
    let store = diffz_adapters::store::Store::open(&dir.path().join("db")).unwrap();
    store.put_snapshot(&legacy).unwrap();
    let restored = store.opened(&snapshot.id).unwrap().snapshot;
    assert_eq!(restored.id, snapshot.id);
    assert!(restored.verify_identity());
    assert_eq!(restored.overview.decision, None);
}

#[test]
#[cfg(unix)]
fn the_trail_picker_lists_readable_changes_and_drafts_stay_with_their_change() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::{OpenRequest, WorkbenchServices};
    use std::sync::Arc;
    for scenario in ["normal", "multiple", "partial"] {
        let (dir, reader) = fixture(scenario);
        let mut services = Services::new(&dir.path().join("state"), false).unwrap();
        services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
        let opened = services
            .open(
                OpenRequest::Remote {
                    provider: ProviderId::ENTIRE,
                    address: CHANGE.into(),
                },
                Cancellation::default(),
            )
            .unwrap();
        let target = opened.snapshot.remote.clone().unwrap();
        let draft = Draft {
            id: DraftId(format!("{scenario}-note")),
            snapshot: opened.snapshot.id.clone(),
            file: opened.snapshot.patch.files[0].id.clone(),
            side: Side::Right,
            start_line: 1,
            line: 1,
            file_level: false,
            body: "Stays here".into(),
            version: 1,
            saved_version: 0,
            published: false,
        };
        services.save_draft(draft).unwrap();
        let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
        let choices = services
            .trail_changes(&target, Cancellation::default())
            .unwrap();
        // Even a single complete Change is offered as a list, not reopened.
        assert_eq!(choices.title(), "Project intent");
        assert_eq!(choices.possibly_partial(), scenario == "partial");
        let expected = if scenario == "multiple" { 2 } else { 1 };
        assert_eq!(choices.entries().len(), expected, "{scenario}");
        assert_eq!(
            choices.entries()[0].request,
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address: CHANGE.into()
            }
        );
        let listing = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
        assert!(!listing[calls.len()..].contains("/diff?"));
        let same = choices.open(0, Cancellation::default()).unwrap();
        assert_eq!(same.snapshot.id, opened.snapshot.id);
        assert_eq!(same.drafts.len(), 1);
        if scenario == "multiple" {
            assert!(choices.entries()[1].label.contains("other"));
        }
    }

    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let mut services = Services::new(&dir.path().join("state"), false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    std::fs::write(dir.path().join("scenario"), "account-switch").unwrap();
    assert!(
        services
            .trail_changes(&target, Cancellation::default())
            .is_err()
    );
    let (_dir, reader) = fixture("missing-parent");
    let orphan = capture(&reader, LEGACY).unwrap().remote.unwrap();
    assert!(
        reader
            .trail_choices(&orphan, Cancellation::default())
            .unwrap_err()
            .to_string()
            .contains("parent Trail")
    );
}

#[test]
#[cfg(unix)]
fn findings_follow_next_cursor_send_both_filters_and_join_their_threads() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    let findings = reader.findings(target, Cancellation::default()).unwrap();
    assert!(!findings.has_more);
    assert_eq!(findings.event_cursors, ["42", "43"]);
    let ids: Vec<_> = findings.items.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["finding_1", "finding_2"]);
    let agent = &findings.items[1];
    assert_eq!(agent.status, "dismissed");
    assert_eq!(agent.stale_outcome, "stale");
    assert_eq!(
        agent.source.as_ref().unwrap().agent.name,
        "Security reviewer"
    );
    assert_eq!(agent.location.file_path.as_deref(), Some("new.txt"));
    assert_eq!(agent.suggested_changes[0].change_type, "unified_diff");
    assert!(
        agent.suggested_changes[0]
            .patch
            .as_deref()
            .unwrap()
            .contains("+checked")
    );
    let pages: Vec<_> = request_log(&dir)
        .iter()
        .filter_map(|call| call["args"][6].as_str().map(String::from))
        .filter(|endpoint| endpoint.starts_with(&format!("{CHANGE_API}/reviews/comments?")))
        .collect();
    assert_eq!(pages.len(), 2);
    for page in &pages {
        assert!(
            page.contains("stale=any") && page.contains("include_dismissed=true"),
            "{page}"
        );
        assert!(page.contains("per_page=100"), "{page}");
    }
    assert!(!pages[0].contains("cursor="));
    assert!(pages[1].contains("cursor=opaque%2B%2F%3Dpage"));

    let discussions = reader.discussions(target, Cancellation::default()).unwrap();
    let rows = diffz_core::discussion::conversation(&findings, &discussions);
    assert_eq!(rows.len(), 3, "finding_2 and discussion_2 are one row");
    let joined: Vec<_> = rows
        .iter()
        .filter(|r| r.discussion_id.as_deref() == Some("discussion_2"))
        .collect();
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].finding.as_ref().unwrap().id, "finding_2");
    assert_eq!(joined[0].author, "Security reviewer");
    let person = rows
        .iter()
        .find(|r| r.finding.as_ref().is_some_and(|f| f.id == "finding_1"))
        .unwrap();
    assert_eq!(person.author, "Alice");
    assert_eq!(person.title, "Why is this public?");
}

#[test]
#[cfg(unix)]
fn findings_are_placed_only_where_their_review_head_lines_and_text_match() {
    use diffz_core::discussion::{Placement, Unplaced, conversation, place_rows};
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    std::fs::write(dir.path().join("scenario"), "findings-placement").unwrap();
    let findings = reader.findings(target, Cancellation::default()).unwrap();
    let versions: Vec<_> = findings
        .versions
        .iter()
        .map(|v| {
            (
                v.review_id.as_str(),
                v.code_version_id.as_str(),
                v.head_sha.as_deref(),
            )
        })
        .collect();
    let head = "b".repeat(40);
    let moved = "d".repeat(40);
    assert_eq!(
        versions,
        [
            ("review_head", "version_head", Some(head.as_str())),
            ("review_old", "version_old", Some(moved.as_str())),
        ]
    );
    let reviews: Vec<_> = request_log(&dir)
        .iter()
        .filter_map(|call| call["args"][6].as_str().map(String::from))
        .filter(|e| e.starts_with(&format!("{CHANGE_API}/reviews/review_")))
        .collect();
    assert_eq!(
        reviews,
        [
            format!("{CHANGE_API}/reviews/review_head?per_page=1"),
            format!("{CHANGE_API}/reviews/review_old?per_page=1"),
        ]
    );

    let empty = diffz_core::discussion::DiscussionList {
        items: vec![],
        has_more: false,
        event_cursors: vec![],
    };
    let mut rows = conversation(&findings, &empty);
    place_rows(&mut rows, &findings.versions, &snapshot, &target.head);
    let placed = |id: &str| {
        rows.iter()
            .find(|r| r.finding.as_ref().is_some_and(|f| f.id == id))
            .and_then(|r| r.placement.clone())
            .unwrap()
    };
    assert_eq!(
        placed("finding_match"),
        Placement::Lines {
            path: "new.txt".into(),
            start: 1,
            end: 1
        }
    );
    assert_eq!(
        placed("finding_moved"),
        Placement::Unplaced(Unplaced::TextMismatch)
    );
    assert_eq!(
        placed("finding_stale"),
        Placement::Unplaced(Unplaced::OtherVersion(moved.clone()))
    );
    assert_eq!(
        placed("finding_renamed"),
        Placement::Unplaced(Unplaced::Renamed("new.txt".into()))
    );
    assert_eq!(
        placed("finding_file"),
        Placement::File {
            path: "run.sh".into()
        }
    );
    assert_eq!(placed("finding_change"), Placement::Change);
    let marks: Vec<_> = rows
        .iter()
        .filter_map(diffz_core::discussion::annotation)
        .map(|a| a.anchor)
        .collect();
    assert_eq!(marks.len(), 2, "one line mark and one file mark: {marks:?}");
    assert_eq!(
        marks
            .iter()
            .filter(|a| matches!(a, diffz_core::annotation::Anchor::Lines { .. }))
            .count(),
        1
    );

    // A review detail that cannot be read or names another Change resolves nothing,
    // and the list still loads.
    for scenario in ["findings-review-denied", "findings-review-cross"] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let findings = reader.findings(target, Cancellation::default()).unwrap();
        assert_eq!(findings.items.len(), 2, "{scenario}");
        assert!(findings.versions.is_empty(), "{scenario}");
    }
}

#[test]
#[cfg(unix)]
fn finding_reads_fail_instead_of_returning_a_short_or_empty_list() {
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.as_ref().unwrap();
    for (scenario, expected) in [
        ("findings-loop", "repeated cursor"),
        ("findings-malformed", "unsupported shape"),
        ("findings-cross", "cross-Change"),
        ("findings-duplicate", "repeat an identity"),
        ("findings-unauthorized", "did not accept this login"),
        ("findings-missing", "could not find this resource"),
        ("findings-byte-padding", "output limit"),
        ("discussion-moving", "Change moved"),
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let error = reader
            .findings(target, Cancellation::default())
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{scenario}: {error}");
    }
    std::fs::write(dir.path().join("scenario"), "findings-cap").unwrap();
    let capped = reader.findings(target, Cancellation::default()).unwrap();
    assert_eq!(capped.items.len(), 10);
    assert!(capped.has_more);
    std::fs::write(dir.path().join("scenario"), "findings-empty").unwrap();
    let empty = reader.findings(target, Cancellation::default()).unwrap();
    assert!(empty.items.is_empty() && !empty.has_more);
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(reader.findings(target, cancelled).is_err());
}

#[test]
#[cfg(unix)]
fn findings_and_discussions_never_change_the_saved_review() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::{OpenRequest, WorkbenchServices};
    use std::sync::Arc;
    let (dir, reader) = fixture("normal");
    let mut services = Services::new(&dir.path().join("service-state"), false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    let opened = services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address: CHANGE.into(),
            },
            Cancellation::default(),
        )
        .unwrap();
    let target = opened.snapshot.remote.clone().unwrap();
    let saved = || {
        let resumed = services
            .open(
                OpenRequest::Resume(opened.snapshot.id.clone()),
                Cancellation::default(),
            )
            .unwrap();
        (
            serde_json::to_string(&resumed.snapshot).unwrap(),
            resumed.drafts.len(),
        )
    };
    let before = saved();
    let findings = services.findings(&target, Cancellation::default()).unwrap();
    assert_eq!(findings.items.len(), 2);
    services
        .discussions(&target, Cancellation::default())
        .unwrap();
    services
        .discussion(&target, "discussion_1", Cancellation::default())
        .unwrap();
    let after = saved();
    assert_eq!(before, after);
    for read in [
        "finding_1",
        "finding_2",
        "Security reviewer",
        "discussion_1",
        "message_1",
    ] {
        assert!(!after.0.contains(read), "{read} was saved");
    }
    std::fs::write(dir.path().join("scenario"), "findings-unauthorized").unwrap();
    assert!(services.findings(&target, Cancellation::default()).is_err());
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(services.findings(&target, cancelled).is_err());
}

#[test]
#[cfg(unix)]
fn checkpoints_list_range_files_and_opaque_ids_without_transcripts() {
    use diffz_core::review_details::{CHECKPOINT_ANNOTATION_TITLE, CheckpointStatus};
    let (dir, reader) = fixture("normal");
    let snapshot = capture(&reader, CHANGE).unwrap();
    let target = snapshot.remote.clone().unwrap();
    let report = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(
        report.status,
        CheckpointStatus::Available {
            capped_at: None,
            commits_capped_at: None,
        }
    );
    assert!(report.is_complete());
    assert_eq!(report.status_line(), None);
    assert_eq!(report.rows.len(), 2);
    let first = &report.rows[0];
    assert_eq!(first.id, "cp_session_one");
    assert_eq!(first.agent.as_deref(), Some("Claude Code"));
    assert_eq!(first.created_at.as_deref(), Some("2026-11-08T10:15:00Z"));
    assert_eq!(first.commit, "b".repeat(40));
    assert_eq!(first.files, ["data.json", "new.txt", "outside/notes.md"]);
    assert_eq!(first.session_count, Some(2));
    let second = &report.rows[1];
    assert_eq!(second.id, "2026-12/session:a1b2");
    assert_eq!(second.commit, "d".repeat(40));
    assert_eq!(second.files, ["new.txt", "run.sh", "other/outside.rs"]);
    let paths: Vec<String> = snapshot
        .patch
        .files
        .iter()
        .map(diffz_core::patch::FileChange::display_path)
        .collect();
    let diff: std::collections::HashSet<&str> = paths.iter().map(String::as_str).collect();
    assert_eq!(
        report.files_outside_diff(&diff),
        ["other/outside.rs", "outside/notes.md"]
    );
    let annotations = report.file_annotations(&snapshot);
    assert_eq!(annotations.len(), 3);
    assert!(
        annotations
            .iter()
            .all(|a| a.title == CHECKPOINT_ANNOTATION_TITLE
                && a.severity == diffz_core::annotation::Severity::Note
                && a.source == "entire")
    );
    let debug = format!("{report:?}");
    for private in [
        "PRIVATE CHECKPOINT PROMPT",
        "PRIVATE CHECKPOINT SUMMARY",
        "PRIVATE CHECKPOINT TRANSCRIPT",
        "PRIVATE MESSAGE",
        "BODY TEXT MUST NOT APPEAR",
    ] {
        assert!(!debug.contains(private), "{private}");
    }
    let calls = request_log(&dir);
    let endpoints: Vec<_> = calls
        .iter()
        .filter_map(|call| call["args"][6].as_str())
        .collect();
    assert!(
        endpoints
            .iter()
            .any(|e| e == &"/api/v1/repos/01JBBBBBBBBBBBBBBBBBBBBBBB/checkpoint-status")
    );
    assert!(endpoints.iter().any(|e| {
        e.starts_with("/api/v1/git/repos/01JBBBBBBBBBBBBBBBBBBBBBBB/commits?")
            && e.contains("ref=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
            && e.contains("notRef=cccccccccccccccccccccccccccccccccccccccc")
    }));
    assert!(endpoints.iter().any(|e| e
        == &"/api/v1/repos/01JBBBBBBBBBBBBBBBBBBBBBBB/checkpoints?branch=feature%2Fwork&limit=50"));
    assert!(
        calls
            .iter()
            .filter(|c| c["args"][0] == "api")
            .all(|c| c["args"][5] == "GET")
    );
    assert!(
        calls
            .iter()
            .filter(|c| c["args"][6]
                .as_str()
                .is_some_and(|e| e.contains("/checkpoints")))
            .all(|c| c["api_origin"] == "https://aws-eu-west-1.api.entire.io")
    );
}

#[test]
#[cfg(unix)]
fn checkpoint_status_and_permission_404_are_inaccessible_while_other_failures_are_unavailable() {
    use diffz_core::review_details::CheckpointStatus;
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    for scenario in [
        "checkpoint-viewer-denied",
        "checkpoint-status-no-access",
        "checkpoints-lost-access",
        "checkpoint-status-denied",
        "checkpoint-status-permission-404",
        "checkpoints-denied",
        "checkpoints-permission-404",
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let report = reader
            .checkpoints(&target, Cancellation::default())
            .unwrap();
        assert_eq!(report.status, CheckpointStatus::Inaccessible, "{scenario}");
        if scenario == "checkpoint-viewer-denied" {
            assert!(calls_to(&dir, "/commits").is_empty());
            assert!(calls_to(&dir, "/checkpoints").is_empty());
        }
        assert!(report.rows.is_empty(), "{scenario}");
        assert!(!report.is_complete(), "{scenario}");
        assert_eq!(
            report.status_line().as_deref(),
            Some("Checkpoint storage is not accessible to you."),
            "{scenario}"
        );
        assert!(
            report
                .file_annotations(&capture(&reader, CHANGE).unwrap())
                .is_empty()
        );
    }
    for scenario in [
        "checkpoints-not-found",
        "checkpoints-500",
        "checkpoint-status-500",
        "checkpoints-malformed",
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let report = reader
            .checkpoints(&target, Cancellation::default())
            .unwrap();
        assert!(
            matches!(report.status, CheckpointStatus::Unavailable(_)),
            "{scenario}: {:?}",
            report.status
        );
        assert!(report.rows.is_empty(), "{scenario}");
        assert!(!report.is_complete(), "{scenario}");
        assert_eq!(
            report.status_line().as_deref(),
            Some("Checkpoints unavailable"),
            "{scenario}"
        );
    }
}

#[test]
#[cfg(unix)]
fn checkpoint_empty_capped_and_cancelled_reads_are_explicit() {
    use diffz_core::review_details::CheckpointStatus;
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    std::fs::write(dir.path().join("scenario"), "checkpoints-empty").unwrap();
    let empty = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(
        empty.status,
        CheckpointStatus::Available {
            capped_at: None,
            commits_capped_at: None,
        }
    );
    assert!(empty.rows.is_empty());
    assert_eq!(
        empty.status_line().as_deref(),
        Some(
            "Entire reports no checkpoints for these commits. This does not rule out unrecorded work."
        )
    );
    std::fs::write(dir.path().join("scenario"), "checkpoints-cap").unwrap();
    let capped = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(
        capped.status,
        CheckpointStatus::Available {
            capped_at: Some(50),
            commits_capped_at: None,
        }
    );
    assert_eq!(capped.rows.len(), 50);
    assert_eq!(capped.status_line().as_deref(), Some("Result capped at 50"));

    std::fs::write(dir.path().join("scenario"), "checkpoints-wait").unwrap();
    let cancel = Cancellation::default();
    let (worker_cancel, reader2, target2) = (cancel.clone(), reader.clone(), target.clone());
    let worker = std::thread::spawn(move || reader2.checkpoints(&target2, worker_cancel));
    wait_for(&dir.path().join("checkpoints-waiting"));
    let cancelled = std::time::Instant::now();
    cancel.cancel();
    let result = worker.join().unwrap();
    assert!(
        cancelled.elapsed() < std::time::Duration::from_secs(1),
        "cancellation did not stop the checkpoint read promptly"
    );
    assert!(
        result.unwrap_err().to_string().contains("cancelled"),
        "a cancelled checkpoint read must not look like an empty result"
    );
}

#[test]
#[cfg(unix)]
fn checkpoint_branch_scope_is_sent_only_when_the_change_exposes_a_valid_branch() {
    use diffz_core::review_details::CheckpointStatus;
    let (dir, reader) = fixture("normal");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let latest_checkpoints = |dir: &tempfile::TempDir| {
        request_log(dir)
            .into_iter()
            .filter_map(|call| call["args"][6].as_str().map(str::to_owned))
            .rfind(|endpoint| endpoint.contains("/checkpoints?"))
            .unwrap()
    };
    let report = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert!(report.is_complete());
    assert_eq!(
        latest_checkpoints(&dir),
        "/api/v1/repos/01JBBBBBBBBBBBBBBBBBBBBBBB/checkpoints?branch=feature%2Fwork&limit=50"
    );
    for (scenario, branch) in [
        ("source-branch", "branch=feature%2Fhead&"),
        ("missing-branch", ""),
        ("bad-branch", ""),
        ("merged", ""),
    ] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let report = reader
            .checkpoints(&target, Cancellation::default())
            .unwrap();
        assert!(matches!(report.status, CheckpointStatus::Available { .. }));
        let endpoint = latest_checkpoints(&dir);
        assert_eq!(
            endpoint,
            format!("/api/v1/repos/01JBBBBBBBBBBBBBBBBBBBBBBB/checkpoints?{branch}limit=50"),
            "{scenario}"
        );
        assert_eq!(report.rows.len(), 2, "{scenario}");
    }
}

#[test]
#[cfg(unix)]
fn checkpoint_commit_pagination_follows_tokens_rejects_loops_and_reports_caps() {
    use diffz_core::review_details::CheckpointStatus;
    let commit_requests = |dir: &tempfile::TempDir| {
        request_log(dir)
            .into_iter()
            .filter_map(|call| call["args"][6].as_str().map(str::to_owned))
            .filter(|endpoint| endpoint.contains("/commits?"))
            .collect::<Vec<_>>()
    };

    // Multi-page token following includes both commits linked to checkpoints.
    let (dir, reader) = fixture("commits-multi-page");
    let target = capture(&reader, CHANGE).unwrap().remote.unwrap();
    let report = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(
        report.status,
        CheckpointStatus::Available {
            capped_at: None,
            commits_capped_at: None,
        }
    );
    assert_eq!(report.rows.len(), 2);
    let requests = commit_requests(&dir);
    assert_eq!(requests.len(), 2);
    assert!(!requests[0].contains("pageToken="));
    assert!(requests[1].contains("pageToken=page-2"));

    // A repeated cursor fails safely instead of looping.
    std::fs::write(dir.path().join("calls.jsonl"), "").unwrap();
    std::fs::write(dir.path().join("scenario"), "commits-loop").unwrap();
    let looped = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert!(matches!(
        &looped.status,
        CheckpointStatus::Unavailable(reason) if reason.contains("cursor")
    ));
    assert!(!looped.is_complete());
    assert_eq!(
        commit_requests(&dir).len(),
        2,
        "loop stopped after one repeat"
    );

    // Hitting the page limit while a next token remains is a commit cap.
    std::fs::write(dir.path().join("calls.jsonl"), "").unwrap();
    std::fs::write(dir.path().join("scenario"), "commits-pages").unwrap();
    let pages = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(
        pages.status,
        CheckpointStatus::Available {
            capped_at: None,
            commits_capped_at: Some(10),
        }
    );
    assert_eq!(commit_requests(&dir).len(), 10, "stopped at MAX_PAGES");

    // Exactly 250 commits with no next token is complete, not capped.
    std::fs::write(dir.path().join("calls.jsonl"), "").unwrap();
    std::fs::write(dir.path().join("scenario"), "commits-250").unwrap();
    let exact = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(
        exact.status,
        CheckpointStatus::Available {
            capped_at: None,
            commits_capped_at: None,
        }
    );
    assert_eq!(exact.rows.len(), 1);
    assert_eq!(exact.status_line(), None);

    // 250 commits plus a next token, or more than 250 on one page, are capped.
    for scenario in ["commits-250-next", "commits-over-250"] {
        std::fs::write(dir.path().join("scenario"), scenario).unwrap();
        let capped = reader
            .checkpoints(&target, Cancellation::default())
            .unwrap();
        assert_eq!(
            capped.status,
            CheckpointStatus::Available {
                capped_at: None,
                commits_capped_at: Some(250),
            },
            "{scenario}"
        );
        assert_eq!(
            capped.status_line().as_deref(),
            Some("Commit range capped at 250"),
            "{scenario}"
        );
    }

    // Both caps remain distinct in the status and its line.
    std::fs::write(dir.path().join("scenario"), "checkpoints-cap-with-commits").unwrap();
    let both = reader
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(
        both.status,
        CheckpointStatus::Available {
            capped_at: Some(50),
            commits_capped_at: Some(250),
        }
    );
    assert_eq!(
        both.status_line().as_deref(),
        Some("Result capped at 50; Commit range capped at 250")
    );
}

#[test]
#[cfg(unix)]
fn checkpoint_service_is_lazy_nonpersisting_and_respects_cancellation() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::{OpenRequest, WorkbenchServices};
    use std::sync::Arc;
    let (dir, reader) = fixture("normal");
    let mut services = Services::new(&dir.path().join("service-state"), false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    let opened = services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address: CHANGE.into(),
            },
            Cancellation::default(),
        )
        .unwrap();
    let target = opened.snapshot.remote.clone().unwrap();
    let before = serde_json::to_string(&opened.snapshot).unwrap();
    let report = services
        .checkpoints(&target, Cancellation::default())
        .unwrap();
    assert_eq!(report.rows.len(), 2);
    let resumed = services
        .open(
            OpenRequest::Resume(opened.snapshot.id.clone()),
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(serde_json::to_string(&resumed.snapshot).unwrap(), before);
    let state = dir.path().join("service-state");
    for entry in std::fs::read_dir(&state).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for private in [
                "PRIVATE CHECKPOINT PROMPT",
                "PRIVATE CHECKPOINT SUMMARY",
                "PRIVATE CHECKPOINT TRANSCRIPT",
                "cp_session_one",
            ] {
                assert!(
                    !text.contains(private),
                    "{private} was persisted in {path:?}"
                );
            }
        }
    }
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(services.checkpoints(&target, cancelled).is_err());
    std::fs::write(dir.path().join("scenario"), "moving").unwrap();
    assert!(
        services
            .checkpoints(&target, Cancellation::default())
            .is_err()
    );
}
