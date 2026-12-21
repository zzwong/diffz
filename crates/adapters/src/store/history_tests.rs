use super::*;
use crate::github::{GithubRules, scope::GithubKey};
use diffz_core::patch::{ParseLimits, parse_patch};

fn prepare(store: &Store, label: &str) -> OutboxEntry {
    let t = RemoteTarget {
        provider: ProviderId::GITHUB,
        repository: RepositoryKey {
            host: "github.com".into(),
            id: 77,
            owner: "demo".into(),
            name: "delta".into(),
        },
        account: "demo".into(),
        pr: 7,
        target_tip: "a".repeat(40),
        comparison_base: "a".repeat(40),
        head: label.repeat(40),
        open: true,
        draft: false,
        merged: false,
        pending_review: false,
        compare: None,
        entire: None,
    };
    let patch = parse_patch(
        b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n",
        ParseLimits::default(),
    )
    .unwrap();
    let s = Snapshot::new("change".into(), patch, Some(t), vec![]);
    store.put_snapshot(&s).unwrap();
    let d = Draft {
        id: DraftId(label.into()),
        snapshot: s.id.clone(),
        file: s.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 1,
        line: 1,
        file_level: false,
        body: "note".into(),
        version: 1,
        saved_version: 1,
        published: false,
    };
    store.save_draft(d.clone()).unwrap();
    let p = PreparedReview::prepare(
        &GithubRules,
        OperationId(label.into()),
        &s,
        vec![d],
        Verdict::Comment,
        "review".into(),
    )
    .unwrap();
    store.insert_prepared(&p, &GithubRules).unwrap()
}
fn start(store: &Store, entry: &mut OutboxEntry) {
    entry.state = OutboxState::InFlight;
    store.transition(entry, &GithubRules).unwrap();
}
fn confirm(store: &Store, entry: &mut OutboxEntry, id: u64) -> Result<()> {
    entry.state = OutboxState::Confirmed;
    entry.remote_id = Some(id.to_string());
    store.record_outcome(entry, &GithubRules)
}
fn last(store: &Store, entry: &OutboxEntry) -> Option<String> {
    store
        .github_completion(&GithubKey::new(&entry.prepared.target).unwrap())
        .unwrap()
        .map(|c| c.head.as_str().to_owned())
}
fn legacy(store: &Store) {
    store.db().unwrap().execute_batch("DROP TABLE github_completions; DROP TABLE github_sends; UPDATE outbox SET updated_at=1").unwrap();
}

#[test]
fn send_order_wins_over_preparation_and_callback_order() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut c = prepare(&store, "c");
    let mut b = prepare(&store, "b");
    start(&store, &mut b);
    start(&store, &mut c);
    assert!(last(&store, &b).is_none());
    confirm(&store, &mut c, 102).unwrap();
    confirm(&store, &mut b, 101).unwrap();
    assert!(confirm(&store, &mut b, 101).is_err());
    assert_eq!(last(&store, &b), Some(c.prepared.target.head.clone()));
    let key = GithubKey::new(&c.prepared.target).unwrap();
    for change in 0..4 {
        let mut other = GithubKey::new(&c.prepared.target).unwrap();
        match change {
            0 => other.host = "example.com".into(),
            1 => other.repository += 1,
            2 => other.pr += 1,
            _ => other.reviewer = "other".into(),
        }
        assert!(store.github_completion(&other).unwrap().is_none());
    }
    c.prepared.target.repository.host.make_ascii_uppercase();
    assert_eq!(GithubKey::new(&c.prepared.target).unwrap(), key);
    assert_eq!(
        store
            .db()
            .unwrap()
            .query_row("SELECT count(*) FROM github_completions", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn confirmation_draft_and_event_roll_back_together() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut e = prepare(&store, "b");
    start(&store, &mut e);
    assert!(confirm(&store, &mut e, 0).is_err());
    assert!(store.transition(&e, &GithubRules).is_err());
    store.db().unwrap().execute_batch("CREATE TRIGGER fail_update BEFORE UPDATE ON drafts BEGIN SELECT RAISE(ABORT,'stop'); END;").unwrap();
    assert!(confirm(&store, &mut e, 101).is_err());
    assert!(last(&store, &e).is_none());
    assert_eq!(
        store.operation(&e.prepared.id).unwrap().state,
        OutboxState::InFlight
    );
    assert!(!store.drafts(&e.prepared.snapshot).unwrap()[0].published);
    store
        .db()
        .unwrap()
        .execute_batch("DROP TRIGGER fail_update")
        .unwrap();
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(
        store.operation(&e.prepared.id).unwrap().state,
        OutboxState::UnknownOutcome
    );
    confirm(&store, &mut e, 101).unwrap();
    assert!(store.drafts(&e.prepared.snapshot).unwrap()[0].published);
    assert_eq!(last(&store, &e), Some(e.prepared.target.head));
}

#[test]
fn lone_legacy_inflight_precedes_new_sends_even_when_reconciled_last() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut b = prepare(&store, "b");
    start(&store, &mut b);
    legacy(&store);
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    let mut c = prepare(&store, "c");
    start(&store, &mut c);
    confirm(&store, &mut c, 102).unwrap();
    confirm(&store, &mut b, 101).unwrap();
    assert_eq!(last(&store, &b), Some(c.prepared.target.head));
    assert_eq!(
        store
            .db()
            .unwrap()
            .query_row("SELECT count(*) FROM github_completions", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn migration_does_not_guess_an_order_for_legacy_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let mut b = prepare(&store, "b");
    start(&store, &mut b);
    confirm(&store, &mut b, 100).unwrap();
    let mut c = prepare(&store, "c");
    start(&store, &mut c);
    let mut d = prepare(&store, "d");
    start(&store, &mut d);
    legacy(&store);
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    assert!(last(&store, &b).is_none());
    confirm(&store, &mut d, 102).unwrap();
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    confirm(&store, &mut c, 101).unwrap();
    assert!(last(&store, &b).is_none());
    assert!(
        store
            .outbox()
            .unwrap()
            .iter()
            .all(|e| e.prepared.verify(&GithubRules))
    );
    let mut e = prepare(&store, "e");
    start(&store, &mut e);
    confirm(&store, &mut e, 103).unwrap();
    assert_eq!(last(&store, &b), Some(e.prepared.target.head));
    assert_eq!(
        store
            .db()
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
