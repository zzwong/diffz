#![cfg(unix)]
use diffz_adapters::{
    entire::{EntireProvider, EntireReader, EntireRules},
    service::Services,
    store::Store,
};
use diffz_core::{
    domain::*,
    provider::{Cancellation, OpenRequest, WorkbenchServices},
    review::*,
};
use serde_json::{Value, json};
use std::{fs, sync::Arc};

#[path = "support/entire_fixture.rs"]
mod entire_fixture;
#[path = "support/fake_cli.rs"]
mod fake_cli;

struct Case {
    dir: tempfile::TempDir,
    services: Services,
    snapshot: Snapshot,
    drafts: Vec<Draft>,
}
fn request() -> OpenRequest {
    OpenRequest::Remote {
        provider: ProviderId::ENTIRE,
        address: "https://entire.com/et/acme/-/trails/42/changes/widget/7".into(),
    }
}

impl Case {
    fn new(enabled: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (cli, curl) = entire_fixture::install(dir.path(), "write-ok");
        let mut services = Services::new(&dir.path().join("state"), false).unwrap();
        services.register(
            Arc::new(EntireProvider::new(Some(Arc::new(
                EntireReader::with_curl(cli, curl),
            )))),
            enabled,
        );
        assert_eq!(services.writes_enabled_for(&ProviderId::ENTIRE), enabled);
        let snapshot = services
            .open(request(), Cancellation::default())
            .unwrap()
            .snapshot;
        let drafts = [
            ("range", 0, Side::Right, 1, 2),
            ("line", 0, Side::Right, 2, 2),
            ("file", 0, Side::Right, 0, 0),
            ("old", 0, Side::Left, 1, 1),
            ("deleted", 1, Side::Right, 0, 0),
        ]
        .into_iter()
        .map(|(name, file, side, start_line, line)| {
            let d = Draft {
                id: DraftId(name.into()),
                snapshot: snapshot.id.clone(),
                file: snapshot.patch.files[file].id.clone(),
                side,
                start_line,
                line,
                file_level: line == 0,
                body: format!("{name} \"note\"\nnext"),
                version: 1,
                saved_version: 1,
                published: false,
            };
            services.save_draft(d.clone()).unwrap();
            d
        })
        .collect();
        Self {
            dir,
            services,
            snapshot,
            drafts,
        }
    }
    fn scenario(&self, scenario: &str) {
        fs::write(
            self.dir.path().join("scenario"),
            format!("write-{scenario}"),
        )
        .unwrap();
    }
    fn posts(&self) -> Vec<Value> {
        fs::read_to_string(self.dir.path().join("posts"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
    fn preview(&self, v: Verdict, summary: &str) -> PreparedReview {
        self.services
            .prepare(&self.snapshot.id, self.drafts.clone(), v, summary.into())
            .unwrap()
    }
    fn send(&self, scenario: &str, v: Verdict) -> OutboxEntry {
        let p = self.preview(v, "");
        assert!(self.posts().is_empty());
        self.scenario(scenario);
        self.services.publish(p).unwrap()
    }
    fn check(&self, e: &OutboxEntry, scenario: &str, state: OutboxState) {
        let before = self.posts();
        self.scenario(scenario);
        let checked = self.services.reconcile(e.prepared.id.clone()).unwrap();
        assert_eq!(checked.state, state, "{scenario}: {:?}", checked.diagnostic);
        assert_eq!(before, self.posts());
        if state == OutboxState::Confirmed {
            assert_eq!(
                checked.remote_id.as_deref(),
                Some(if e.prepared.verdict == Verdict::Approve {
                    "new"
                } else {
                    "rev_1"
                })
            );
        }
    }
    fn assert_drafts(&self, published: bool) {
        let local = self
            .services
            .open(
                OpenRequest::Resume(self.snapshot.id.clone()),
                Cancellation::default(),
            )
            .unwrap()
            .drafts;
        assert_eq!(local.len(), 5);
        for d in local {
            assert_eq!(
                d.published,
                published && matches!(d.id.0.as_str(), "line" | "range" | "file"),
                "{:?}",
                d.id
            );
        }
    }
}

#[test]
fn default_and_refresh_are_read_only() {
    for enabled in [false, true] {
        let c = Case::new(enabled);
        c.services
            .preview(request(), Cancellation::default())
            .unwrap();
        let p = c.preview(Verdict::Comment, "Summary");
        if !enabled {
            assert!(
                c.services
                    .publish(p)
                    .unwrap_err()
                    .message
                    .contains("--allow-entire-writes")
            );
        }
        assert!(c.posts().is_empty());
        c.assert_drafts(false);
    }
}
#[test]
fn frozen_batch_only_sends_head_anchors() {
    let c = Case::new(true);
    let p = c.preview(Verdict::Comment, "Summary");
    assert_eq!(p.comments.len(), 3);
    assert_eq!(p.local_only.len(), 2);
    assert!(p.local_only[0].reason.contains("removed line"));
    assert!(p.local_only[1].reason.contains("absent"));
    let e = c.services.publish(p).unwrap();
    assert_eq!(e.state, OutboxState::Confirmed, "{:?}", e.diagnostic);
    let posts = c.posts();
    assert_eq!(posts.len(), 2);
    assert_ne!(posts[0]["key"], posts[1]["key"]);
    let b = &posts[1]["body"];
    assert_eq!(b["summary"], "Summary");
    let items = b["comments"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(
        items[0]["location"],
        json!({"file_path":"data.json","granularity":"range","start_line":1,"end_line":2,"selected_text":"first\nsecond"})
    );
    assert_eq!(
        items[1]["location"],
        json!({"file_path":"data.json","granularity":"line","start_line":2,"selected_text":"second"})
    );
    assert_eq!(
        items[2]["location"],
        json!({"file_path":"data.json","granularity":"file"})
    );
    assert!(items.iter().all(|i| i["severity"] == "low"));
    assert!(!posts.iter().any(|p| p.to_string().contains("actor_id")));
    c.assert_drafts(true);
}
#[test]
fn summary_alone_is_valid_but_empty_or_oversized_batches_are_not() {
    let c = Case::new(true);
    let prepare = |drafts, summary: &str| {
        c.services
            .prepare(&c.snapshot.id, drafts, Verdict::Comment, summary.into())
    };
    assert!(prepare(c.drafts[3..].to_vec(), " ").is_err());
    let many = (0..101)
        .map(|i| Draft {
            id: DraftId(i.to_string()),
            ..c.drafts[0].clone()
        })
        .collect();
    assert!(prepare(many, "summary").is_err());
    let p = prepare(vec![], "Summary").unwrap();
    assert_eq!(c.services.publish(p).unwrap().state, OutboxState::Confirmed);
    assert_eq!(
        c.posts()[1]["body"],
        json!({"summary":"Summary","comments":[]})
    );
    c.assert_drafts(false);
}
#[test]
fn account_route_and_revision_fences_block_start() {
    let c = Case::new(true);
    for scenario in ["account", "head", "base", "repository", "change"] {
        assert_eq!(
            c.send(scenario, Verdict::Comment).state,
            OutboxState::Rejected,
            "{scenario}"
        );
        assert!(c.posts().is_empty());
    }
}
#[test]
fn start_must_agree_with_preview_before_publication() {
    let c = Case::new(true);
    for scenario in [
        "bad-head_sha",
        "bad-base_sha",
        "bad-trail_id",
        "bad-repo_id",
        "bad-review_id",
        "bad-code_version_id",
        "limit",
    ] {
        assert_eq!(
            c.send(scenario, Verdict::Comment).state,
            OutboxState::Rejected,
            "{scenario}"
        );
        assert_eq!(c.posts().len(), 1);
        fs::remove_file(c.dir.path().join("posts")).unwrap();
    }
    c.assert_drafts(false);
}
#[test]
fn mutations_are_never_retried() {
    for scenario in [
        "start-429",
        "start-503",
        "start-lost",
        "publish-429",
        "publish-503",
        "publish-409",
        "conflict",
        "error",
        "missing",
        "approve-429",
        "approve-503",
    ] {
        let c = Case::new(true);
        let v = if scenario.starts_with("approve") {
            Verdict::Approve
        } else {
            Verdict::Comment
        };
        let e = c.send(scenario, v);
        assert_eq!(
            e.state,
            if scenario == "publish-409" {
                OutboxState::Rejected
            } else {
                OutboxState::UnknownOutcome
            },
            "{scenario}"
        );
        assert_eq!(
            c.posts().len(),
            if scenario.starts_with("start") || v == Verdict::Approve {
                1
            } else {
                2
            },
            "{scenario}"
        );
        if scenario == "start-lost" {
            c.check(&e, "ok", OutboxState::UnknownOutcome);
            assert!(c.services.publish(c.preview(Verdict::Approve, "")).is_err());
            assert_eq!(c.posts().len(), 1);
        }
        c.assert_drafts(false);
    }
}
#[test]
fn lost_publish_needs_exact_evidence_across_all_pages() {
    let c = Case::new(true);
    let e = c.send("publish-lost", Verdict::Comment);
    assert_eq!(e.state, OutboxState::UnknownOutcome);
    assert_eq!(c.posts().len(), 2);
    assert!(c.posts()[1]["body"]["summary"].is_null());
    for scenario in [
        "wrong-anchor",
        "wrong-summary",
        "repeat",
        "loop",
        "incomplete",
        "mismatch-client_id",
        "mismatch-body",
        "mismatch-severity",
        "mismatch-code_version_id",
    ] {
        c.check(&e, scenario, OutboxState::UnknownOutcome);
        c.assert_drafts(false);
    }
    for scenario in ["account", "repository", "change"] {
        c.scenario(scenario);
        assert!(c.services.reconcile(e.prepared.id.clone()).is_err());
        assert_eq!(c.posts().len(), 2);
    }
    c.check(&e, "ok", OutboxState::Confirmed);
    c.assert_drafts(true);
}
#[test]
fn approval_has_a_baseline_and_never_sends_findings() {
    for (scenario, state) in [
        ("ok", OutboxState::Confirmed),
        ("approve-409", OutboxState::Rejected),
        ("approve-lost", OutboxState::UnknownOutcome),
    ] {
        let c = Case::new(true);
        let e = c.send(scenario, Verdict::Approve);
        assert!(e.prepared.comments.is_empty());
        assert_eq!(e.state, state, "{:?}", e.diagnostic);
        assert_eq!(
            c.posts(),
            vec![
                json!({"step":"approve","key":null,"body":{"event":"approve","expected_head_sha":"b".repeat(40)}})
            ]
        );
        if state == OutboxState::UnknownOutcome {
            for case in ["baseline", "other", "many"] {
                c.check(&e, case, state);
            }
            c.check(&e, "ok", OutboxState::Confirmed);
        } else if state == OutboxState::Rejected {
            assert!(e.diagnostic.unwrap().contains("Refresh"));
            assert!(e.remote_id.is_none());
        }
        c.assert_drafts(false);
    }
}
#[test]
fn crash_between_start_and_publish_never_confirms_an_empty_review() {
    let c = Case::new(true);
    let p = c.preview(Verdict::Comment, "");
    let approval = c.preview(Verdict::Approve, "");
    let dir = c.dir;
    drop(c.services);
    let state = dir.path().join("state");
    {
        let store = Store::open(&state).unwrap();
        let mut e = store.operation(&p.id).unwrap();
        e.state = OutboxState::InFlight;
        store.transition(&e, &EntireRules).unwrap();
        let mut competing = store.operation(&approval.id).unwrap();
        competing.state = OutboxState::InFlight;
        assert!(store.transition(&competing, &EntireRules).is_err());
        let Some(OutboxPhase::Review { requests, .. }) = e.phase else {
            panic!()
        };
        store
            .update_outbox_phase(
                &p,
                OutboxPhase::Review {
                    requests,
                    started: Some(StartedReview {
                        review_id: "rev_1".into(),
                        code_version_id: "v1".into(),
                        max_comments_per_batch: Some(100),
                    }),
                },
                &EntireRules,
            )
            .unwrap();
    }
    let mut services = Services::new(&state, false).unwrap();
    let reader = EntireReader::with_curl(dir.path().join("entire"), dir.path().join("curl"));
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    assert!(
        services
            .outbox()
            .unwrap()
            .iter()
            .any(|e| e.prepared.id == p.id && e.state == OutboxState::UnknownOutcome)
    );
    assert_eq!(
        services.reconcile(p.id).unwrap().state,
        OutboxState::UnknownOutcome
    );
    assert!(!dir.path().join("posts").exists());
}

#[test]
fn lost_summary_only_batch_needs_the_exact_summary() {
    let c = Case::new(true);
    let p = c
        .services
        .prepare(
            &c.snapshot.id,
            vec![],
            Verdict::Comment,
            "Only the summary".into(),
        )
        .unwrap();
    c.scenario("publish-lost");
    let e = c.services.publish(p).unwrap();
    assert_eq!(e.state, OutboxState::UnknownOutcome);
    c.check(&e, "wrong-summary", OutboxState::UnknownOutcome);
    c.check(&e, "ok", OutboxState::Confirmed);
    c.assert_drafts(false);
}
