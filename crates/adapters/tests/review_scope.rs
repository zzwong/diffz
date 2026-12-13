#![cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;
use diffz_adapters::{
    github::{GithubProvider, GithubReader},
    service::Services,
};
use diffz_core::{
    commits::empty_tree,
    domain::*,
    patch::ContentKind,
    provider::*,
    review::*,
    scope::{Unavailable::*, *},
};
use rusqlite::Connection;
use std::{fs, path::PathBuf, process::Command, sync::Arc};

struct Fixture {
    dir: tempfile::TempDir,
    ids: serde_json::Value,
}
impl Fixture {
    fn new(fmt: &str) -> Self {
        Self::setup(fmt, &[])
    }
    fn setup(fmt: &str, options: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let gh = dir.path().join("gh");
        fake_cli::write_executable(&gh, include_str!("support/fake_scope.py"));
        assert!(
            Command::new(gh)
                .args(["setup", fmt])
                .args(options)
                .status()
                .unwrap()
                .success()
        );
        let ids = serde_json::from_slice(&fs::read(dir.path().join("ids")).unwrap()).unwrap();
        Self { dir, ids }
    }
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn set(&self, name: &str, value: &str) {
        fs::write(self.path(name), value).unwrap()
    }
    fn calls(&self) -> String {
        fs::read_to_string(self.path("calls")).unwrap()
    }
    fn services(&self, writes: bool) -> Services {
        let mut s = Services::new(&self.path("state"), writes).unwrap();
        s.register(
            Arc::new(GithubProvider::new(Some(Arc::new(GithubReader::new(
                self.path("gh"),
            ))))),
            writes,
        );
        s
    }
    fn oid(&self, name: &str) -> Oid {
        Oid::parse(self.ids[name].as_str().unwrap()).unwrap()
    }
    fn range(&self, l: &str, h: &str) -> ReviewScope {
        ReviewScope::Range {
            from: self.oid(l),
            to: self.oid(h),
        }
    }
    fn pr(&self, s: &Services, head: &str) -> Snapshot {
        self.set("head", head);
        s.open(pr(), cancel()).unwrap().snapshot
    }
    fn local(&self, s: &Services, base: &str, head: &str) -> Snapshot {
        s.open(
            OpenRequest::LocalGit {
                root: self.path("repo"),
                base: base.into(),
                head: head.into(),
            },
            cancel(),
        )
        .unwrap()
        .snapshot
    }
    fn git(&self, args: &[&str]) {
        assert!(
            Command::new("git")
                .current_dir(self.path("repo"))
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    fn db(&self) -> Connection {
        Connection::open(self.path("state/review.sqlite3")).unwrap()
    }
}
fn cancel() -> Cancellation {
    Cancellation::default()
}
fn pr() -> OpenRequest {
    OpenRequest::Remote {
        provider: ProviderId::GITHUB,
        address: "demo/delta#7".into(),
    }
}
fn draft(snapshot: &Snapshot) -> Draft {
    Draft {
        id: DraftId("comment".into()),
        snapshot: snapshot.id.clone(),
        file: snapshot.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 1,
        line: 1,
        file_level: false,
        body: "saved text".into(),
        version: 1,
        saved_version: 1,
        published: false,
    }
}
fn publish(s: &Services, shot: &Snapshot, verdict: Verdict) -> OutboxEntry {
    let p = s
        .prepare(&shot.id, vec![], verdict, "review".into())
        .unwrap();
    s.publish(p).unwrap()
}
fn since(s: &Services, shot: &Snapshot) -> Completion {
    s.scope_options(shot, cancel()).unwrap().since.unwrap()
}
fn names(s: &Services, shot: &Snapshot, request: ReviewScope) -> Vec<String> {
    let result = s.compare_scope(shot, request, cancel()).unwrap().unwrap();
    assert_eq!(result.source, shot.id);
    result
        .patch
        .files
        .iter()
        .map(|f| f.display_path())
        .collect()
}
fn done(s: &Services, shot: &Snapshot, expected: Option<Completion>) -> ScopeResult<()> {
    s.local_review(shot, LocalAction::Done { expected }, cancel())
}

#[test]
fn confirmed_heads_survive_preview_lost_response_reconciliation_and_pruning() {
    let f = Fixture::new("sha1");
    let s = f.services(true);
    let b = f.pr(&s, "B");
    assert_eq!(
        s.scope_options(&b, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    assert_eq!(
        publish(&s, &b, Verdict::Approve).state,
        OutboxState::Confirmed
    );
    f.set("head", "C");
    let preview = s.preview(pr(), cancel()).unwrap().snapshot;
    let first = since(&s, &preview);
    assert_eq!(first.head, f.oid("B"));
    assert_eq!(
        names(&s, &preview, ReviewScope::Since(first.clone())),
        ["later"]
    );
    assert_eq!(s.recent().unwrap().len(), 1);
    let c = f.pr(&s, "C");
    f.set("fault", "lost");
    let lost = publish(&s, &c, Verdict::RequestChanges);
    assert_eq!(lost.state, OutboxState::UnknownOutcome);
    let again = s
        .prepare(&c.id, vec![], Verdict::Comment, "other".into())
        .unwrap();
    assert!(s.publish(again).is_err());
    drop(s);
    let s = f.services(false);
    let d = f.pr(&s, "D");
    let mut view = SavedView {
        revision: 2,
        review_summary: "unsent".into(),
        ..Default::default()
    };
    view.preferences
        .viewed
        .insert(d.patch.files[0].id.0.clone(), true);
    s.save_view(&d.id, view).unwrap();
    s.save_draft(draft(&d)).unwrap();
    assert_eq!(since(&s, &d), first);
    for fault in ["account", "id", "number", "route"] {
        f.set("fault", fault);
        assert!(s.reconcile(lost.prepared.id.clone()).is_err(), "{fault}");
        assert_eq!(s.scope_options(&d, cancel()).unwrap_err(), Changed);
    }
    f.set("fault", "closed");
    for _ in 0..2 {
        assert_eq!(
            s.reconcile(lost.prepared.id.clone()).unwrap().state,
            OutboxState::Confirmed
        );
    }
    assert_eq!(f.calls().matches("POST ").count(), 2);
    let second = since(&s, &d);
    assert_eq!(second.head, f.oid("C"));
    assert!(first.sequence < second.sequence);
    assert_eq!(
        s.compare_scope(&d, ReviewScope::Since(first), cancel())
            .unwrap_err(),
        Stale
    );
    let db = f.db();
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = version();
    assert_eq!(names(&s, &d, ReviewScope::Since(second.clone())), ["last"]);
    assert_eq!(names(&s, &d, f.range("B", "D")), ["last", "later"]);
    assert!(
        s.compare_scope(&d, ReviewScope::Everything, cancel())
            .unwrap()
            .is_none()
    );
    assert_eq!(before, version());
    drop(s);
    let store = diffz_adapters::store::Store::open(&f.path("state")).unwrap();
    assert!(store.prune(0).unwrap() > 0);
    assert!(store.snapshot(&b.id).is_err());
    assert_eq!(store.view(&d.id).unwrap().review_summary, "unsent");
    assert!(!store.drafts(&d.id).unwrap()[0].published);
    drop(store);
    let s = f.services(false);
    assert_eq!(since(&s, &d), second);
    assert_eq!(s.recent().unwrap()[0].reviewed_files, 1);
}

#[test]
fn only_verified_submissions_advance_the_head_and_a_partial_list_does_not_disable_since() {
    let f = Fixture::new("sha1");
    let s = f.services(true);
    let b = f.pr(&s, "B");
    f.set("fault", "reject");
    assert_eq!(
        publish(&s, &b, Verdict::Comment).state,
        OutboxState::Rejected
    );
    assert_eq!(
        s.scope_options(&b, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    f.set("fault", "");
    assert_eq!(
        publish(&s, &b, Verdict::Comment).state,
        OutboxState::Confirmed
    );
    let c = f.pr(&s, "C");
    assert_eq!(
        publish(&s, &c, Verdict::RequestChanges).state,
        OutboxState::Confirmed
    );
    let latest = since(&s, &c);
    assert_eq!(latest.head, f.oid("C"));
    assert!(names(&s, &c, ReviewScope::Since(latest.clone())).is_empty());
    let d = f.pr(&s, "D");
    f.set("fault", "unverified");
    assert_eq!(
        publish(&s, &d, Verdict::Approve).state,
        OutboxState::UnknownOutcome
    );
    f.set("fault", "partial");
    let options = s.scope_options(&d, cancel()).unwrap();
    assert_eq!(options.since, Ok(latest.clone()));
    assert_eq!(options.commits, Err(Incomplete));
    assert_eq!(names(&s, &d, ReviewScope::Since(latest)), ["last"]);
}

fn switched_repository(on_post: bool) {
    let f = Fixture::new("sha1");
    let s = f.services(true);
    let b = f.pr(&s, "B");
    let note = draft(&b);
    s.save_draft(note.clone()).unwrap();
    let p = s
        .prepare(&b.id, vec![note], Verdict::Approve, "review".into())
        .unwrap();
    f.set("fault", if on_post { "moved after post" } else { "lost" });
    let result = s.publish(p.clone()).unwrap();
    assert_eq!(result.state, OutboxState::UnknownOutcome);
    if !on_post {
        f.set("reviews", "[]");
        f.set("fault", "reassigned");
        assert!(s.reconcile(p.id.clone()).is_err());
        assert!(f.calls().contains("/reviews/444/comments"));
    }
    f.set("fault", "");
    assert_eq!(s.outbox().unwrap()[0].state, OutboxState::UnknownOutcome);
    assert_eq!(
        s.scope_options(&b, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    assert!(s.publish(p).is_err());
    assert_eq!(f.calls().matches("POST ").count(), 1);
    drop(s);
    let store = diffz_adapters::store::Store::open(&f.path("state")).unwrap();
    assert!(!store.drafts(&b.id).unwrap()[0].published);
}

#[test]
fn reconciliation_rechecks_identity_after_matching_comments() {
    switched_repository(false);
}

#[test]
fn accepted_response_rechecks_identity_after_matching_comments() {
    switched_repository(true);
}

#[test]
fn contradictory_commit_evidence_stops_before_the_diff() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let d = f.pr(&s, "D");
    let mut failures = vec![];
    for fault in [
        "false empty",
        "base tree",
        "base parents",
        "head tree",
        "head parents",
    ] {
        f.set("fault", fault);
        f.set("calls", "");
        let result = s.compare_scope(&d, f.range("B", "C"), cancel());
        if !matches!(result, Err(Changed)) || f.calls().contains(" diff") {
            failures.push((fault, result.err(), f.calls()));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn since_rejects_conflicting_trees_without_requiring_a_complete_picker() {
    let f = Fixture::new("sha1");
    let s = f.services(true);
    let b = f.pr(&s, "B");
    assert_eq!(
        publish(&s, &b, Verdict::Approve).state,
        OutboxState::Confirmed
    );
    let c = f.pr(&s, "C");
    let first = since(&s, &c);
    f.set("fault", "false empty");
    f.set("calls", "");
    let options = s.scope_options(&c, cancel()).unwrap();
    let pair = s.compare_scope(&c, ReviewScope::Since(first.clone()), cancel());
    assert_eq!(
        (options.since.err(), pair.err()),
        (Some(Changed), Some(Changed))
    );
    assert!(!f.calls().contains(" diff"));
    f.set("fault", "partial");
    assert_eq!(names(&s, &c, ReviewScope::Since(first)), ["later"]);
}

#[test]
fn since_checks_readable_facts_even_when_the_picker_is_incomplete() {
    let f = Fixture::new("sha1");
    let s = f.services(true);
    let b = f.pr(&s, "B");
    assert_eq!(
        publish(&s, &b, Verdict::Approve).state,
        OutboxState::Confirmed
    );
    let c = f.pr(&s, "C");
    let m = f.pr(&s, "M");
    let first = since(&s, &c);
    let request = ReviewScope::Since(first.clone());
    for fault in ["tail", "tail page", "absent"] {
        f.set("fault", fault);
        let options = s.scope_options(&c, cancel()).unwrap();
        assert_eq!(options.commits, Err(Incomplete));
        assert_eq!(options.since, Ok(first.clone()));
        assert_eq!(names(&s, &c, request.clone()), ["later"]);
    }
    f.set("fault", "tail");
    assert_eq!(names(&s, &m, request.clone()), ["last", "later", "side"]);
    let mut failures = vec![];
    for (shot, fault) in [
        (&c, "tail false empty"),
        (&c, "tail page false empty"),
        (&c, "tail tree only"),
        (&c, "tail parents only"),
        (&m, "tail reversed parents"),
    ] {
        f.set("fault", fault);
        f.set("calls", "");
        let options = s.scope_options(shot, cancel()).unwrap();
        assert_eq!(options.commits, Err(Incomplete));
        let result = s.compare_scope(shot, request.clone(), cancel());
        if options.since != Err(Changed)
            || !matches!(result, Err(Changed))
            || f.calls().contains(" diff")
        {
            failures.push((fault, options.since, result.err(), f.calls()));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn exact_range_checks_the_diff_against_the_original_listing() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let c = f.pr(&s, "C");
    let request = f.range("A", "C");
    f.set("calls", "");
    assert_eq!(names(&s, &c, request.clone()), ["already", "later"]);
    assert_eq!(f.calls().matches("/compare/").count(), 2);
    let mut failures = vec![];
    for fault in ["drop later", "drop first"] {
        f.set("fault", fault);
        f.set("calls", "");
        let result = s.compare_scope(&c, request.clone(), cancel());
        if !matches!(result, Err(Unverified)) || f.calls().matches("/compare/").count() != 2 {
            failures.push((
                fault,
                result.map(|p| p.unwrap().patch.files.len()),
                f.calls(),
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn since_and_picker_share_one_response_for_identical_endpoints() {
    let f = Fixture::new("sha1");
    let s = f.services(true);
    let a = f.pr(&s, "A");
    assert_eq!(
        publish(&s, &a, Verdict::Approve).state,
        OutboxState::Confirmed
    );
    let c = f.pr(&s, "C");
    f.set("calls", "");
    let options = s.scope_options(&c, cancel()).unwrap();
    assert_eq!(options.commits.unwrap().len(), 2);
    assert_eq!(f.calls().matches("/compare/").count(), 1);
    let request = ReviewScope::Since(options.since.unwrap());
    f.set("calls", "");
    assert_eq!(names(&s, &c, request.clone()), ["already", "later"]);
    assert_eq!(f.calls().matches("/compare/").count(), 2);
    f.set("fault", "drop later");
    f.set("calls", "");
    assert_eq!(
        s.compare_scope(&c, request, cancel()).unwrap_err(),
        Unverified
    );
}

#[test]
fn scoped_text_checks_modes_line_endings_and_complete_blob_contents() {
    for fmt in ["sha1", "sha256"] {
        let f = Fixture::new(fmt);
        let s = f.services(false);
        let c = f.pr(&s, "C");
        let h = f.pr(&s, "H");
        assert_eq!(
            names(&s, &h, f.range("G", "H")),
            ["added", "changed", "removed", "seed"]
        );
        let mut failures = vec![];
        for (shot, l, r, fault) in [
            (&c, "B", "C", "wrong mode"),
            (&c, "B", "C", "early eof"),
            (&c, "B", "C", "wrong addition"),
            (&h, "G", "H", "wrong deletion"),
            (&h, "G", "H", "early new eof"),
        ] {
            f.set("fault", fault);
            let result = s.compare_scope(shot, f.range(l, r), cancel());
            if !matches!(result, Err(Unverified)) {
                failures.push((fault, result.err()));
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }
}

#[test]
fn exact_pairs_or_refusal_never_a_substitute_or_a_per_file_fallback() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let m = f.pr(&s, "M");
    let options = s.scope_options(&m, cancel()).unwrap();
    assert_eq!(options.single_commit(&f.oid("M")), Ok(f.range("D", "M")));
    for (l, h, paths) in [
        ("D", "M", vec!["side"]),
        ("X", "M", vec!["already", "last", "later"]),
    ] {
        assert_eq!(names(&s, &m, f.range(l, h)), paths);
    }
    assert_eq!(
        s.compare_scope(&m, f.range("D", "X"), cancel())
            .unwrap_err(),
        NotAncestor
    );
    let end = f.pr(&s, "F");
    assert!(names(&s, &end, f.range("D", "E")).is_empty());
    assert_eq!(
        names(&s, &end, f.range("E", "F")),
        ["empty", "later", "moved", "picture"]
    );
    f.set("fault", "rename");
    assert_eq!(
        s.compare_scope(&end, f.range("E", "F"), cancel())
            .unwrap_err(),
        Unverified
    );
    for fault in [
        "identity moved",
        "missing parent",
        "wrong parent",
        "duplicate",
        "tree",
        "blob",
        "size",
        "inaccessible",
        "wrong head",
        "wrong base",
        "wrong merge",
        "zero",
        "cap",
        "count",
        "missing text",
        "exit",
        "path",
        "status",
        "text",
        "406",
        "broken",
    ] {
        f.set("fault", fault);
        f.set("calls", "");
        assert!(
            s.compare_scope(&m, f.range("B", "C"), cancel()).is_err(),
            "{fault}"
        );
        let calls = f.calls();
        assert!(!calls.contains("/files"));
        let asked = matches!(fault, "path" | "blob" | "text" | "406" | "broken");
        assert_eq!(
            calls.matches(" diff").count(),
            usize::from(asked),
            "{fault}: {calls}"
        );
        if asked {
            assert!(calls.contains(&format!(
                "/compare/{}...{} diff",
                f.oid("B").as_str(),
                f.oid("C").as_str()
            )));
        }
    }
    f.set("calls", "");
    let token = cancel();
    token.cancel();
    assert_eq!(
        s.compare_scope(&m, f.range("B", "C"), token).unwrap_err(),
        Cancelled
    );
    assert!(f.calls().is_empty());
    f.set("fault", "block");
    std::thread::scope(|threads| {
        let stop = cancel();
        let signal = stop.clone();
        let read = threads.spawn(|| s.compare_scope(&m, f.range("B", "C"), signal));
        let start = std::time::Instant::now();
        while !f.path("waiting").exists() && start.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(10))
        }
        stop.cancel();
        assert_eq!(read.join().unwrap().unwrap_err(), Cancelled);
        assert!(f.path("waiting").exists());
    });
    assert!(!f.calls().contains(" diff"));
}

#[test]
fn unsupported_sources_missing_keys_and_rewritten_heads_have_distinct_reasons() {
    let f = Fixture::new("sha1");
    let s = f.services(true);
    let b = f.pr(&s, "B");
    assert_eq!(
        publish(&s, &b, Verdict::Approve).state,
        OutboxState::Confirmed
    );
    let r = f.pr(&s, "R");
    f.set("calls", "");
    let options = s.scope_options(&r, cancel()).unwrap();
    assert_eq!(options.since, Err(NotAncestor));
    assert!(options.commits.is_ok());
    assert_eq!(done(&s, &r, None), Err(Unsupported));
    assert!(!f.calls().contains(" diff"));
    for kind in 0..8 {
        let mut t = b.remote.clone().unwrap();
        match kind {
            0 => t.pr = 0,
            1 => t.account.clear(),
            2 => t.repository.id = 0,
            3 => t.repository.host.clear(),
            4 => t.repository.owner = "../other".into(),
            5 => t.provider = ProviderId::GITLAB,
            6 => {
                t.compare = Some(CompareRefs {
                    base: "A".into(),
                    head: "B".into(),
                    direct: false,
                })
            }
            _ => t.provider = ProviderId::ENTIRE,
        }
        let invalid = Snapshot::new("same".into(), b.patch.clone(), Some(t), vec![]);
        assert_eq!(
            s.scope_options(&invalid, cancel()).unwrap_err(),
            if kind < 5 {
                MissingIdentity
            } else {
                Unsupported
            }
        );
    }
    let patch = Snapshot::new("local".into(), b.patch.clone(), None, vec![]);
    assert_eq!(s.scope_options(&patch, cancel()).unwrap_err(), Unsupported);
    for capture in [LocalCapture::Staged, LocalCapture::WorkingTree] {
        let mut local = f.local(&s, "A", "B");
        local.local.as_mut().unwrap().capture = capture;
        assert_eq!(done(&s, &local, None), Err(Unsupported));
    }
    for oid in ["HEAD", "--all", "HEAD~1", "e720152", &"0".repeat(40)] {
        assert!(Oid::parse(oid).is_err());
    }
}

#[test]
fn local_chains_need_an_explicit_link_and_a_current_tip() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let preview = s
        .preview(
            OpenRequest::LocalGit {
                root: f.path("repo"),
                base: "A".into(),
                head: "B".into(),
            },
            cancel(),
        )
        .unwrap()
        .snapshot;
    assert_eq!(done(&s, &preview, None), Err(Stale));
    let b = f.local(&s, "A", "B");
    done(&s, &b, None).unwrap();
    assert_eq!(done(&s, &b, None), Err(Stale));
    let first = since(&s, &b);
    let r = f.local(&s, "A", "R");
    let link =
        |shot: &Snapshot| s.local_review(shot, LocalAction::Continue(first.clone()), cancel());
    assert_eq!(link(&r), Err(NotAncestor));
    assert_eq!(
        s.scope_options(&r, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    let other = f.local(&s, "B", "D");
    assert_eq!(link(&other), Err(Stale));
    let c = f.local(&s, "A", "C");
    let mut d = f.local(&s, "A", "D");
    assert_eq!(
        s.scope_options(&d, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    link(&c).unwrap();
    link(&d).unwrap();
    d.overview.commits.as_mut().unwrap().truncated = true;
    d.local_head = None;
    let choices = s.scope_options(&d, cancel()).unwrap();
    assert_eq!(choices.commits, Err(Incomplete));
    assert_eq!(choices.since, Ok(first.clone()));
    assert_eq!(
        names(&s, &d, ReviewScope::Since(first.clone())),
        ["last", "later"]
    );
    done(&s, &c, Some(first.clone())).unwrap();
    assert_eq!(done(&s, &d, Some(first)), Err(Stale));
    drop(s);
    let s = f.services(false);
    let second = since(&s, &d);
    assert_eq!(second.head, f.oid("C"));
    assert_eq!(names(&s, &d, ReviewScope::Since(second.clone())), ["last"]);
    done(&s, &d, Some(second)).unwrap();
    assert!(names(&s, &d, ReviewScope::Since(since(&s, &d))).is_empty());
    assert_eq!(
        s.scope_options(&c, cancel()).unwrap().since,
        Err(NotAncestor)
    );
    assert!(s.outbox().unwrap().is_empty());
}

fn check_capture_settings(
    prior: &str,
    head: &str,
    path: &str,
    settings: &str,
    content: ContentKind,
    completion: ScopeResult<()>,
) {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let first = f.local(&s, "A", prior);
    done(&s, &first, None).unwrap();
    let tip = since(&s, &first);
    let range = f.range(prior, head);
    let plain = f.local(&s, "A", head);
    let expected = s
        .compare_scope(&plain, range.clone(), cancel())
        .unwrap()
        .unwrap()
        .patch;

    if path == "attributes" {
        assert!(
            Command::new("git")
                .current_dir(f.path("repo"))
                .args(["config", "core.attributesFile"])
                .arg(f.path(path))
                .status()
                .unwrap()
                .success()
        );
    }
    f.set(path, settings);
    let captured = f.local(&s, "A", head);
    assert_ne!(plain.id, captured.id);
    assert!(
        !captured
            .patch
            .files
            .iter()
            .any(|file| file.display_path() == "sub")
    );
    let later = captured
        .patch
        .files
        .iter()
        .find(|file| file.display_path() == "later")
        .unwrap();
    assert_eq!(later.content, content);
    drop(s);

    fs::remove_file(f.path(path)).unwrap();
    let s = f.services(false);
    let saved = s
        .open(OpenRequest::Resume(captured.id), cancel())
        .unwrap()
        .snapshot;
    let link = || s.local_review(&saved, LocalAction::Continue(tip.clone()), cancel());
    assert_eq!(link(), Err(ComparisonMismatch));
    assert_eq!(done(&s, &saved, None), Err(ComparisonMismatch));
    let local = s.scope_options(&saved, cancel()).unwrap().local.unwrap();
    assert_eq!(local.linked, None);
    assert_eq!(local.choices, std::slice::from_ref(&tip));

    f.set(path, settings);
    link().unwrap();
    for request in [range, ReviewScope::Since(tip.clone())] {
        let result = s.compare_scope(&saved, request, cancel()).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(&*result.patch).unwrap(),
            serde_json::to_value(&*expected).unwrap()
        );
    }
    assert_eq!(done(&s, &saved, Some(tip.clone())), completion);
    drop(s);
    let s = f.services(false);
    if completion.is_ok() {
        assert_eq!(since(&s, &saved).head, f.oid(head));
    } else {
        assert_eq!(since(&s, &saved), tip);
        fs::remove_file(f.path(path)).unwrap();
        assert_eq!(done(&s, &saved, Some(tip.clone())), Err(ComparisonMismatch));
        let visible = f.local(&s, "A", head);
        assert_eq!(since(&s, &visible), tip);
        done(&s, &visible, Some(tip)).unwrap();
        assert_eq!(since(&s, &visible).head, f.oid(head));
    }
}

#[test]
fn continue_links_but_done_cannot_advance_over_an_ignored_submodule() {
    let advice = HiddenSubmodule.to_string();
    for setting in [
        "diff.ignoreSubmodules",
        "submodule.<name>.ignore",
        "Done Anyway…",
    ] {
        assert!(advice.contains(setting));
    }
    check_capture_settings(
        "J",
        "K",
        "repo/.gitmodules",
        "[submodule \"sub\"]\npath = sub\nignore = all\n",
        ContentKind::Text,
        Err(HiddenSubmodule),
    );
}

#[test]
fn continue_and_done_match_worktree_attributes_at_capture() {
    check_capture_settings(
        "B",
        "T",
        "repo/.gitattributes",
        "later -diff\n",
        ContentKind::Binary,
        Ok(()),
    );
}

#[test]
fn configured_attributes_apply_to_continue_and_done_but_not_range_or_since() {
    check_capture_settings(
        "B",
        "C",
        "attributes",
        "later -diff\n",
        ContentKind::Binary,
        Ok(()),
    );
}

#[test]
fn done_refuses_hidden_added_modified_and_deleted_gitlinks() {
    let f = Fixture::new("sha1");
    f.git(&["config", "diff.ignoreSubmodules", "all"]);
    for (base, head, visible) in [("K", "L", 0), ("A", "J", 1), ("L", "N", 0)] {
        let s = f.services(false);
        let shot = f.local(&s, base, head);
        assert_eq!(shot.patch.files.len(), visible);
        let range = names(&s, &shot, f.range(base, head));
        assert_eq!(range.len(), visible + 1);
        assert_eq!(range[visible], "sub");
        assert_eq!(done(&s, &shot, None), Err(HiddenSubmodule));
        drop(s);
        let s = f.services(false);
        let saved = s.open(OpenRequest::Resume(shot.id), cancel()).unwrap();
        let local = s
            .scope_options(&saved.snapshot, cancel())
            .unwrap()
            .local
            .unwrap();
        assert!(local.linked.is_none() && local.choices.is_empty());
    }
    let s = f.services(false);
    done(&s, &f.local(&s, "B", "C"), None).unwrap();
}

#[test]
fn one_visible_gitlink_does_not_cover_a_hidden_change_to_the_same_object() {
    let f = Fixture::new("sha256");
    let s = f.services(false);
    f.set(
        "repo/.gitmodules",
        "[submodule \"sub\"]\npath = sub\nignore = all\n",
    );
    let shot = f.local(&s, "J", "P");
    assert_eq!(shot.patch.files.len(), 2);
    assert_eq!(shot.patch.files[1].display_path(), "other");
    assert_eq!(shot.patch.files[1].content, ContentKind::Submodule);
    assert_eq!(done(&s, &shot, None), Err(HiddenSubmodule));
    fs::remove_file(f.path("repo/.gitmodules")).unwrap();
    let visible = f.local(&s, "J", "P");
    done(&s, &visible, None).unwrap();
}

#[test]
fn done_cannot_skip_a_link_removed_since_the_last_completion() {
    let f = Fixture::new("sha1");
    // The link exists only at the prior head. In W a regular file moves to its path.
    for (base, prior, head) in [("A", "L", "N"), ("N", "V", "W")] {
        let s = f.services(false);
        let first = f.local(&s, base, prior);
        done(&s, &first, None).unwrap();
        let tip = since(&s, &first);
        let next = f.local(&s, base, head);
        s.local_review(&next, LocalAction::Continue(tip.clone()), cancel())
            .unwrap();
        let delta = s
            .compare_scope(&next, ReviewScope::Since(tip.clone()), cancel())
            .unwrap()
            .unwrap();
        assert!(
            delta
                .patch
                .files
                .iter()
                .any(|file| file.content == ContentKind::Submodule)
        );
        assert_eq!(
            done(&s, &next, Some(tip.clone())),
            Err(HiddenSinceCompletion)
        );
        drop(s);
        assert_eq!(since(&f.services(false), &next), tip);
    }
}

fn refused(s: &Services, shot: &Snapshot, expected: Option<Completion>) -> Arc<LocalDisclosure> {
    match s
        .try_local_review(shot, LocalAction::Done { expected }, cancel())
        .unwrap()
    {
        LocalOutcome::Refused(evidence) => evidence,
        LocalOutcome::Saved => panic!("advanced over a hidden pointer"),
    }
}

#[test]
fn reviewing_a_reversion_or_masked_update_advances_only_the_chosen_chain_once() {
    for (prior, head, count) in [("K", "Reverted", 1), ("Both", "Masked", 2)] {
        for linked in [false, true] {
            let f = Fixture::setup("sha256", &["renames"]);
            let s = f.services(false);
            let first = f.local(&s, "J", prior);
            done(&s, &first, None).unwrap();
            let tip = since(&s, &first);
            let next = f.local(&s, "J", head);
            assert_eq!(done(&s, &next, None), Err(HiddenSinceCompletion));
            let unlinked = refused(&s, &next, None);
            if linked {
                s.local_review(&next, LocalAction::Continue(tip.clone()), cancel())
                    .unwrap();
                assert_eq!(
                    s.local_review(&next, LocalAction::Acknowledge(unlinked), cancel()),
                    Err(Stale)
                );
            }
            let seen = refused(&s, &next, linked.then_some(tip.clone()));
            assert_eq!(seen.changes.len(), count);
            let row = &seen.changes[0];
            assert_eq!(
                row.path,
                if count == 1 {
                    b"sub".as_slice()
                } else {
                    b"other"
                }
            );
            assert_eq!(row.prior.as_ref(), Some(&tip));
            assert_eq!(row.before, Some(f.oid("C")));
            assert_eq!(row.after, Some(f.oid("B")));
            if count == 2 {
                assert_eq!(seen.changes[1].path, b"sub");
                assert!(seen.changes[1].after.is_none());
            }
            let mut partial = seen.clone();
            Arc::make_mut(&mut partial).changes.pop();
            assert_eq!(
                s.local_review(&next, LocalAction::Acknowledge(partial), cancel()),
                Err(Stale)
            );
            let ack = LocalAction::Acknowledge(seen);
            let stopped = cancel();
            stopped.cancel();
            assert_eq!(s.local_review(&next, ack.clone(), stopped), Err(Cancelled));
            assert_eq!(
                s.scope_options(&next, cancel()).unwrap().since.ok(),
                linked.then_some(tip)
            );
            s.local_review(&next, ack.clone(), cancel()).unwrap();
            assert_eq!(s.local_review(&next, ack, cancel()), Err(Stale));
            drop(s);
            let s = f.services(false);
            let saved = s
                .open(OpenRequest::Resume(next.id), cancel())
                .unwrap()
                .snapshot;
            let now = since(&s, &saved);
            assert_eq!(now.head, f.oid(head));
            assert!(names(&s, &saved, ReviewScope::Since(now)).is_empty());
            let (events,chains):(i64,i64)=f.db().query_row("SELECT count(*), count(distinct coalesce(chain,sequence)) FROM local_completions",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
            assert_eq!((events, chains), (2, if linked { 1 } else { 2 }));
        }
    }
}

#[test]
fn a_linked_acknowledgment_cannot_follow_a_concurrent_advance() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let first = f.local(&s, "A", "K");
    let middle = f.local(&s, "A", "L");
    let next = f.local(&s, "A", "N");
    done(&s, &first, None).unwrap();
    let tip = since(&s, &first);
    for shot in [&middle, &next] {
        s.local_review(shot, LocalAction::Continue(tip.clone()), cancel())
            .unwrap();
    }
    let seen = refused(&s, &next, Some(tip.clone()));
    done(&s, &middle, Some(tip)).unwrap();
    assert_eq!(
        s.local_review(&next, LocalAction::Acknowledge(seen), cancel()),
        Err(Stale)
    );
    drop(s);
    let s = f.services(false);
    let prior = since(&s, &next);
    assert_eq!(prior.head, f.oid("L"));
    let fresh = refused(&s, &next, Some(prior));
    assert_eq!(fresh.changes[0].before, Some(f.oid("D")));
    s.local_review(&next, LocalAction::Acknowledge(fresh), cancel())
        .unwrap();
    drop(s);
    assert_eq!(since(&f.services(false), &next).head, f.oid("N"));
}

#[test]
fn skipped_continue_checks_all_ancestors_even_behind_a_newer_sibling() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let next = f.local(&s, "A", "N");
    let k = f.local(&s, "A", "K");
    done(&s, &k, None).unwrap();
    let one = refused(&s, &next, None);
    for head in ["L", "P"] {
        done(&s, &f.local(&s, "A", head), None).unwrap();
    }
    assert_eq!(
        s.local_review(&next, LocalAction::Acknowledge(one), cancel()),
        Err(Stale)
    );
    let both = refused(&s, &next, None);
    assert_eq!(both.tips.len(), 3);
    assert_eq!(both.changes.len(), 2);
    for (row, prior) in both.changes.iter().zip(["K", "L"]) {
        assert_eq!(row.prior.as_ref().unwrap().head, f.oid(prior));
        assert_eq!(row.path, b"sub");
        assert!(row.after.is_none());
    }
    // A sibling with no shared review tip still starts its own review.
    done(&s, &f.local(&s, "A", "X"), None).unwrap();
    assert_eq!(
        s.local_review(&next, LocalAction::Acknowledge(both), cancel()),
        Err(Stale)
    );
    let current = refused(&s, &next, None);
    s.local_review(&next, LocalAction::Acknowledge(current), cancel())
        .unwrap();
    drop(s);
    assert_eq!(since(&f.services(false), &next).head, f.oid("N"));
}

#[test]
fn a_pruned_tip_blocks_continue_but_not_a_separate_review_or_a_live_reversion() {
    let f = Fixture::setup("sha1", &["renames"]);
    let s = f.services(false);
    let old = f.local(&s, "J", "P");
    done(&s, &old, None).unwrap();
    let tip = since(&s, &old);
    let live = f.local(&s, "J", "K");
    done(&s, &live, None).unwrap();
    drop(s);

    f.git(&["update-ref", "refs/heads/P", "K"]);
    f.git(&["reflog", "expire", "--expire=now", "--all"]);
    f.git(&["gc", "--prune=now", "--quiet"]);
    let s = f.services(false);
    let separate = f.local(&s, "J", "Still");
    let error = s
        .local_review(&separate, LocalAction::Continue(tip.clone()), cancel())
        .unwrap_err();
    assert_eq!(error, MissingCompletion);
    assert_eq!(
        error.to_string(),
        "The earlier completion is unavailable. Restore its commit locally to use it."
    );
    assert_eq!(
        s.scope_options(&separate, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    let stop = cancel();
    stop.cancel();
    assert_eq!(
        s.local_review(&separate, LocalAction::Done { expected: None }, stop),
        Err(Cancelled)
    );
    let mut changed = separate.clone();
    changed.local_head = Some(tip.head.as_str().into());
    assert_eq!(done(&s, &changed, None), Err(Changed));
    done(&s, &separate, None).unwrap();
    assert_eq!(since(&s, &separate).head, f.oid("Still"));

    let reverted = f.local(&s, "J", "Reverted");
    let evidence = refused(&s, &reverted, None);
    assert_eq!(evidence.tips.len(), 3);
    assert!(evidence.tips.contains(&tip));
    assert_eq!(evidence.missing_tips, [tip.sequence]);
    assert_eq!(evidence.changes.len(), 1);
    assert_eq!(evidence.changes[0].prior, Some(since(&s, &live)));
    s.local_review(&reverted, LocalAction::Acknowledge(evidence), cancel())
        .unwrap();
    assert_eq!(since(&s, &live).head, f.oid("K"));
    assert!(!f.path("calls").exists());
}

#[test]
fn a_missing_linked_completion_cannot_supply_since_or_advance_the_chain() {
    let f = Fixture::new("sha256");
    let s = f.services(false);
    let first = f.local(&s, "A", "B");
    let later = f.local(&s, "A", "C");
    done(&s, &first, None).unwrap();
    let tip = since(&s, &first);
    s.local_review(&later, LocalAction::Continue(tip.clone()), cancel())
        .unwrap();
    done(&s, &later, Some(tip)).unwrap();
    let linked = since(&s, &later);
    let id = linked.head.as_str();
    fs::remove_file(f.path(&format!("repo/.git/objects/{}/{}", &id[..2], &id[2..]))).unwrap();
    let error = s
        .scope_options(&first, cancel())
        .unwrap()
        .since
        .unwrap_err();
    assert_eq!(error, MissingCompletion);
    assert_eq!(
        s.compare_scope(&first, ReviewScope::Since(linked.clone()), cancel())
            .unwrap_err(),
        error
    );
    assert_eq!(done(&s, &first, Some(linked)), Err(error));
    assert_eq!(done(&s, &later, None), Err(Changed));
}

#[test]
fn the_picker_cutoff_cannot_hide_an_ancestor_or_a_missing_prior_object() {
    let f = Fixture::setup("sha1", &["branches", "renames"]);
    let s = f.services(false);
    let k = f.local(&s, "J", "K");
    done(&s, &k, None).unwrap();
    let db = f.db();
    let root = f.path("repo").canonicalize().unwrap();
    for n in 0..50 {
        let head = f.oid(&format!("Sibling{n}"));
        db.execute(
            "INSERT INTO local_completions(head) VALUES(?)",
            [head.as_str()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO local_links(root,base,head,chain) VALUES(?,?,?,?)",
            rusqlite::params![
                root.as_os_str().as_encoded_bytes(),
                f.oid("J").as_str(),
                head.as_str(),
                db.last_insert_rowid()
            ],
        )
        .unwrap();
    }
    let next = f.local(&s, "J", "Reverted");
    let options = s.scope_options(&next, cancel()).unwrap().local.unwrap();
    assert_eq!(options.choices.len(), 50);
    assert!(!options.choices.contains(&since(&s, &k)));
    let all = refused(&s, &next, None);
    assert_eq!(all.tips.len(), 51);
    assert_eq!(all.changes.len(), 1);
    let oid = f.oid("Sibling0");
    let sha = oid.as_str();
    fs::remove_file(f.path(&format!("repo/.git/objects/{}/{}", &sha[..2], &sha[2..]))).unwrap();
    assert!(
        s.local_review(&next, LocalAction::Acknowledge(all), cancel())
            .is_err()
    );
    assert_eq!(
        s.scope_options(&next, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    // The 129th tip must stop selection before any partial object checks.
    for n in 52..=129 {
        let head = format!("{n:040x}");
        db.execute("INSERT INTO local_completions(head) VALUES(?)", [&head])
            .unwrap();
        db.execute(
            "INSERT INTO local_links(root,base,head,chain) VALUES(?,?,?,?)",
            rusqlite::params![
                root.as_os_str().as_encoded_bytes(),
                f.oid("J").as_str(),
                head,
                db.last_insert_rowid()
            ],
        )
        .unwrap();
    }
    assert_eq!(done(&s, &next, None), Err(Limit));
}

#[test]
fn ignored_changes_need_current_settings_exact_pins_and_every_path() {
    let f = Fixture::new("sha1");
    f.git(&["config", "diff.ignoreSubmodules", "all"]);
    let s = f.services(false);
    for (base, head) in [("J", "P"), ("L", "N"), ("K", "L")] {
        let shot = f.local(&s, base, head);
        let seen = refused(&s, &shot, None);
        assert_eq!(seen.reason(), HiddenSubmodule);
        assert_eq!(seen.changes.len(), if head == "P" { 2 } else { 1 });
        let ack = LocalAction::Acknowledge(seen);
        f.git(&["config", "diff.ignoreSubmodules", "none"]);
        assert_eq!(
            s.local_review(&shot, ack.clone(), cancel()),
            Err(ComparisonMismatch)
        );
        f.git(&["config", "diff.ignoreSubmodules", "all"]);
        assert_eq!(
            s.local_review(&f.local(&s, "A", "B"), ack.clone(), cancel()),
            Err(Stale)
        );
        s.local_review(&shot, ack, cancel()).unwrap();
        assert_eq!(since(&s, &shot).head, f.oid(head));
    }
    drop(s);
    let s = f.services(false);
    assert_eq!(since(&s, &f.local(&s, "J", "P")).head, f.oid("P"));
}

fn linked_completion(base: &str, prior: &str, head: &str, remaining: &[&str]) -> Snapshot {
    let f = Fixture::setup("sha256", &["renames"]);
    let s = f.services(false);
    let first = f.local(&s, base, prior);
    done(&s, &first, None).unwrap();
    let tip = since(&s, &first);
    let next = f.local(&s, base, head);
    s.local_review(&next, LocalAction::Continue(tip.clone()), cancel())
        .unwrap();
    let result = done(&s, &next, Some(tip.clone()));
    drop(s);
    let s = f.services(false);
    let saved = s
        .open(OpenRequest::Resume(next.id), cancel())
        .unwrap()
        .snapshot;
    let persisted = since(&s, &saved);
    if remaining.is_empty() {
        result.unwrap();
        assert_eq!(persisted.head, f.oid(head));
        assert!(persisted.sequence > tip.sequence);
    } else {
        assert_eq!(persisted, tip);
        let error = result.unwrap_err();
        assert_eq!(error, HiddenSinceCompletion);
        let reason = error.to_string();
        assert!(
            reason.contains("submodule pointer change")
                && reason.contains("previous completed head"),
            "{reason}"
        );
    }
    assert_eq!(names(&s, &saved, ReviewScope::Since(persisted)), remaining);
    saved
}

#[test]
fn a_rename_does_not_show_a_pointer_update_at_its_destination() {
    let saved = linked_completion("J", "Both", "Masked", &["other", "sub"]);
    assert_eq!(saved.patch.files.len(), 1);
    let file = &saved.patch.files[0];
    assert_eq!(file.kind, diffz_core::patch::ChangeKind::Renamed);
    assert_eq!(file.new_oid, None);
}

#[test]
fn a_reverted_pointer_needs_a_comparison_from_the_previous_head() {
    linked_completion("J", "K", "Reverted", &["later", "sub"]);
}

#[test]
fn a_visible_pointer_update_or_unchanged_move_can_complete() {
    linked_completion("J", "K", "L", &[]);
    linked_completion("J", "Still", "Moved", &[]);
}

#[test]
fn a_rename_does_not_require_decoding_unchanged_text() {
    linked_completion("Latin", "LatinPrior", "LatinMoved", &[]);
}

#[test]
fn a_rename_does_not_require_parsing_an_unchanged_long_line() {
    linked_completion("Long", "LongPrior", "LongMoved", &[]);
}

#[test]
fn a_checkout_that_changes_attributes_requires_restoring_or_reopening() {
    let f = Fixture::new("sha1");
    f.git(&["switch", "-qf", "T"]);
    let s = f.services(false);
    let shot = f.local(&s, "A", "T");
    f.git(&["switch", "-qf", "U"]);
    assert_eq!(done(&s, &shot, None), Err(ComparisonMismatch));
    drop(s);
    let s = f.services(false);
    let saved = s.open(OpenRequest::Resume(shot.id), cancel()).unwrap();
    assert_eq!(
        s.scope_options(&saved.snapshot, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    f.git(&["switch", "-qf", "T"]);
    done(&s, &saved.snapshot, None).unwrap();
}

#[test]
fn modified_gitlink_hunks_must_match_the_index_and_listing() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let k = f.pr(&s, "K");
    assert_eq!(names(&s, &k, f.range("J", "K")), ["later", "sub"]);
    for fault in ["old gitlink", "new gitlink"] {
        f.set("fault", fault);
        assert_eq!(
            s.compare_scope(&k, f.range("J", "K"), cancel())
                .unwrap_err(),
            Unverified
        );
    }
}

#[test]
fn repository_overrides_cannot_hide_text_in_range_or_since() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let b = f.local(&s, "A", "B");
    done(&s, &b, None).unwrap();
    let tip = since(&s, &b);
    let c = f.local(&s, "A", "C");
    s.local_review(&c, LocalAction::Continue(tip.clone()), cancel())
        .unwrap();
    for request in [f.range("B", "C"), ReviewScope::Since(tip)] {
        let read = || s.compare_scope(&c, request.clone(), cancel());
        let check = || assert_eq!(read().unwrap().unwrap().patch.files[0].additions(), 1);
        check();
        f.set("repo/.git/info/attributes", "later -diff\n");
        assert_eq!(read().unwrap_err(), Unverified);
        fs::remove_file(f.path("repo/.git/info/attributes")).unwrap();
        check();
    }
}

#[test]
fn worktree_attributes_and_submodule_settings_do_not_change_range_or_since() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let j = f.local(&s, "A", "J");
    done(&s, &j, None).unwrap();
    let tip = since(&s, &j);
    let k = f.local(&s, "A", "K");
    s.local_review(&k, LocalAction::Continue(tip.clone()), cancel())
        .unwrap();
    let read = |request| {
        let patch = s
            .compare_scope(&k, request, cancel())
            .unwrap()
            .unwrap()
            .patch;
        serde_json::to_value(&*patch).unwrap()
    };
    let expected = read(f.range("J", "K"));
    assert_eq!(names(&s, &k, f.range("J", "K")), ["later", "sub"]);
    let check = || {
        for request in [f.range("J", "K"), ReviewScope::Since(tip.clone())] {
            assert_eq!(read(request), expected);
        }
    };
    check();
    f.set(
        "repo/.gitmodules",
        "[submodule \"sub\"]\npath = sub\nignore = all\n",
    );
    f.set("repo/.gitattributes", "later -diff\n");
    check();
    fs::remove_file(f.path("repo/.gitmodules")).unwrap();
    fs::remove_file(f.path("repo/.gitattributes")).unwrap();
    check();
}

#[test]
fn a_replaced_capture_cannot_complete_or_link_even_after_resume() {
    let f = Fixture::new("sha1");
    let s = f.services(false);
    f.git(&["replace", "B", "X"]);
    let b = f.local(&s, "A", "B");
    assert_eq!(b.patch.files[0].display_path(), "side");
    let before = done(&s, &b, None);
    f.git(&["replace", "-d", "B"]);
    drop(s);
    let s = f.services(false);
    let mut saved = s
        .open(OpenRequest::Resume(b.id), cancel())
        .unwrap()
        .snapshot;
    saved.local_head = None;
    let after = done(&s, &saved, None);
    assert_eq!(
        (before, after),
        (Err(ComparisonMismatch), Err(ComparisonMismatch))
    );
    let honest = f.local(&s, "A", "B");
    done(&s, &honest, None).unwrap();
    let tip = since(&s, &honest);
    f.git(&["replace", "C", "X"]);
    let c = f.local(&s, "A", "C");
    f.git(&["replace", "-d", "C"]);
    assert_eq!(
        s.local_review(&c, LocalAction::Continue(tip), cancel()),
        Err(ComparisonMismatch)
    );
    assert_eq!(
        s.scope_options(&c, cancel()).unwrap().since,
        Err(NoCompletion)
    );
}

#[test]
fn exact_tree_diff_survives_a_raw_repository_path_and_replace_refs() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new("sha1");
    let s = f.services(false);
    let hosted = f.pr(&s, "F");
    let projection = s
        .compare_scope(&hosted, f.range("C", "F"), cancel())
        .unwrap()
        .unwrap();
    // APFS requires valid UTF-8 filenames.
    #[cfg(target_os = "macos")]
    let name = b"work: repo";
    #[cfg(not(target_os = "macos"))]
    let name = b"work:\xff";
    let root = f.dir.path().join(std::ffi::OsStr::from_bytes(name));
    fs::rename(f.path("repo"), &root).unwrap();
    let shot = s
        .open(
            OpenRequest::LocalGit {
                root: root.clone(),
                base: "A".into(),
                head: "F".into(),
            },
            cancel(),
        )
        .unwrap()
        .snapshot;
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        out.stdout
    };
    // The removal of `later` cannot be recovered by filtering A..F.
    assert!(
        !shot
            .patch
            .files
            .iter()
            .any(|file| file.display_path() == "later")
    );
    let bytes = git(&["diff", "--full-index", "-M", "C", "F", "--"]);
    let exact = diffz_core::patch::parse_patch(&bytes, Default::default()).unwrap();
    git(&["replace", "F", "X"]);
    let local = s
        .compare_scope(&shot, f.range("C", "F"), cancel())
        .unwrap()
        .unwrap();
    for patch in [local.patch, projection.patch] {
        assert_eq!(
            serde_json::to_value(&*patch).unwrap(),
            serde_json::to_value(&exact).unwrap()
        );
    }
    done(&s, &shot, None).unwrap();
    drop(s);
    let s = f.services(false);
    let saved = s.open(OpenRequest::Resume(shot.id), cancel()).unwrap();
    assert_eq!(since(&s, &saved.snapshot).head, f.oid("F"));
}

#[test]
fn local_objects_not_titles_or_array_neighbors_define_a_range() {
    for fmt in ["sha1", "sha256"] {
        let f = Fixture::new(fmt);
        let s = f.services(false);
        let mut m = f.local(&s, "A", "M");
        m.title = "D".into();
        assert_eq!(names(&s, &m, f.range("D", "M")), ["side"]);
        assert_eq!(
            names(&s, &m, f.range("X", "M")),
            ["already", "last", "later"]
        );
        assert_eq!(
            s.compare_scope(&m, f.range("D", "X"), cancel())
                .unwrap_err(),
            NotAncestor
        );
        assert_eq!(
            s.compare_scope(&m, f.range("B", "R"), cancel())
                .unwrap_err(),
            Changed
        );
        let end = f.local(&s, "A", "F");
        assert_eq!(
            names(&s, &end, f.range("E", "F")),
            ["empty", "later", "moved", "picture"]
        );
        assert!(names(&s, &end, f.range("D", "E")).is_empty());
        let base = empty_tree(f.oid("A").as_str().len()).unwrap();
        let root = f.local(&s, base, "A");
        assert_eq!(
            names(
                &s,
                &root,
                ReviewScope::Range {
                    from: Oid::parse(base).unwrap(),
                    to: f.oid("A")
                }
            ),
            ["seed"]
        );
        m.local_head = Some("HEAD".into());
        assert_eq!(s.scope_options(&m, cancel()).unwrap_err(), Changed);
        m.local_head = None;
        m.overview.commits = None;
        assert_eq!(
            s.scope_options(&m, cancel()).unwrap().commits,
            Err(Incomplete)
        );
        f.set("repo/.git/shallow", &format!("{}\n", f.oid("B").as_str()));
        assert_eq!(s.scope_options(&m, cancel()).unwrap_err(), Changed);
        fs::remove_file(f.path("repo/.git/shallow")).unwrap();
        let id = f.oid("M");
        let sha = id.as_str();
        fs::remove_file(f.path(&format!("repo/.git/objects/{}/{}", &sha[..2], &sha[2..]))).unwrap();
        assert_eq!(done(&s, &m, None), Err(Changed));
    }
}
