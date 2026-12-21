use diffz_adapters::{
    Result,
    github::{GithubReader, GithubRules, GithubWriter},
    gitlab::{GitlabReader, GitlabRules, GitlabWriter},
    outbox::Outbox,
    provider::{ReviewRemote, SendOutcome},
    store::Store,
};
use diffz_core::{
    domain::*,
    patch::{ParseLimits, parse_patch},
    provider::ReviewRules,
    review::*,
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
struct Fake {
    target: RemoteTarget,
    rows: Mutex<Vec<Value>>,
    sends: Mutex<u32>,
}
impl ReviewRemote for Fake {
    fn current(&self, _: &RemoteTarget) -> Result<RemoteTarget> {
        Ok(self.target.clone())
    }
    fn reviews(&self, _: &RemoteTarget) -> Result<Vec<Value>> {
        Ok(self.rows.lock().unwrap().clone())
    }
    fn comments(&self, _: &RemoteTarget, _: &str) -> Result<Vec<Value>> {
        Ok(vec![])
    }
    fn send(&self, p: &PreparedReview) -> SendOutcome {
        *self.sends.lock().unwrap() += 1;
        self.rows.lock().unwrap().push(json!({"id":7,"commit_id":p.target.head,"state":"APPROVED","body":p.summary,"user":{"login":p.target.account}}));
        SendOutcome::Unknown("connection closed after acceptance".into())
    }
}
fn setup() -> (tempfile::TempDir, Arc<Store>, Arc<Fake>, PreparedReview) {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(temp.path()).unwrap());
    let t = RemoteTarget {
        provider: diffz_core::domain::ProviderId::GITHUB,
        repository: RepositoryKey {
            host: "github.com".into(),
            id: 1,
            owner: "o".into(),
            name: "r".into(),
        },
        account: "me".into(),
        pr: 1,
        target_tip: "a".repeat(40),
        comparison_base: "a".repeat(40),
        head: "b".repeat(40),
        open: true,
        draft: false,
        merged: false,
        pending_review: false,
        compare: None,
        entire: None,
    };
    let s = Snapshot::new(
        "p".into(),
        parse_patch(
            b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n",
            ParseLimits::default(),
        )
        .unwrap(),
        Some(t.clone()),
        vec![],
    );
    store.put_snapshot(&s).unwrap();
    let p = PreparedReview::prepare(
        &GithubRules,
        OperationId("op".into()),
        &s,
        vec![],
        Verdict::Approve,
        "".into(),
    )
    .unwrap();
    store.insert_prepared(&p, &GithubRules).unwrap();
    let f = Arc::new(Fake {
        target: t,
        rows: Mutex::new(vec![]),
        sends: Mutex::new(0),
    });
    (temp, store, f, p)
}
#[test]
fn disconnect_is_unknown_and_not_retried() {
    let (_t, s, f, p) = setup();
    let o = Outbox::new(s, Arc::new(GithubRules), f.clone());
    let e = o.publish(p.clone()).unwrap();
    assert_eq!(e.state, OutboxState::UnknownOutcome);
    assert!(o.publish(p.clone()).is_err());
    assert_eq!(*f.sends.lock().unwrap(), 1);
    let e = o.reconcile(&p.id).unwrap();
    assert_eq!(e.state, OutboxState::Confirmed);
    assert_eq!(*f.sends.lock().unwrap(), 1);
}
#[test]
fn numeric_and_string_baselines_exclude_the_same_review() {
    let (_dir, store, remote, p) = setup();
    let outbox = Outbox::new(store, Arc::new(GithubRules), remote.clone());
    *remote.rows.lock().unwrap() = vec![json!({"id":"07"})];
    assert!(outbox.publish(p.clone()).is_err());
    assert_eq!(*remote.sends.lock().unwrap(), 0);
    *remote.rows.lock().unwrap() = vec![json!({"id":"7"}), json!({"id":8})];
    let entry = outbox.publish(p.clone()).unwrap();
    assert_eq!(entry.baseline_review_ids, ["7", "8"]);
    // The fake returns an otherwise matching review with numeric ID 7.
    assert_eq!(
        outbox.reconcile(&p.id).unwrap().state,
        OutboxState::UnknownOutcome
    );
    assert_eq!(*remote.sends.lock().unwrap(), 1);
}

#[test]
fn zero_matching_reviews_remain_unknown() {
    let (_t, s, f, p) = setup();
    let o = Outbox::new(s, Arc::new(GithubRules), f.clone());
    o.publish(p.clone()).unwrap();
    f.rows.lock().unwrap().clear();
    assert_eq!(
        o.reconcile(&p.id).unwrap().state,
        OutboxState::UnknownOutcome
    );
}
#[test]
fn duplicate_matches_do_not_confirm() {
    let (_t, s, f, p) = setup();
    let o = Outbox::new(s, Arc::new(GithubRules), f.clone());
    o.publish(p.clone()).unwrap();
    let mut rows = f.rows.lock().unwrap();
    let mut other = rows[0].clone();
    other["id"] = json!(8);
    rows.push(other);
    drop(rows);
    assert_eq!(
        o.reconcile(&p.id).unwrap().state,
        OutboxState::UnknownOutcome
    );
}
#[test]
fn restart_inflight_becomes_unknown() {
    let (t, s, _f, p) = setup();
    let mut e = s.operation(&p.id).unwrap();
    e.state = OutboxState::InFlight;
    s.transition(&e, &GithubRules).unwrap();
    drop(s);
    let s = Store::open(t.path()).unwrap();
    assert_eq!(
        s.operation(&p.id).unwrap().state,
        OutboxState::UnknownOutcome
    );
}

// Frozen v0.4.2 review-v1 digests. Do not derive these from today's serializer.
fn legacy_row(provider: &ProviderId, state: &str) -> Value {
    let mut target = json!({
        "repository": {"host":"github.com", "id":77, "owner":"demo", "name":"repo"},
        "account":"me", "pr":7, "target_tip":"a".repeat(40),
        "comparison_base":"a".repeat(40), "head":"b".repeat(40),
        "open":true, "draft":false, "pending_review":false
    });
    let fingerprint = if provider.is_github() {
        "69de9e188ec3afedaffdaad0a94250230ef9469ab84296939d7282ae3aaf9cf5"
    } else {
        target["provider"] = json!("GitLab");
        target["repository"]["host"] = json!("gitlab.com");
        "e41a6083ac12c6616fd69441bf1024eb6feecd0a44fa3f1f8e74192e255bcd0c"
    };
    let (baseline, remote_id): (Value, Value) = match state {
        "Prepared" => (json!([]), Value::Null),
        "InFlight" | "Rejected" => (json!([10, 20]), Value::Null),
        _ => (json!([10, 20]), json!(444)),
    };
    json!({
        "prepared": {"id":provider,"snapshot":"snapshot","target":target,"verdict":"Comment",
            "summary":"review","comments":[],"fingerprint":fingerprint},
        "state":state,"baseline_review_ids":baseline,"remote_id":remote_id,"diagnostic":null
    })
}

#[test]
fn v042_numeric_outbox_survives_history_migration_recovery_and_reconciliation() {
    let rules: [Arc<dyn ReviewRules>; 2] = [Arc::new(GithubRules), Arc::new(GitlabRules)];
    for (sql, state, recovered, expected_baseline, expected_remote) in [
        ("prepared", "Prepared", OutboxState::Prepared, &[][..], None),
        (
            "in_flight",
            "InFlight",
            OutboxState::UnknownOutcome,
            &["10", "20"][..],
            None,
        ),
        (
            "confirmed",
            "Confirmed",
            OutboxState::Confirmed,
            &["10", "20"][..],
            Some("444"),
        ),
        (
            "rejected",
            "Rejected",
            OutboxState::Rejected,
            &["10", "20"][..],
            None,
        ),
        (
            "unknown",
            "UnknownOutcome",
            OutboxState::UnknownOutcome,
            &["10", "20"][..],
            Some("444"),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("review.sqlite3");
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA user_version=1;
            CREATE TABLE outbox(id TEXT PRIMARY KEY, state TEXT NOT NULL
            CHECK(state IN ('prepared','in_flight','confirmed','rejected','unknown')),
            data TEXT NOT NULL, updated_at INTEGER NOT NULL DEFAULT (unixepoch()));",
        )
        .unwrap();
        for rule in &rules {
            let row = legacy_row(&rule.id(), state);
            db.execute(
                "INSERT INTO outbox(id,state,data) VALUES(?,?,?)",
                params![rule.id().as_str(), sql, row.to_string()],
            )
            .unwrap();
        }
        drop(db);
        for pass in 0..2 {
            let store = Arc::new(Store::open(dir.path()).unwrap());
            let db = Connection::open(&path).unwrap();
            assert_eq!(
                db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
                    .unwrap(),
                1
            );
            let sends = db
                .query_row("SELECT count(*) FROM github_sends", [], |r| {
                    r.get::<_, i64>(0)
                })
                .unwrap();
            assert_eq!(
                sends,
                i64::from(matches!(sql, "confirmed" | "in_flight" | "unknown"))
            );
            assert_eq!(store.outbox().unwrap().len(), 2);
            for rule in &rules {
                let id = OperationId(rule.id().to_string());
                let entry = store.operation(&id).unwrap();
                assert_eq!(entry.state, recovered);
                assert_eq!(entry.baseline_review_ids, expected_baseline);
                assert_eq!(entry.remote_id.as_deref(), expected_remote);
                assert_eq!(entry.phase, None);
                let p = &entry.prepared;
                assert_eq!(
                    p.fingerprint,
                    legacy_row(&rule.id(), state)["prepared"]["fingerprint"]
                );
                assert!(p.verify(&**rule));
                if pass == 1 && recovered == OutboxState::UnknownOutcome {
                    let row = |id: Value| {
                        json!({"id":id,"commit_id":p.target.head,
                        "state":"COMMENTED","body":"review","user":{"login":"me"},
                        "fingerprint":p.fingerprint})
                    };
                    let (rows, expected_confirmed) = if expected_remote.is_some() {
                        (vec![row(json!(445)), row(json!("444"))], "444")
                    } else {
                        // Baseline ID 20 matches metadata and must be excluded; 445 is the new review.
                        (vec![row(json!(20)), row(json!(445))], "445")
                    };
                    let remote = Arc::new(Fake {
                        target: p.target.clone(),
                        rows: Mutex::new(rows),
                        sends: Mutex::new(0),
                    });
                    let outbox = Outbox::new(store.clone(), rule.clone(), remote.clone());
                    assert_eq!(outbox.reconcile(&id).unwrap().state, OutboxState::Confirmed);
                    assert_eq!(*remote.sends.lock().unwrap(), 0);
                    let saved = store.operation(&id).unwrap();
                    assert_eq!(saved.state, OutboxState::Confirmed);
                    assert_eq!(saved.remote_id.as_deref(), Some(expected_confirmed));
                    assert_eq!(saved.baseline_review_ids, ["10", "20"]);
                    assert!(saved.prepared.verify(&**rule));
                }
            }
        }
    }
}

#[test]
fn stored_review_ids_accept_mixed_formats_and_serialize_only_strings() {
    let mut row = legacy_row(&ProviderId::GITHUB, "Confirmed");
    row["baseline_review_ids"] = json!([10, "20", u64::MAX]);
    let entry: OutboxEntry = serde_json::from_value(row.clone()).unwrap();
    let encoded = serde_json::to_value(entry).unwrap();
    assert_eq!(
        encoded["baseline_review_ids"],
        json!(["10", "20", u64::MAX.to_string()])
    );
    assert_eq!(encoded["remote_id"], "444");
    assert!(encoded.get("phase").is_none());
    for invalid in [
        json!(false),
        json!(1.0),
        json!(-1),
        json!({}),
        json!([]),
        json!(""),
        json!(" "),
    ] {
        let mut bad = row.clone();
        bad["remote_id"] = invalid.clone();
        assert!(serde_json::from_value::<OutboxEntry>(bad).is_err());
        let mut bad = row.clone();
        bad["baseline_review_ids"] = json!([invalid]);
        assert!(serde_json::from_value::<OutboxEntry>(bad).is_err());
    }
}

#[test]
fn numeric_providers_reject_invalid_comment_lookup_ids_before_transport() {
    let writers: [Box<dyn ReviewRemote>; 2] = [
        Box::new(GithubWriter::new(Arc::new(GithubReader::new(
            "unused-gh".into(),
        )))),
        Box::new(GitlabWriter::new(Arc::new(GitlabReader::new(
            "unused-glab".into(),
        )))),
    ];
    for (writer, provider) in writers.iter().zip([ProviderId::GITHUB, ProviderId::GITLAB]) {
        let entry: OutboxEntry = serde_json::from_value(legacy_row(&provider, "Prepared")).unwrap();
        for id in [
            "",
            " ",
            "0",
            "01",
            "-1",
            "+1",
            "1.0",
            "abc",
            "18446744073709551616",
        ] {
            assert_eq!(
                writer
                    .comments(&entry.prepared.target, id)
                    .unwrap_err()
                    .to_string(),
                "invalid numeric review ID"
            );
        }
    }
}

#[test]
fn checkpoint_is_monotonic_and_survives_an_interrupted_send() {
    let (dir, store, _, mut p) = setup();
    p.id = OperationId("phased".into());
    p.fingerprint = p.compute_fingerprint(&GithubRules);
    let requests = ReviewRequests {
        start_payload: r#"{"head": "abc"}"#.into(),
        publish_payload: r#"{"summary": "ok"}"#.into(),
        start_idempotency_key: "start".into(),
        publish_idempotency_key: "publish".into(),
        client_ids: vec![(DraftId("draft".into()), "client".into())],
    };
    let started = OutboxPhase::Review {
        requests: requests.clone(),
        started: Some(StartedReview {
            review_id: "01J05FFFFFFFFFFFFFFFFFFFFF".into(),
            code_version_id: "version".into(),
            max_comments_per_batch: Some(20),
        }),
    };
    assert!(
        store
            .insert_prepared_with_phase(&p, &GithubRules, Some(started.clone()))
            .is_err()
    );
    let mut entry = store
        .insert_prepared_with_phase(
            &p,
            &GithubRules,
            Some(OutboxPhase::Review {
                requests: requests.clone(),
                started: None,
            }),
        )
        .unwrap();
    let initial = entry.phase.clone().unwrap();
    // Opaque non-empty IDs including "0" are valid checkpoint review IDs.
    assert!(initial.can_advance_to(&OutboxPhase::Review {
        requests: requests.clone(),
        started: Some(StartedReview {
            review_id: "0".into(),
            code_version_id: "version".into(),
            max_comments_per_batch: None,
        }),
    }));
    let advance = |p: &PreparedReview, phase| store.update_outbox_phase(p, phase, &GithubRules);
    assert!(advance(&p, started.clone()).is_err());
    entry.state = OutboxState::InFlight;
    entry.baseline_review_ids = vec!["10".into()];
    store.transition(&entry, &GithubRules).unwrap();
    let mut changed = p.clone();
    changed.summary.push('!');
    assert!(advance(&changed, started.clone()).is_err());
    changed.fingerprint = changed.compute_fingerprint(&GithubRules);
    assert!(advance(&changed, started.clone()).is_err());
    changed.id = OperationId("other".into());
    assert!(advance(&changed, started.clone()).is_err());
    let mut altered_requests = requests.clone();
    altered_requests.start_idempotency_key.push('!');
    assert!(
        advance(
            &p,
            OutboxPhase::Review {
                requests: altered_requests,
                started: Some(StartedReview {
                    review_id: "01J05FFFFFFFFFFFFFFFFFFFFF".into(),
                    code_version_id: "version".into(),
                    max_comments_per_batch: Some(20),
                }),
            }
        )
        .is_err()
    );
    assert!(advance(&p, initial.clone()).is_err());
    let checkpoint = advance(&p, started.clone()).unwrap();
    assert_eq!(checkpoint.state, OutboxState::InFlight);
    assert_eq!(checkpoint.baseline_review_ids, ["10"]);
    assert_eq!(checkpoint.phase.as_ref(), Some(&started));
    assert!(advance(&p, initial).is_err());
    assert!(advance(&p, started.clone()).is_err());
    // A stale outcome callback must not erase a successful checkpoint.
    entry.state = OutboxState::UnknownOutcome;
    assert!(store.transition(&entry, &GithubRules).is_err());
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    let recovered = store.operation(&p.id).unwrap();
    assert_eq!(recovered.state, OutboxState::UnknownOutcome);
    assert_eq!(recovered.baseline_review_ids, ["10"]);
    assert_eq!(recovered.phase.as_ref(), Some(&started));
    assert_eq!(recovered.prepared.fingerprint, p.fingerprint);
    assert!(recovered.prepared.verify(&GithubRules));
    assert!(
        store
            .update_outbox_phase(&p, started, &GithubRules)
            .is_err()
    );
    let db = Connection::open(dir.path().join("review.sqlite3")).unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM github_sends", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn standalone_approval_phase_persists_without_review_fields_and_survives_recovery() {
    let (dir, store, _, mut p) = setup();
    p.id = OperationId("approval".into());
    p.verdict = Verdict::Approve;
    p.summary.clear();
    p.fingerprint = p.compute_fingerprint(&GithubRules);

    assert!(
        store
            .insert_prepared_with_phase(
                &p,
                &GithubRules,
                Some(OutboxPhase::Approval {
                    request: ApprovalRequest {
                        payload: " ".into(),
                        expected_head_sha: p.target.head.clone(),
                    },
                }),
            )
            .is_err()
    );
    assert!(
        store
            .insert_prepared_with_phase(
                &p,
                &GithubRules,
                Some(OutboxPhase::Approval {
                    request: ApprovalRequest {
                        payload: r#"{"event":"approve"}"#.into(),
                        expected_head_sha: String::new(),
                    },
                }),
            )
            .is_err()
    );

    let approval_phase = OutboxPhase::Approval {
        request: ApprovalRequest {
            payload: format!(
                r#"{{"event":"approve","expected_head_sha":"{}"}}"#,
                p.target.head
            ),
            expected_head_sha: p.target.head.clone(),
        },
    };
    let mut entry = store
        .insert_prepared_with_phase(&p, &GithubRules, Some(approval_phase.clone()))
        .unwrap();
    assert_eq!(entry.phase.as_ref(), Some(&approval_phase));
    entry.state = OutboxState::InFlight;
    store.transition(&entry, &GithubRules).unwrap();
    // Standalone approval cannot advance into another phase.
    assert!(
        store
            .update_outbox_phase(&p, approval_phase.clone(), &GithubRules)
            .is_err()
    );
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    let recovered = store.operation(&p.id).unwrap();
    assert_eq!(recovered.state, OutboxState::UnknownOutcome);
    assert_eq!(recovered.phase.as_ref(), Some(&approval_phase));
    assert!(recovered.prepared.verify(&GithubRules));
}

#[test]
fn opaque_ids_survive_store_recovery_without_a_transport() {
    let dir = tempfile::tempdir().unwrap();
    drop(Store::open(dir.path()).unwrap());
    let db = Connection::open(dir.path().join("review.sqlite3")).unwrap();
    let mut row = legacy_row(&ProviderId::GITHUB, "Confirmed");
    let id = "0";
    let baseline = "01J05AAAAAAAAAAAAAAAAAAAAA";
    row["prepared"]["target"]["provider"] = json!("Entire");
    row["prepared"]["target"]["repository"]["id"] = json!(0);
    row["state"] = json!("InFlight");
    row["remote_id"] = json!(id);
    row["baseline_review_ids"] = json!([baseline]);
    let mut entry: OutboxEntry = serde_json::from_value(row).unwrap();
    entry.prepared.fingerprint = entry
        .prepared
        .compute_fingerprint(&diffz_adapters::entire::EntireRules);
    db.execute(
        "INSERT INTO outbox(id,state,data) VALUES(?,'in_flight',?)",
        params![entry.prepared.id.0, serde_json::to_string(&entry).unwrap()],
    )
    .unwrap();
    drop(db);
    for _ in 0..2 {
        let store = Store::open(dir.path()).unwrap();
        let saved = store.operation(&entry.prepared.id).unwrap();
        assert_eq!(saved.state, OutboxState::UnknownOutcome);
        assert_eq!(saved.remote_id.as_deref(), Some(id));
        assert_eq!(saved.baseline_review_ids, [baseline]);
    }
}
