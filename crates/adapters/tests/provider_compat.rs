//! Stored bytes that must never change. Values are from the desktop build (serde_json
//! preserve_order on); they must hold with the feature off too.
use diffz_adapters::{github::GithubRules, gitlab::GitlabRules};
use diffz_core::domain::*;
use diffz_core::patch::*;
use diffz_core::provider::ReviewRules;
use diffz_core::review::*;
use diffz_core::review_details::{CheckCollection, ReviewNotice};

#[cfg(unix)]
#[path = "support/entire_fixture.rs"]
mod entire_fixture;
#[cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;

fn rules(provider: &ProviderId) -> &'static dyn ReviewRules {
    if *provider == ProviderId::GITLAB {
        &GitlabRules
    } else {
        &GithubRules
    }
}

const PATCH: &[u8] =
    b"diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n fn a() {}\n-fn b() {}\n+fn c() {}\n";

fn target(provider: ProviderId) -> RemoteTarget {
    RemoteTarget {
        provider,
        repository: RepositoryKey {
            host: "example.com".into(),
            id: 7,
            owner: "group/sub".into(),
            name: "proj".into(),
        },
        account: "alice".into(),
        pr: 12,
        target_tip: "a".repeat(40),
        comparison_base: "b".repeat(40),
        head: "c".repeat(40),
        open: true,
        draft: false,
        merged: false,
        pending_review: false,
        compare: None,
        entire: None,
    }
}

fn snapshot(remote: Option<RemoteTarget>) -> Snapshot {
    Snapshot::new(
        "golden".into(),
        parse_patch(PATCH, ParseLimits::default()).unwrap(),
        remote,
        vec![],
    )
}

fn drafts(s: &Snapshot) -> Vec<Draft> {
    let draft = |id: &str, line: u32, file_level: bool| Draft {
        id: DraftId(id.into()),
        snapshot: s.id.clone(),
        file: s.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: line,
        line,
        file_level,
        body: format!("note {id}"),
        version: 2,
        saved_version: 2,
        published: false,
    };
    vec![draft("line", 2, false), draft("file", 0, true)]
}

fn prepared(provider: ProviderId, verdict: Verdict) -> PreparedReview {
    let s = snapshot(Some(target(provider.clone())));
    let d = drafts(&s);
    PreparedReview::prepare(
        rules(&provider),
        OperationId("op-1".into()),
        &s,
        d,
        verdict,
        "Looks good".into(),
    )
    .unwrap()
}

struct Golden {
    provider: ProviderId,
    target: &'static str,
    snapshot: &'static str,
    fingerprint: &'static str,
    payload: &'static str,
    stored: &'static str,
}

const GOLDEN: [Golden; 2] = [
    Golden {
        provider: ProviderId::GITHUB,
        target: r#"{"repository":{"host":"example.com","id":7,"owner":"group/sub","name":"proj"},"account":"alice","pr":12,"target_tip":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","comparison_base":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","head":"cccccccccccccccccccccccccccccccccccccccc","open":true,"draft":false,"pending_review":false}"#,
        snapshot: "10496732008ca98a86a7d8da037e3a6e870132a7c199889b6aa359f633981b09",
        fingerprint: "77999414d767359bcbe2a892a7a3b19175bf61c405dff58a7b86073f8f312d51",
        payload: r#"{"commit_id":"cccccccccccccccccccccccccccccccccccccccc","event":"APPROVE","body":"Looks good","comments":[{"path":"src/a.rs","body":"note line","line":2,"side":"RIGHT"},{"path":"src/a.rs","body":"note file","subject_type":"file"}]}"#,
        stored: r#"{"id":"op-1","snapshot":"10496732008ca98a86a7d8da037e3a6e870132a7c199889b6aa359f633981b09","target":{"repository":{"host":"example.com","id":7,"owner":"group/sub","name":"proj"},"account":"alice","pr":12,"target_tip":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","comparison_base":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","head":"cccccccccccccccccccccccccccccccccccccccc","open":true,"draft":false,"pending_review":false},"verdict":"Approve","summary":"Looks good","comments":[{"draft":"line","version":2,"path":"src/a.rs","body":"note line","side":"Right","start_line":2,"line":2,"file_level":false},{"draft":"file","version":2,"path":"src/a.rs","body":"note file","side":"Right","start_line":0,"line":0,"file_level":true}],"fingerprint":"77999414d767359bcbe2a892a7a3b19175bf61c405dff58a7b86073f8f312d51"}"#,
    },
    Golden {
        provider: ProviderId::GITLAB,
        target: r#"{"provider":"GitLab","repository":{"host":"example.com","id":7,"owner":"group/sub","name":"proj"},"account":"alice","pr":12,"target_tip":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","comparison_base":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","head":"cccccccccccccccccccccccccccccccccccccccc","open":true,"draft":false,"pending_review":false}"#,
        snapshot: "a6222cb117ce23ab6143bdd25d3e090d5d3b977060a9d0e2514eded2e8a2a5b3",
        fingerprint: "74fcd95c12b41bce8cba95a048f4f52a1e8ef5611e5b0aec434047c21d84a474",
        payload: r#"{"head":"cccccccccccccccccccccccccccccccccccccccc","verdict":"Approve","summary":"Looks good","comments":[{"draft":"line","version":2,"path":"src/a.rs","gitlab_position":{"position_type":"text","base_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","start_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","old_path":"src/a.rs","new_path":"src/a.rs","new_line":2},"body":"note line","side":"Right","start_line":2,"line":2,"file_level":false},{"draft":"file","version":2,"path":"src/a.rs","gitlab_position":{"position_type":"file","base_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","start_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","old_path":"src/a.rs","new_path":"src/a.rs"},"body":"note file","side":"Right","start_line":0,"line":0,"file_level":true}]}"#,
        stored: r#"{"id":"op-1","snapshot":"a6222cb117ce23ab6143bdd25d3e090d5d3b977060a9d0e2514eded2e8a2a5b3","target":{"provider":"GitLab","repository":{"host":"example.com","id":7,"owner":"group/sub","name":"proj"},"account":"alice","pr":12,"target_tip":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","comparison_base":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","head":"cccccccccccccccccccccccccccccccccccccccc","open":true,"draft":false,"pending_review":false},"verdict":"Approve","summary":"Looks good","comments":[{"draft":"line","version":2,"path":"src/a.rs","gitlab_position":{"position_type":"text","base_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","start_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","old_path":"src/a.rs","new_path":"src/a.rs","new_line":2},"body":"note line","side":"Right","start_line":2,"line":2,"file_level":false},{"draft":"file","version":2,"path":"src/a.rs","gitlab_position":{"position_type":"file","base_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","start_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","head_sha":"cccccccccccccccccccccccccccccccccccccccc","old_path":"src/a.rs","new_path":"src/a.rs"},"body":"note file","side":"Right","start_line":0,"line":0,"file_level":true}],"fingerprint":"74fcd95c12b41bce8cba95a048f4f52a1e8ef5611e5b0aec434047c21d84a474"}"#,
    },
];

#[test]
fn remote_targets_serialize_unchanged() {
    for g in &GOLDEN {
        assert_eq!(
            serde_json::to_string(&target(g.provider.clone())).unwrap(),
            g.target
        );
        let back: RemoteTarget = serde_json::from_str(g.target).unwrap();
        assert_eq!(back, target(g.provider.clone()));
    }
}

#[test]
fn a_failed_read_and_an_identical_legacy_fact_round_trip_without_changing_identity() {
    let dir = tempfile::tempdir().unwrap();
    let store = diffz_adapters::store::Store::open(dir.path()).unwrap();
    let mut review = snapshot(Some(target(ProviderId::GITHUB)));
    let id = review.id.clone();
    let message = "Checks could not be read.";
    review.overview.notices = serde_json::from_value(serde_json::json!([message])).unwrap();
    assert_eq!(
        review.overview.notices,
        [ReviewNotice::Fact(message.into())]
    );
    review
        .overview
        .notices
        .push(ReviewNotice::Error(message.into()));
    assert_eq!(
        serde_json::to_value(&review.overview.notices).unwrap(),
        serde_json::json!([message, {"error":message}])
    );
    store.put_snapshot(&review).unwrap();
    let saved = store.snapshot(&id).unwrap();
    assert!(saved.verify_identity());
    assert_eq!(saved.id, id);
    assert_eq!(saved.overview.notices, review.overview.notices);
    assert_eq!(saved.overview.check_collection, None);
    assert!(
        serde_json::to_value(&saved.overview)
            .unwrap()
            .get("check_collection")
            .is_none()
    );
    let draft = drafts(&review).remove(0);
    store.save_draft(draft.clone()).unwrap();
    let view = diffz_core::provider::SavedView {
        revision: 3,
        selected_file: Some(draft.file.clone()),
        ..Default::default()
    };
    store.save_view(&id, &view).unwrap();
    for collection in [CheckCollection::Complete, CheckCollection::Incomplete] {
        review.overview.check_collection = Some(collection);
        store.put_snapshot(&review).unwrap();
        let saved = store.snapshot(&id).unwrap();
        assert!(saved.verify_identity());
        assert_eq!(saved.id, id);
        assert_eq!(saved.overview.check_collection, Some(collection));
        assert_eq!(saved.overview.notices, review.overview.notices);
        assert_eq!(store.view(&id).unwrap().selected_file, view.selected_file);
        assert_eq!(store.drafts(&id).unwrap()[0].body, draft.body);
    }
}

#[test]
fn snapshot_identities_are_unchanged() {
    for g in &GOLDEN {
        let s = snapshot(Some(target(g.provider.clone())));
        assert_eq!(s.id.0, g.snapshot, "{:?}", g.provider);
        assert!(s.verify_identity());
    }
    assert_eq!(
        snapshot(None).id.0,
        "da739d0505758c0f829ab48a153b2cb75485b0e07f9442e702dcbc8544622ac7"
    );
}

#[test]
fn prepared_reviews_are_unchanged() {
    for g in &GOLDEN {
        let r = prepared(g.provider.clone(), Verdict::Approve);
        assert_eq!(r.fingerprint, g.fingerprint, "{:?}", g.provider);
        let payload = rules(&g.provider).payload(&r);
        assert_eq!(payload.get(), g.payload, "{:?}", g.provider);
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            g.stored,
            "{:?}",
            g.provider
        );
    }
}

#[test]
fn stored_outbox_reviews_still_verify() {
    for g in &GOLDEN {
        let r: PreparedReview = serde_json::from_str(g.stored).unwrap();
        assert!(r.verify(rules(&g.provider)), "{:?}", g.provider);
        let other = if g.provider == ProviderId::GITLAB {
            &GithubRules as &dyn ReviewRules
        } else {
            &GitlabRules
        };
        assert!(!r.verify(other), "{:?}", g.provider);
        assert_eq!(serde_json::to_string(&r).unwrap(), g.stored);
    }
}

#[test]
#[cfg(unix)]
fn entire_v0_4_2_snapshot_resumes_and_reopens_with_the_same_id() {
    use diffz_adapters::{
        entire::{EntireProvider, EntireReader, EntireRules},
        service::Services,
    };
    use diffz_core::provider::{Cancellation, OpenRequest, WorkbenchServices};
    use std::{io::Read, sync::Arc};

    // The stored snapshot came from opening the normal fake Change with v0.4.2.
    const SAVED_ID: &str = "fb1c0e43c08e01baf70616892f60b7e5dbf6e2107ea7027b2645c0087de203ad";
    const SAVED_URL: &str = "https://entire.com/et/acme/-/trails/42/changes/widget/7";
    let dir = tempfile::tempdir().unwrap();
    let (cli, _) = entire_fixture::install(dir.path(), "normal");
    let state = dir.path().join("state");
    let mut services = Services::new(&state, false).unwrap();
    services.register(
        Arc::new(EntireProvider::new(Some(Arc::new(EntireReader::new(cli))))),
        false,
    );

    let stored = include_bytes!("fixtures/entire_v0_4_2_snapshot.json");
    let mut packed = Vec::new();
    flate2::bufread::ZlibEncoder::new(stored.as_slice(), flate2::Compression::default())
        .read_to_end(&mut packed)
        .unwrap();
    rusqlite::Connection::open(state.join("review.sqlite3"))
        .unwrap()
        .execute(
            "INSERT INTO snapshots (id, title, data) VALUES (?1, 'Saved Entire review', ?2)",
            rusqlite::params![SAVED_ID, packed],
        )
        .unwrap();

    let id = SnapshotId(SAVED_ID.into());
    let resumed = services
        .open(OpenRequest::Resume(id.clone()), Cancellation::default())
        .unwrap();
    assert_eq!(resumed.snapshot.id, id);
    assert!(
        !dir.path().join("calls.jsonl").exists(),
        "resume is offline"
    );
    assert!(
        !resumed
            .snapshot
            .overview
            .notices
            .iter()
            .any(|n| n.text().contains("read-only in Diffz"))
    );
    // The saved session lines stay where v0.4.2 put them, and no Sessions tab repeats them.
    assert!(resumed.snapshot.verify_identity());
    assert!(resumed.snapshot.overview.sessions.is_none());
    assert_eq!(resumed.snapshot.overview.check_collection, None);
    assert!(
        resumed
            .snapshot
            .overview
            .notices
            .iter()
            .all(|n| matches!(n, ReviewNotice::Fact(_)))
    );
    assert!(
        resumed
            .snapshot
            .overview
            .notices
            .iter()
            .any(|n| n.text().starts_with("Entire session session-one"))
    );
    let target = resumed.snapshot.remote.as_ref().unwrap();
    assert_eq!(target.entire.as_ref().unwrap().address, SAVED_URL);
    let address = EntireRules.reopen_address(target);
    assert_eq!(address, SAVED_URL);
    let reopened = services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address,
            },
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(reopened.snapshot.id, id);
    assert_eq!(
        EntireRules.reopen_address(reopened.snapshot.remote.as_ref().unwrap()),
        SAVED_URL
    );
    let overview = &reopened.snapshot.overview;
    assert_eq!(overview.sessions.as_ref().unwrap().rows.len(), 1);
    assert!(
        !overview
            .notices
            .iter()
            .any(|n| n.text().contains("Entire session"))
    );
}

#[test]
fn gitlab_rules_still_apply() {
    let s = snapshot(Some(target(ProviderId::GITLAB)));
    let op = || OperationId("op".into());
    assert!(
        PreparedReview::prepare(
            &GitlabRules,
            op(),
            &s,
            vec![],
            Verdict::RequestChanges,
            "x".into()
        )
        .is_ok()
    );
    assert!(
        PreparedReview::prepare(
            &GitlabRules,
            op(),
            &s,
            vec![],
            Verdict::Comment,
            "/merge".into()
        )
        .is_err()
    );
    let github = snapshot(Some(target(ProviderId::GITHUB)));
    assert!(
        PreparedReview::prepare(
            &GithubRules,
            op(),
            &github,
            vec![],
            Verdict::RequestChanges,
            "/merge".into()
        )
        .is_ok()
    );
}

#[test]
fn unregistered_providers_round_trip() {
    let explicit = GOLDEN[0]
        .target
        .replacen('{', r#"{"provider":"GitHub","#, 1);
    let back: RemoteTarget = serde_json::from_str(&explicit).unwrap();
    assert_eq!(back.provider, ProviderId::GITHUB);

    let gitea = ProviderId::new("Gitea");
    let json = serde_json::to_string(&target(gitea.clone())).unwrap();
    assert!(json.starts_with(r#"{"provider":"Gitea","#));
    let back: RemoteTarget = serde_json::from_str(&json).unwrap();
    assert_eq!(back.provider, gitea);
    let s = snapshot(Some(target(gitea)));
    assert!(s.verify_identity());
    assert_ne!(s.id.0, GOLDEN[0].snapshot);
    assert_ne!(s.id.0, GOLDEN[1].snapshot);
}
