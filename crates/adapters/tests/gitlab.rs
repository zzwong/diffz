use diffz_adapters::{
    gitlab::{GitlabPosition, GitlabReader, GitlabRules, GitlabWriter, MrAddress},
    outbox::Outbox,
    store::Store,
};
use diffz_core::{domain::*, provider::Cancellation, review::*};
use std::sync::Arc;
#[cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;
fn position(p: &PreparedReview) -> GitlabPosition {
    serde_json::from_str(p.comments[0].position.as_ref().unwrap().get()).unwrap()
}
#[test]
fn nested_projects_and_strict_addresses() {
    let a = MrAddress::parse("https://git.example.com/group/sub/project/-/merge_requests/12/diffs")
        .unwrap();
    assert_eq!(a.project, "group/sub/project");
    assert_eq!(a.number, 12);
    assert!(MrAddress::parse("group/sub/project!2").is_ok());
    for s in [
        "2",
        "group/project!0",
        "http://gitlab.com/a/b/-/merge_requests/1",
        "https://me:pw@gitlab.com/a/b/-/merge_requests/1",
        "https://gitlab.com/a/../b/-/merge_requests/1",
        "a/b!1?x",
        "https://gitlab.com/a/b/-/merge_requests/1?x",
    ] {
        assert!(MrAddress::parse(s).is_err(), "{s}");
    }
}
#[cfg(unix)]
fn reader(dir: &std::path::Path) -> Arc<GitlabReader> {
    let path = dir.join("fake-glab");
    fake_cli::write_executable(&path, include_str!("support/fake_glab.py"));
    Arc::new(GitlabReader::new(path))
}
#[test]
#[cfg(unix)]
fn failed_glab_run_reports_its_stderr() {
    let temp = tempfile::tempdir().unwrap();
    let glab = temp.path().join("glab");
    fake_cli::write_executable(
        &glab,
        "#!/bin/sh\necho 'glab: 401 Unauthorized' >&2\nexit 1\n",
    );
    let err = GitlabReader::new(glab)
        .snapshot(
            &MrAddress::parse("team/repo!7").unwrap(),
            Cancellation::default(),
        )
        .err()
        .unwrap()
        .to_string();
    assert_eq!(
        err,
        "glab exited before a full HTTP response arrived (exit 1). glab reported: glab: 401 Unauthorized. Verify that glab auth status covers this host."
    );
}

#[cfg(unix)]
fn snapshot_with(responses: serde_json::Value) -> Snapshot {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("responses.json"), responses.to_string()).unwrap();
    let snapshot = reader(temp.path())
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    assert!(snapshot.verify_identity());
    snapshot
}

#[test]
#[cfg(unix)]
fn review_started_and_unknown_states_do_not_override_the_approval_read() {
    use diffz_core::review_details::ReviewDecision;
    use serde_json::json;

    for state in ["review_started", "unknown"] {
        for approved in [true, false] {
            let overview = snapshot_with(json!({
                "approvals":[200, {"approved":approved, "approvals_left":0,
                    "approved_by":[{"user":{"username":"sam"}}]}],
                "reviewers":[200, [{"state":state}]]
            }))
            .overview;
            assert_eq!(
                overview.decision,
                approved.then_some(ReviewDecision::Approved)
            );
            assert!(overview.notices.is_empty());
        }
    }
}

#[test]
#[cfg(unix)]
fn community_edition_approval_needs_the_flag_and_a_vote_but_no_remaining_count() {
    use diffz_core::review_details::ReviewDecision;
    use serde_json::json;

    let vote = json!([{"user":{"username":"sam"}}]);
    for (approved, votes, decision) in [
        (true, vote.clone(), Some(ReviewDecision::Approved)),
        (false, vote, None),
        (true, json!([]), None),
        (false, json!([]), None),
    ] {
        let overview = snapshot_with(json!({
            "approvals":[200, {"approved":approved, "approved_by":votes}]
        }))
        .overview;
        assert_eq!(overview.decision, decision);
        assert!(overview.notices.is_empty());
    }
}

#[test]
#[cfg(unix)]
fn an_individual_vote_or_incomplete_reviewer_data_cannot_confirm_approval() {
    use diffz_core::review_details::{ReviewDecision, ReviewNotice};
    use serde_json::json;

    let vote = json!([{"user":{"username":"sam"}}]);
    let partial = json!({"approved":false,"approvals_left":1,"approved_by":vote});
    let confirmed = json!({"approved":true,"approvals_left":0,"approved_by":vote});
    for approvals in [&partial, &confirmed] {
        let snapshot = snapshot_with(json!({"approvals":[200, approvals], "reviewers":[503, {}]}));
        assert_eq!(snapshot.overview.decision, None);
        assert_eq!(
            snapshot.overview.notices,
            [ReviewNotice::Error(
                "Reviewer states unavailable: GitLab list returned HTTP 503.".into()
            )]
        );
    }
    for approvals in [
        partial,
        json!({"approved_by":vote}),
        json!({"approved":true,"approvals_left":1,"approved_by":vote}),
        json!({"approved":true,"approvals_left":0,"approved_by":[]}),
        json!({"approved":true,"approvals_left":0,"approved_by":[{}]}),
    ] {
        let snapshot = snapshot_with(json!({"approvals":[200, approvals]}));
        assert_eq!(snapshot.overview.decision, None);
    }
    let snapshot = snapshot_with(json!({"approvals":[200, confirmed]}));
    assert_eq!(snapshot.overview.decision, Some(ReviewDecision::Approved));
    assert!(snapshot.overview.notices.is_empty());

    for reviewers in [
        json!([{}]),
        json!([{"state":null}]),
        json!([{"state":1}]),
        json!([{"state":""}]),
        json!([{"state":"review_started"}, {"state":" "}]),
    ] {
        let snapshot =
            snapshot_with(json!({"approvals":[200, confirmed], "reviewers":[200, reviewers]}));
        assert_eq!(snapshot.overview.decision, None);
        assert_eq!(
            snapshot.overview.notices,
            [ReviewNotice::Error(
                "Some GitLab reviewer states could not be read.".into()
            )]
        );
    }
}

#[test]
#[cfg(unix)]
fn requested_changes_wins_without_hiding_source_errors() {
    use diffz_core::review_details::{ReviewDecision, ReviewNotice};
    use serde_json::json;

    let vote = json!([{"user":{"username":"sam"}}]);
    let requested = json!({"state":"requested_changes"});
    for approvals in [
        json!({"approved":true,"approvals_left":0,"approved_by":vote}),
        json!({"approved":true,"approved_by":vote}),
    ] {
        let overview = snapshot_with(json!({
            "approvals":[200, approvals],
            "reviewers":[200, [{"state":"review_started"}, requested, {"state":"unknown"}]]
        }))
        .overview;
        assert_eq!(overview.decision, Some(ReviewDecision::ChangesRequested));
        assert!(overview.notices.is_empty());
    }

    let overview = snapshot_with(json!({
        "approvals":[503, {}], "reviewers":[200, [{}, requested]]
    }))
    .overview;
    assert_eq!(overview.decision, Some(ReviewDecision::ChangesRequested));
    assert_eq!(
        overview.notices,
        [
            ReviewNotice::Error("Approvals unavailable: GitLab read returned HTTP 503.".into()),
            ReviewNotice::Error("Some GitLab reviewer states could not be read.".into()),
        ]
    );
}

#[test]
#[cfg(unix)]
fn malformed_approvals_keep_the_checks_and_report_a_bounded_error() {
    use diffz_core::review_details::ReviewNotice;
    use serde_json::json;

    let vote = json!([{"user":{"username":"sam"}}]);
    for approvals in [
        json!([]),
        json!({"approved_by":[]}),
        json!({"approved":null,"approved_by":vote}),
        json!({"approved":true}),
        json!({"approved":true,"approved_by":null}),
        json!({"approved":true,"approved_by":{}}),
        json!({"approved":true,"approved_by":[vote[0], {"user":{"username":" "}}]}),
        json!({"approved":true,"approved_by":vote,"approvals_left":null}),
        json!({"approved":true,"approved_by":vote,"approvals_left":"0"}),
        json!({"approved":"false","approvals_left":1,"approved_by":[]}),
        json!({"approved":false,"approvals_left":null,"approved_by":[]}),
        json!({"approved":true,"approvals_left":0,"approved_by":[{"private":"x".repeat(1024)}]}),
    ] {
        let snapshot = snapshot_with(json!({"approvals":[200, approvals]}));
        assert_eq!(snapshot.overview.decision, None);
        assert_eq!(snapshot.overview.checks.len(), 2);
        assert_eq!(
            snapshot.overview.notices,
            [ReviewNotice::Error(
                "GitLab approvals could not be read.".into()
            )]
        );
    }
    for approved in [false, true] {
        let snapshot = snapshot_with(json!({"approvals":[200, {
            "approved":approved,"approvals_left":0,"approved_by":[]
        }]}));
        assert_eq!(snapshot.overview.decision, None);
        assert!(snapshot.overview.notices.is_empty());
    }
}

#[test]
#[cfg(unix)]
fn malformed_lists_never_copy_the_response_into_saved_notices() {
    use diffz_core::review_details::{CheckCollection, ReviewNotice};
    use serde_json::json;

    for (resource, label, checks) in [
        ("reviewers", "Reviewer states", 2),
        ("pipelines", "Pipelines", 0),
        ("jobs", "Pipeline jobs", 1),
    ] {
        let snapshot = snapshot_with(json!({resource:[200, "private".repeat(1024)]}));
        let overview = snapshot.overview;
        assert_eq!(overview.checks.len(), checks);
        assert_eq!(
            overview.check_collection,
            Some(if resource == "reviewers" {
                CheckCollection::Complete
            } else {
                CheckCollection::Incomplete
            })
        );
        let saved = serde_json::to_string(&overview.notices).unwrap();
        assert!(!saved.contains("private") && saved.len() < 100);
        assert_eq!(
            overview.notices,
            [ReviewNotice::Error(format!("{label} could not be read."))]
        );
    }
}

#[test]
#[cfg(unix)]
fn pipeline_matching_ignores_hex_case_without_changing_the_saved_head() {
    use diffz_core::review_details::CheckCollection;
    use serde_json::json;

    let head = "B".repeat(40);
    let snapshot = snapshot_with(json!({
        "7": [200, {"project_id":9, "iid":7, "state":"opened", "title":"Build",
            "diff_refs":{"start_sha":"a".repeat(40), "base_sha":"a".repeat(40), "head_sha":head}}],
        "pipelines": [200, [
            {"id":4,"sha":"C".repeat(40),"status":"running"},
            {"id":5,"sha":head,"status":"running"}
        ]]
    }));
    assert_eq!(snapshot.remote.unwrap().head, head);
    let overview = snapshot.overview;
    assert_eq!(overview.check_collection, Some(CheckCollection::Complete));
    assert!(overview.notices.is_empty());
    assert_eq!(
        overview
            .checks
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["Pipeline #5", "Test"]
    );
}

#[test]
#[cfg(unix)]
fn resumed_threads_keep_comparison_proof_alongside_partial_checks() {
    use diffz_core::review_details::{CheckCollection, ReviewNotice, ThreadIndex, ThreadLocation};
    use serde_json::json;

    let discussion = |id: u64, base: &str| {
        json!({"id":id.to_string(), "notes":[{"id":id, "body":"Keep", "position":{
            "position_type":"text", "old_path":"a.rs", "new_path":"a.rs", "new_line":2,
            "base_sha":base.repeat(40), "start_sha":"A".repeat(40), "head_sha":"B".repeat(40)
        }}]})
    };
    let snapshot = snapshot_with(json!({
        "discussions":[200,[discussion(1, "A"), discussion(2, "c")]],
        "pipelines":[200,[null, {"id":5,"sha":"B".repeat(40),"status":"running"}]]
    }));
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(&temp.path().join("db")).unwrap();
    store.put_snapshot(&snapshot).unwrap();
    let saved = store.snapshot(&snapshot.id).unwrap();
    assert_eq!(
        saved.overview.check_collection,
        Some(CheckCollection::Incomplete)
    );
    assert_eq!(saved.overview.checks.len(), 2);
    assert!(matches!(
        saved.overview.notices.as_slice(),
        [ReviewNotice::Error(_)]
    ));
    let threads = ThreadIndex::new(&saved);
    assert_eq!(threads.groups().len(), 2);
    let ThreadLocation::Line(point) = threads.location(1) else {
        panic!("upper-case comparison refs should match");
    };
    assert_eq!(threads.location(2), ThreadLocation::Outdated);
    assert_eq!(threads.roots_at(&saved, &point), [1]);
    assert_eq!(threads.counts()["a.rs"], 2);
}

#[test]
#[cfg(unix)]
fn malformed_pipelines_are_not_an_empty_read_or_another_revision() {
    use diffz_core::review_details::{CheckCollection, ReviewNotice};
    use serde_json::json;

    let other = json!({"id":4,"sha":"a".repeat(40),"status":"running"});
    let valid = snapshot_with(json!({"pipelines":[200,[other]]})).overview;
    assert_eq!(valid.check_collection, Some(CheckCollection::Complete));
    assert!(valid.checks.is_empty() && valid.notices.is_empty());

    let head = "b".repeat(40);
    for rows in [
        json!([{"id":5,"status":"success"}]),
        json!([other, null, {"id":6,"sha":"private","status":"success"},
            {"id":0,"sha":head,"status":"success"}, {"sha":head,"status":"success"},
            {"id":7,"sha":head,"status":" "}, {"id":8,"sha":head}]),
    ] {
        let bad = snapshot_with(json!({"pipelines":[200,rows]})).overview;
        assert_eq!(bad.check_collection, Some(CheckCollection::Incomplete));
        assert!(bad.checks.is_empty());
        assert_eq!(
            bad.notices,
            [ReviewNotice::Error(
                "Some pipelines could not be read.".into()
            )]
        );
    }
}

#[test]
#[cfg(unix)]
fn malformed_check_rows_keep_valid_siblings_and_report_each_resource_once() {
    use diffz_core::review_details::{CheckCollection, ReviewNotice};
    use serde_json::json;

    let head = "b".repeat(40);
    let overview = snapshot_with(json!({
        "pipelines":[200,[null, {"id":5,"sha":head,"status":"running"},
            {"id":7,"sha":head,"status":"pending"}]],
        "jobs":[200,[null, {"id":0,"name":"Test","status":"running"},
            {"id":6,"name":"Test","status":"success"}, {"id":8,"status":"success"},
            {"id":9,"name":" " ,"status":"running"}, {"id":10,"name":"Build"},
            {"id":"private","name":"Build","status":"running"}]]
    }))
    .overview;
    assert_eq!(overview.check_collection, Some(CheckCollection::Incomplete));
    assert_eq!(
        overview
            .checks
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["Pipeline #5", "Test", "Pipeline #7", "Test"]
    );
    assert_eq!(
        overview.notices,
        [
            ReviewNotice::Error("Some pipelines could not be read.".into()),
            ReviewNotice::Error("Some pipeline jobs could not be read.".into()),
        ]
    );
}

#[test]
#[cfg(unix)]
fn gitlab_http_notices_end_in_periods_and_omit_response_bodies() {
    use diffz_core::review_details::ReviewNotice;
    let snapshot = snapshot_with(serde_json::json!({
        "approvals":[503, {"message":"private"}], "jobs":[503, {"message":"private"}]
    }));
    assert_eq!(snapshot.overview.decision, None);
    assert_eq!(snapshot.overview.checks.len(), 1);
    assert_eq!(
        snapshot.overview.notices,
        [
            ReviewNotice::Error("Approvals unavailable: GitLab read returned HTTP 503.".into()),
            ReviewNotice::Error("Pipeline jobs unavailable: GitLab list returned HTTP 503.".into()),
        ]
    );
}

#[test]
#[cfg(unix)]
fn an_empty_pipeline_list_is_distinct_from_a_failed_read() {
    use diffz_core::review_details::{CheckCollection, ReviewNotice};
    use serde_json::json;

    let empty = snapshot_with(json!({"pipelines":[200, []], "reviewers":[503, {}]}));
    let failed = snapshot_with(json!({"pipelines":[503, {}]}));
    assert_eq!(empty.id, failed.id);
    for (snapshot, collection, resource) in [
        (empty, CheckCollection::Complete, "Reviewer states"),
        (failed, CheckCollection::Incomplete, "Pipelines"),
    ] {
        assert!(snapshot.overview.checks.is_empty());
        assert_eq!(snapshot.overview.check_collection, Some(collection));
        assert_eq!(
            snapshot.overview.notices,
            [ReviewNotice::Error(format!(
                "{resource} unavailable: GitLab list returned HTTP 503."
            ))]
        );
    }
}

#[test]
#[cfg(unix)]
fn failed_pipeline_reads_preserve_the_review_and_identify_the_missing_checks() {
    use diffz_core::review_details::ReviewNotice;
    for (resource, label, checks) in [("pipelines", "Pipelines", 0), ("jobs", "Pipeline jobs", 1)] {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join(format!("fail-{resource}")), "").unwrap();
        let snapshot = reader(temp.path())
            .snapshot(
                &MrAddress::parse("team/sub/repo!7").unwrap(),
                Cancellation::default(),
            )
            .unwrap();
        assert!(snapshot.verify_identity());
        assert_eq!(snapshot.overview.checks.len(), checks);
        assert_eq!(
            snapshot.overview.notices,
            [ReviewNotice::Error(format!(
                "{label} unavailable: glab exited before a full HTTP response arrived (exit 1). glab reported: Could not read {resource}. Verify that glab auth status covers this host."
            ))]
        );
    }
}
#[test]
#[cfg(unix)]
fn gitlab_read_publish_and_history_are_local_mocked() {
    let temp = tempfile::tempdir().unwrap();
    let r = reader(temp.path());
    let a = MrAddress::parse("team/sub/repo!7").unwrap();
    let s = r.snapshot(&a, Cancellation::default()).unwrap();
    assert_eq!(s.remote.as_ref().unwrap().provider, ProviderId::GITLAB);
    assert_eq!(s.comments.len(), 2);
    assert_eq!(s.overview.checks.len(), 2);
    assert_eq!(s.overview.conversation.len(), 1);
    assert_eq!(s.overview.author.as_deref(), Some("mr-author"));
    assert_eq!(s.overview.decision, None);
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&s).unwrap();
    let mut d = Draft {
        id: DraftId("d".into()),
        snapshot: s.id.clone(),
        file: s.patch.files[0].id.clone(),
        side: Side::Left,
        start_line: 1,
        line: 1,
        file_level: false,
        body: "Please keep this context.".into(),
        version: 1,
        saved_version: 0,
        published: false,
    };
    d.saved_version = store.save_draft(d.clone()).unwrap();
    let p = PreparedReview::prepare(
        &GitlabRules,
        OperationId("op".into()),
        &s,
        vec![d],
        Verdict::Comment,
        "Looks good with this note.".into(),
    )
    .unwrap();
    assert_eq!(position(&p).old_line, Some(1));
    assert_eq!(position(&p).new_line, Some(1));
    store.insert_prepared(&p, &GitlabRules).unwrap();
    let o = Outbox::new(
        store.clone(),
        Arc::new(GitlabRules),
        Arc::new(GitlabWriter::new(r)),
    );
    let published = o.publish(p.clone()).unwrap();
    assert_eq!(published.state, OutboxState::Confirmed);
    // The summary note is 200. The inline discussion's note is 100.
    assert_eq!(published.remote_id.as_deref(), Some("200"));
    assert!(o.publish(p).is_err());
    store.hide_recent(Some(&s.id)).unwrap();
    assert!(store.recent().unwrap().is_empty());
    assert_eq!(store.drafts(&s.id).unwrap().len(), 1);
    store.opened(&s.id).unwrap();
    assert_eq!(store.recent().unwrap().len(), 1);
    store.hide_recent(None).unwrap();
    drop(o);
    drop(store);
    let store = Store::open(&temp.path().join("db")).unwrap();
    assert!(store.recent().unwrap().is_empty());
    assert!(store.snapshot(&s.id).unwrap().verify_identity());
}

#[test]
#[cfg(unix)]
fn web_threads_check_both_gitlab_endpoints_and_open_only_the_mixed_end() {
    use diffz_core::review_details::{ThreadIndex, ThreadLocation};
    use serde_json::{Value, json};
    let hash = "0973b0b779533bb9fb584987e16ebcddbfe706f1"; // a.rs
    let context = json!({"type":null,"old_line":3,"new_line":5,"line_code":format!("{hash}_3_5")});
    let old = json!({"type":"old","old_line":2,"new_line":null,"line_code":format!("{hash}_2_2")});
    let new = json!({"type":"new","old_line":null,"new_line":4,"line_code":format!("{hash}_3_4")});
    let position = |start: &Value, end: &Value| {
        json!({
            "position_type":"text","old_path":"a.rs","new_path":"a.rs",
            "base_sha":"a".repeat(40),"start_sha":"a".repeat(40),"head_sha":"b".repeat(40),
            "old_line":end["old_line"],"new_line":end["new_line"],"line_range":{"start":start,"end":end}
        })
    };
    let mixed = position(&old, &new);
    let single = position(&context, &context);
    let mut cases = vec![
        single.clone(),
        position(&old, &old),
        position(&new, &new),
        mixed.clone(),
    ];
    let mut missing = single.clone();
    missing["line_range"]["end"]
        .as_object_mut()
        .unwrap()
        .remove("type");
    cases.push(missing);
    for (base, key, value) in [
        (&single, "/line_range/start/type", json!("unknown")),
        (&single, "/line_range/end/type", json!("unknown")),
        (&single, "/line_range/start/old_line", json!(null)),
        (&single, "/line_range/end/old_line", json!(null)),
        (
            &single,
            "/line_range/end/line_code",
            json!(format!("{hash}_4_5")),
        ),
        (
            &single,
            "/line_range/start/line_code",
            json!(format!("{hash}_3_4")),
        ),
        (&single, "/old_line", json!(2)),
        (&mixed, "/line_range/start", json!(null)),
        (&mixed, "/line_range/start/old_line", json!(null)),
        (&mixed, "/line_range/start/old_line", json!(99)),
        (
            &mixed,
            "/line_range/start/line_code",
            json!(format!("{hash}_1_2")),
        ),
        (
            &mixed,
            "/line_range/end/line_code",
            json!(format!("{hash}_3_3")),
        ),
        (
            &mixed,
            "/line_range/end/line_code",
            json!(format!("{hash}_x_4")),
        ),
        (
            &mixed,
            "/line_range/start/line_code",
            json!(format!("{}_2_2", "f".repeat(40))),
        ),
        (&mixed, "/line_range/start/new_line", json!(2)),
        (&mixed, "/line_range/end/old_line", json!(2)),
        (&mixed, "/old_path", json!("other.rs")),
        (&mixed, "/old_path", json!(null)),
        (&mixed, "/base_sha", json!("d".repeat(40))),
        (&mixed, "/start_sha", json!("d".repeat(40))),
        (&mixed, "/head_sha", json!("d".repeat(40))),
    ] {
        let mut bad = base.clone();
        *bad.pointer_mut(key).unwrap() = value;
        cases.push(bad);
    }
    let discussions: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(i, pos)| json!({"notes":[{"id":i+1,"body":"Keep","position":pos}]}))
        .collect();
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,5 @@\n first\n-old\n+one\n+two\n+new\n last\n";
    let snapshot = snapshot_with(json!({"raw_diffs":[200,diff],"discussions":[200,discussions]}));
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    store.put_snapshot(&snapshot).unwrap();
    for review in [&snapshot, &store.snapshot(&snapshot.id).unwrap()] {
        let index = ThreadIndex::new(review);
        let file = review.patch.files[0].id.clone();
        assert_eq!(
            index.markers(&file),
            [(Side::Right, 5), (Side::Left, 2), (Side::Right, 4)].into()
        );
        for (id, side, line) in [
            (1, Side::Right, 5),
            (2, Side::Left, 2),
            (3, Side::Right, 4),
            (4, Side::Right, 4),
        ] {
            let point = SourcePoint {
                snapshot: review.id.clone(),
                file: file.clone(),
                side,
                line,
                byte_column: 0,
            };
            assert_eq!(index.location(id), ThreadLocation::Line(point.clone()));
            assert!(index.roots_at(review, &point).contains(&id));
            if id == 4 {
                assert_eq!(index.roots_at(review, &point), [3, 4]);
                for n in [2, 3] {
                    assert!(
                        index
                            .roots_at(
                                review,
                                &SourcePoint {
                                    line: n,
                                    ..point.clone()
                                }
                            )
                            .is_empty()
                    );
                }
            }
        }
        for id in 5..=cases.len() as u64 {
            assert_eq!(index.location(id), ThreadLocation::Outdated, "case {id}");
        }
    }
}

#[cfg(unix)]
mod current_listing {
    use super::*;
    use diffz_core::review_details::{ThreadIndex, ThreadLocation};
    use serde_json::{Value, json};

    const HUNK: &str =
        "@@ -1,4 +1,5 @@\n fn total() -> u32 {\n-    0\n+    audit();\n+    tax()\n }\n \n";
    const HEADER: &str = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n";

    fn note(id: u64, old: &str, start: Value, end: Value) -> Value {
        json!({"notes":[{"id":id,"body":"Keep","position":{
            "position_type":"text","old_path":old,"new_path":"a.rs",
            "base_sha":"a".repeat(40),"start_sha":"a".repeat(40),"head_sha":"b".repeat(40),
            "old_line":end["old_line"],"new_line":end["new_line"],"line_range":{"start":start,"end":end}
        }}]})
    }

    fn check(raw: &str, listing: Value, discussions: Value, cases: &[(u64, Side, u32, bool)]) {
        let review = snapshot_with(json!({"raw_diffs":[200,raw],"diffs":[200,[listing]],
            "discussions":[200,discussions]}));
        let temp = tempfile::tempdir().unwrap();
        Store::open(temp.path())
            .unwrap()
            .put_snapshot(&review)
            .unwrap();
        let saved = Store::open(temp.path())
            .unwrap()
            .snapshot(&review.id)
            .unwrap();
        for snapshot in [&review, &saved] {
            let index = ThreadIndex::new(snapshot);
            let file = &snapshot.patch.files[0].id;
            for &(id, side, line, valid) in cases {
                let point = SourcePoint {
                    snapshot: snapshot.id.clone(),
                    file: file.clone(),
                    side,
                    line,
                    byte_column: 0,
                };
                let expected = if valid {
                    ThreadLocation::Line(point.clone())
                } else {
                    ThreadLocation::Outdated
                };
                assert_eq!(index.location(id), expected, "thread {id}: {listing}");
                let roots = index.roots_at(snapshot, &point);
                assert_eq!(roots.contains(&id), valid);
                // Only the full right-side range can also cover the mixed end.
                if side == Side::Right && line == 3 && !valid {
                    if cases.contains(&(14, Side::Right, 5, true)) {
                        assert_eq!(roots, [14]);
                    } else {
                        assert!(roots.is_empty());
                    }
                }
            }
            assert_eq!(
                index.markers(file),
                cases.iter().filter(|c| c.3).map(|c| (c.1, c.2)).collect()
            );
            assert!(snapshot.comments.iter().all(|c| c.body == "Keep"));
        }
    }

    fn rows(listed: Value, placed: &[u64]) {
        let hash = "0973b0b779533bb9fb584987e16ebcddbfe706f1";
        let old = json!({"type":"old","old_line":2,"line_code":format!("{hash}_2_2")});
        let new = json!({"type":"new","new_line":3,"line_code":format!("{hash}_3_3")});
        let both = json!({"type":null,"old_line":3,"new_line":4,"line_code":format!("{hash}_3_4")});
        let range = |id, side: &str, line| {
            let end = |n| json!({"type":side, (format!("{side}_line")):n});
            note(id, "a.rs", end(1), end(line))
        };
        check(
            &format!("{HEADER}{HUNK}"),
            json!({"old_path":"a.rs","new_path":"a.rs","new_file":false,
            "deleted_file":false,"renamed_file":false,"diff":listed}),
            json!([
                note(11, "a.rs", old, new),
                note(12, "a.rs", both.clone(), both),
                range(13, "old", 4),
                range(14, "new", 5)
            ]),
            &[
                (11, Side::Right, 3, placed.contains(&11)),
                (12, Side::Right, 4, placed.contains(&12)),
                (13, Side::Left, 4, placed.contains(&13)),
                (14, Side::Right, 5, placed.contains(&14)),
            ],
        );
    }

    #[test]
    fn explicit_eof_limits_the_removed_start_of_a_mixed_range_after_resume() {
        let hash = "0973b0b779533bb9fb584987e16ebcddbfe706f1";
        let start = json!({"type":"old","old_line":3,"line_code":format!("{hash}_3_2")});
        let end = json!({"type":"new","new_line":2,"line_code":format!("{hash}_4_2")});
        let first =
            json!({"type":null,"old_line":1,"new_line":1,"line_code":format!("{hash}_1_1")});
        let discussions = json!([
            note(11, "a.rs", start, end),
            note(12, "a.rs", first.clone(), first)
        ]);
        let raw = "@@ -1,3 +1,2 @@\n fn init() {}\n-fn audit() {}\n-fn tax() {}\n+fn total() { price(); }\n";
        let short = "@@ -1,2 +1,2 @@\n fn init() {}\n-fn audit() {}\n\\ No newline at end of file\n+fn total() { price(); }\n";
        let marked = raw.replace("+fn", "\\ No newline at end of file\n+fn");
        for (diff, listed, valid) in [
            (raw, short, false),
            (
                raw,
                &short.replace("\\ No newline at end of file\n", ""),
                true,
            ),
            (&marked, &marked, true),
            (&marked, raw, true),
            (&marked, "@@ -8 +7 @@\n-old\n+new", false),
        ] {
            check(
                &format!("{HEADER}{diff}"),
                json!({"old_path":"a.rs","new_path":"a.rs","diff":listed}),
                discussions.clone(),
                &[(11, Side::Right, 2, valid), (12, Side::Right, 1, true)],
            );
        }
    }

    #[test]
    fn explicit_eof_checks_the_mixed_end_and_both_context_coordinates() {
        let eof = "\\ No newline at end of file";
        rows(
            json!(format!("@@ -2 +2 @@\n-    0\n+    audit();\n{eof}")),
            &[],
        );
        rows(json!(format!("@@ -3 +4 @@\n }}\n{eof}")), &[11]);
        rows(json!(format!("{HUNK}{eof}")), &[11, 12, 13, 14]);
        rows(
            json!(format!("@@ -3,2 +4,2 @@\n }}\n{eof}")),
            &[11, 12, 13, 14],
        );
    }

    #[test]
    fn mixed_end_conflict_leaves_independent_context_placed() {
        rows(json!(HUNK.replace("tax()", "price()")), &[12, 13]);
    }

    #[test]
    fn mixed_start_and_same_side_interiors_are_checked() {
        rows(json!(HUNK.replace("-    0", "-    1")), &[12, 14]);
        rows(json!(HUNK.replace("audit();", "log();")), &[11, 12, 13]);
        rows(json!(HUNK.replace("\n \n", "\n value\n")), &[11, 12]);
    }

    #[test]
    fn context_requires_matching_kind_and_both_coordinates() {
        for patch in ["@@ -3 +4 @@\n-}\n+}", "@@ -3 +9 @@\n }", "@@ -9 +4 @@\n }"] {
            rows(json!(patch), &[11]);
        }
        rows(json!("@@ -2 +3 @@\n     tax()"), &[12]);
    }

    #[test]
    fn different_context_or_missing_evidence_is_not_a_conflict() {
        for diff in [
            json!(HUNK),
            json!("@@ -2 +2,2 @@\n-    0\n+    audit();\n+    tax()"),
            Value::Null,
            json!(""),
            json!("@@ -2 +2,2 @@\n-unfinished"),
            json!("@@ -12 +12 @@\n-x\n+y"),
        ] {
            rows(diff, &[11, 12, 13, 14]);
        }
    }

    #[test]
    fn known_paths_change_flags_and_empty_blobs_constrain_positions_without_listing_text() {
        let old = json!({"type":"old","old_line":2});
        let new = json!({"type":"new","new_line":3});
        let raw = format!("{HEADER}{HUNK}");
        for entry in [
            json!({"new_path":"a.rs","new_file":true}),
            json!({"new_path":"a.rs","deleted_file":true}),
            json!({"new_path":"a.rs","renamed_file":true}),
            json!({"old_path":"a.rs","new_path":"else.rs"}),
        ] {
            check(
                &raw,
                entry,
                json!([note(11, "a.rs", old.clone(), new.clone())]),
                &[(11, Side::Right, 3, false)],
            );
        }
        for verb in ["rename", "copy"] {
            let raw = format!(
                "diff --git a/b.rs b/a.rs\n{verb} from b.rs\n{verb} to a.rs\n--- a/b.rs\n+++ b/a.rs\n{HUNK}"
            );
            for (source, renamed, valid) in [
                ("b.rs", verb == "rename", true),
                ("other.rs", verb == "rename", false),
                ("b.rs", verb != "rename", false),
            ] {
                let entry = json!({"old_path":source,"new_path":"a.rs","renamed_file":renamed});
                check(
                    &raw,
                    entry,
                    json!([
                        note(11, "b.rs", old.clone(), new.clone()),
                        note(12, "b.rs", old.clone(), old.clone())
                    ]),
                    &[(11, Side::Right, 3, valid), (12, Side::Left, 2, valid)],
                );
            }
        }
        let added = "diff --git a/a.rs b/a.rs\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,3 @@\n+first\n+second\n+third\n";
        for flag in [true, false] {
            check(
                added,
                json!({"old_path":"a.rs","new_path":"a.rs","new_file":flag}),
                json!([note(11, "a.rs", new.clone(), new.clone())]),
                &[(11, Side::Right, 3, flag)],
            );
        }
        let deleted =
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-first\n-old\n";
        for source in ["a.rs", "other.rs"] {
            check(
                deleted,
                json!({"old_path":source,"new_path":"a.rs","deleted_file":true}),
                json!([note(11, "a.rs", old.clone(), old.clone())]),
                &[(11, Side::Left, 2, source == "a.rs")],
            );
        }
        let empty = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
        let raw = raw.replace("---", &format!("index {empty}..abcdef1 100644\n---"));
        check(
            &raw,
            json!({"new_path":"a.rs"}),
            json!([note(11, "a.rs", old, new)]),
            &[(11, Side::Right, 3, false)],
        );
    }
}

#[test]
#[cfg(unix)]
fn mixed_gitlab_ranges_require_a_preceding_removal_in_the_same_hunk() {
    use diffz_core::review_details::{ThreadIndex, ThreadLocation};
    use serde_json::json;

    let discussions: Vec<_> = [1, 10, 11, 12, 13]
        .into_iter()
        .map(|start| {
            json!({"notes":[{
                "id":start,"body":"Keep","position":{
                    "position_type":"text","old_path":"a.rs","new_path":"a.rs",
                    "base_sha":"a".repeat(40),"start_sha":"a".repeat(40),"head_sha":"b".repeat(40),
                    "new_line":9,"line_range":{
                        "start":{"type":"old","old_line":start},"end":{"type":"new","new_line":9}
                    }
                }
            }]})
        })
        .collect();
    let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +0,0 @@\n-deleted\n@@ -10,3 +9,2 @@\n-before\n+added\n context\n-after\n";
    let review = snapshot_with(json!({"raw_diffs":[200,diff],"discussions":[200,discussions]}));
    let index = ThreadIndex::new(&review);
    let ThreadLocation::Line(point) = index.location(10) else {
        panic!("physical order, not line numbers, determines a mixed range")
    };
    assert_eq!((point.side, point.line), (Side::Right, 9));
    assert_eq!(index.roots_at(&review, &point), [10]);
    for id in [1, 11, 12, 13] {
        assert_eq!(index.location(id), ThreadLocation::Outdated);
    }
}

#[test]
#[cfg(unix)]
fn gitlab_range_codes_match_the_listed_path_and_both_loaded_coordinates_after_resume() {
    use diffz_core::review_details::{ThreadIndex, ThreadLocation};
    use serde_json::json;
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("glab");
    fake_cli::write_executable(
        &path,
        &include_str!("support/fake_glab.py")
            .replace(
                "a/a.rs b/a.rs",
                "a/old.rs b/a.rs\\nrename from old.rs\\nrename to a.rs",
            )
            .replace("--- a/a.rs", "--- a/old.rs")
            .replace("'old_path':'a.rs'", "'old_path':'old.rs'"),
    );
    let hash = "0973b0b779533bb9fb584987e16ebcddbfe706f1"; // a.rs
    let wrong = "d357bcc6035ae549abaf4b099b25613d90fc2c53"; // old.rs
    let cases = [
        (
            "new",
            Some(format!("{hash}_1_1")),
            Some(format!("{hash}_0_2")),
            true,
        ),
        ("new", None, Some(format!("{hash}_2_0")), false),
        ("old", None, Some(format!("{hash}_2_0")), true),
        ("old", None, Some(format!("{wrong}_2_0")), false),
        ("new", Some(format!("{wrong}_1_1")), None, false),
        ("old", Some(format!("{hash}_1_0")), None, false),
        ("new", None, None, true),
        ("new", None, Some("unknown".into()), false),
    ];
    let discussions: Vec<_> = cases.iter().enumerate().map(|(i, (side, start, end, _))| {
        let key = format!("{side}_line");
        json!({"id":i.to_string(), "notes":[{"id":10+i, "body":"Keep", "position":{
            "position_type":"text", "base_sha":"a".repeat(40), "start_sha":"a".repeat(40), "head_sha":"b".repeat(40),
            "old_path":"old.rs", "new_path":"a.rs", (key.clone()):2,
            "line_range":{"start":{"type":side, (key.clone()):1, "line_code":start},
                          "end":{"type":side, (key):2, "line_code":end}}
        }}]})
    }).collect();
    std::fs::write(
        temp.path().join("fake-state.json"),
        json!({"discussions":discussions,"approved":false,"requested_changes":false}).to_string(),
    )
    .unwrap();
    let snapshot = GitlabReader::new(path)
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Store::open(&temp.path().join("db")).unwrap();
    store.put_snapshot(&snapshot).unwrap();
    let mut saved = store.snapshot(&snapshot.id).unwrap();
    assert!(saved.verify_identity());
    let comments = std::mem::take(&mut saved.comments);
    for (i, (_, _, _, valid)) in cases.iter().enumerate() {
        let id = 10 + i as u64;
        saved.comments = comments.iter().filter(|c| c.id == id).cloned().collect();
        assert_eq!(saved.comments[0].body, "Keep");
        let index = ThreadIndex::new(&saved);
        assert_eq!(
            matches!(index.location(id), ThreadLocation::Line(_)),
            *valid,
            "case {i}"
        );
        assert_eq!(!index.markers(&saved.patch.files[0].id).is_empty(), *valid);
    }
}

#[test]
#[cfg(unix)]
fn gitlab_multiline_draft_posts_a_frozen_line_range() {
    use sha1::{Digest, Sha1};
    let temp = tempfile::tempdir().unwrap();
    let reader = reader(temp.path());
    let snapshot = reader
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&snapshot).unwrap();
    let mut draft = Draft {
        id: DraftId("range".into()),
        snapshot: snapshot.id.clone(),
        file: snapshot.patch.files[0].id.clone(),
        side: Side::Left,
        start_line: 1,
        line: 2,
        file_level: false,
        body: "Please revisit these lines.".into(),
        version: 1,
        saved_version: 0,
        published: false,
    };
    draft.saved_version = store.save_draft(draft.clone()).unwrap();
    let prepared = PreparedReview::prepare(
        &GitlabRules,
        OperationId("range-op".into()),
        &snapshot,
        vec![draft.clone()],
        Verdict::Comment,
        "Review summary.".into(),
    )
    .unwrap();
    let left_position = position(&prepared);
    let range = left_position.line_range.as_ref().unwrap();
    let path_hash = Sha1::digest(b"a.rs")
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(range.start.line_code, format!("{path_hash}_1_1"));
    assert_eq!(range.end.line_code, format!("{path_hash}_2_0"));
    assert_eq!(range.start.side, "old");
    assert_eq!(range.end.side, "old");
    assert_eq!(left_position.old_line, Some(2));
    assert_eq!(left_position.new_line, None);
    let mut right = draft;
    right.side = Side::Right;
    let right_review = PreparedReview::prepare(
        &GitlabRules,
        OperationId("right-range-op".into()),
        &snapshot,
        vec![right],
        Verdict::Comment,
        "Right-side summary.".into(),
    )
    .unwrap();
    let right_range = position(&right_review).line_range.unwrap();
    assert_eq!(right_range.start.line_code, format!("{path_hash}_1_1"));
    assert_eq!(right_range.end.line_code, format!("{path_hash}_0_2"));
    assert_eq!(right_range.end.side, "new");
    store.insert_prepared(&prepared, &GitlabRules).unwrap();
    let outbox = Outbox::new(
        store,
        Arc::new(GitlabRules),
        Arc::new(GitlabWriter::new(reader)),
    );
    assert_eq!(
        outbox.publish(prepared).unwrap().state,
        OutboxState::Confirmed
    );
    let state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(temp.path().join("fake-state.json")).unwrap())
            .unwrap();
    assert_eq!(
        state["discussions"][0]["notes"][0]["position"]["line_range"]["start"]["line_code"],
        format!("{path_hash}_1_1")
    );
}

#[test]
#[cfg(unix)]
fn gitlab_request_changes_uses_graphql_and_verifies_reviewer_state() {
    let temp = tempfile::tempdir().unwrap();
    let reader = reader(temp.path());
    let snapshot = reader
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&snapshot).unwrap();
    let prepared = PreparedReview::prepare(
        &GitlabRules,
        OperationId("change-op".into()),
        &snapshot,
        vec![],
        Verdict::RequestChanges,
        "Please address this before merging.".into(),
    )
    .unwrap();
    store.insert_prepared(&prepared, &GitlabRules).unwrap();
    let outbox = Outbox::new(
        store,
        Arc::new(GitlabRules),
        Arc::new(GitlabWriter::new(reader.clone())),
    );
    assert_eq!(
        outbox.publish(prepared).unwrap().state,
        OutboxState::Confirmed
    );
    let refreshed = reader
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(
        refreshed.overview.decision,
        Some(diffz_core::review_details::ReviewDecision::ChangesRequested)
    );
}

#[test]
#[cfg(unix)]
fn gitlab_change_request_error_never_posts_a_review_summary() {
    let temp = tempfile::tempdir().unwrap();
    let reader = reader(temp.path());
    let snapshot = reader
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&snapshot).unwrap();
    let prepared = PreparedReview::prepare(
        &GitlabRules,
        OperationId("failed-change-op".into()),
        &snapshot,
        vec![],
        Verdict::RequestChanges,
        "Changes needed.".into(),
    )
    .unwrap();
    store.insert_prepared(&prepared, &GitlabRules).unwrap();
    std::fs::write(temp.path().join("fail-change-request"), "").unwrap();
    let outbox = Outbox::new(
        store,
        Arc::new(GitlabRules),
        Arc::new(GitlabWriter::new(reader)),
    );
    assert_eq!(
        outbox.publish(prepared).unwrap().state,
        OutboxState::UnknownOutcome
    );
    let state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(temp.path().join("fake-state.json")).unwrap())
            .unwrap();
    assert!(state["notes"].as_array().unwrap().is_empty());
}
#[test]
#[cfg(unix)]
fn gitlab_file_level_draft_publishes_as_positioned_discussion() {
    let temp = tempfile::tempdir().unwrap();
    let r = reader(temp.path());
    let s = r
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&s).unwrap();
    let mut d = Draft {
        id: DraftId("fl".into()),
        snapshot: s.id.clone(),
        file: s.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 0,
        line: 0,
        file_level: true,
        body: "Please review the whole file.".into(),
        version: 1,
        saved_version: 0,
        published: false,
    };
    d.saved_version = store.save_draft(d.clone()).unwrap();
    let p = PreparedReview::prepare(
        &GitlabRules,
        OperationId("fl-op".into()),
        &s,
        vec![d],
        Verdict::Comment,
        "Summary.".into(),
    )
    .unwrap();
    assert!(p.comments[0].file_level);
    store.insert_prepared(&p, &GitlabRules).unwrap();
    let outbox = Outbox::new(
        store,
        Arc::new(GitlabRules),
        Arc::new(GitlabWriter::new(r.clone())),
    );
    assert_eq!(
        outbox.publish(p.clone()).unwrap().state,
        OutboxState::Confirmed
    );
    let state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(temp.path().join("fake-state.json")).unwrap())
            .unwrap();
    assert_eq!(state["notes"].as_array().unwrap().len(), 1);
    assert_eq!(state["discussions"].as_array().unwrap().len(), 1);
    let note = &state["discussions"][0]["notes"][0];
    assert_eq!(note["position"]["position_type"], "file");
    assert_eq!(note["position"]["new_path"], "a.rs");
    assert!(
        note["body"]
            .as_str()
            .unwrap()
            .starts_with("Please review the whole file.")
    );
    let refreshed = r
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    assert!(refreshed.comments.iter().any(|c| {
        c.body.starts_with("Please review the whole file.") && c.path == "a.rs" && c.line.is_none()
    }));
}
#[test]
#[cfg(unix)]
fn partial_gitlab_send_remains_unknown_and_cannot_retry() {
    let temp = tempfile::tempdir().unwrap();
    let r = reader(temp.path());
    let s = r
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&s).unwrap();
    let mut d = Draft {
        id: DraftId("d".into()),
        snapshot: s.id.clone(),
        file: s.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 2,
        line: 2,
        file_level: false,
        body: "A note.".into(),
        version: 1,
        saved_version: 0,
        published: false,
    };
    d.saved_version = store.save_draft(d.clone()).unwrap();
    let p = PreparedReview::prepare(
        &GitlabRules,
        OperationId("op".into()),
        &s,
        vec![d],
        Verdict::Comment,
        "Summary".into(),
    )
    .unwrap();
    store.insert_prepared(&p, &GitlabRules).unwrap();
    std::fs::write(temp.path().join("fail-summary"), "").unwrap();
    let o = Outbox::new(
        store.clone(),
        Arc::new(GitlabRules),
        Arc::new(GitlabWriter::new(r)),
    );
    assert_eq!(
        o.publish(p.clone()).unwrap().state,
        OutboxState::UnknownOutcome
    );
    assert!(o.publish(p.clone()).is_err());
    assert_eq!(
        o.reconcile(&p.id).unwrap().state,
        OutboxState::UnknownOutcome
    );
    assert!(!store.drafts(&s.id).unwrap()[0].published);
}

#[test]
#[cfg(unix)]
fn gitlab_approval_is_verified_and_changed_head_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let r = reader(temp.path());
    let s = r
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&s).unwrap();
    let p = PreparedReview::prepare(
        &GitlabRules,
        OperationId("approval".into()),
        &s,
        vec![],
        Verdict::Approve,
        "Approved.".into(),
    )
    .unwrap();
    store.insert_prepared(&p, &GitlabRules).unwrap();
    let outbox = Outbox::new(
        store.clone(),
        Arc::new(GitlabRules),
        Arc::new(GitlabWriter::new(r)),
    );
    assert_eq!(outbox.publish(p).unwrap().state, OutboxState::Confirmed);
    let p = PreparedReview::prepare(
        &GitlabRules,
        OperationId("changed".into()),
        &s,
        vec![],
        Verdict::Comment,
        "Later review".into(),
    )
    .unwrap();
    store.insert_prepared(&p, &GitlabRules).unwrap();
    std::fs::write(temp.path().join("changed-head"), "").unwrap();
    assert_eq!(outbox.publish(p).unwrap().state, OutboxState::Rejected);
}
#[test]
#[cfg(unix)]
fn accepted_gitlab_summary_with_lost_response_reconciles_without_resending() {
    let temp = tempfile::tempdir().unwrap();
    let r = reader(temp.path());
    let s = r
        .snapshot(
            &MrAddress::parse("team/sub/repo!7").unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let store = Arc::new(Store::open(&temp.path().join("db")).unwrap());
    store.put_snapshot(&s).unwrap();
    let p = PreparedReview::prepare(
        &GitlabRules,
        OperationId("lost".into()),
        &s,
        vec![],
        Verdict::Comment,
        "Summary.".into(),
    )
    .unwrap();
    store.insert_prepared(&p, &GitlabRules).unwrap();
    std::fs::write(temp.path().join("lost-response"), "").unwrap();
    let outbox = Outbox::new(store, Arc::new(GitlabRules), Arc::new(GitlabWriter::new(r)));
    assert_eq!(
        outbox.publish(p.clone()).unwrap().state,
        OutboxState::UnknownOutcome
    );
    assert_eq!(
        outbox.reconcile(&p.id).unwrap().state,
        OutboxState::Confirmed
    );
    let state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(temp.path().join("fake-state.json")).unwrap())
            .unwrap();
    assert_eq!(state["notes"].as_array().unwrap().len(), 1);
}
