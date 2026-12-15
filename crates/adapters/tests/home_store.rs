//! Home uses saved metadata unless a legacy review needs its file index.
//! These tests pin that enrichment, its local-git and legacy-row behaviour,
//! pruning of the metadata, and detection of local Git directories.
use diffz_adapters::{service::detect_source, store::Store};
use diffz_core::{
    domain::*,
    patch::{ParseLimits, parse_patch},
    provider::{OpenRequest, SavedView},
};

fn patch() -> diffz_core::patch::PatchReport {
    parse_patch(
        b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n",
        ParseLimits::default(),
    )
    .unwrap()
}

fn remote_target(pr: u64, head: String) -> RemoteTarget {
    RemoteTarget {
        provider: ProviderId::GITHUB,
        repository: RepositoryKey {
            host: "github.com".into(),
            id: 1,
            owner: "o".into(),
            name: "r".into(),
        },
        account: "me".into(),
        pr,
        target_tip: "a".repeat(40),
        comparison_base: "a".repeat(40),
        head,
        open: true,
        draft: false,
        merged: false,
        pending_review: false,
        compare: None,
        entire: None,
    }
}

fn remote_snapshot(title: &str) -> Snapshot {
    Snapshot::with_origin(
        title.into(),
        patch(),
        Some(remote_target(12, "b".repeat(40))),
        vec![],
        format!("origin-{title}"),
    )
}

fn local_snapshot(root: &std::path::Path, title: &str) -> Snapshot {
    Snapshot::with_origin(
        title.into(),
        patch(),
        None,
        vec![],
        format!("git:{root:?}:worktree"),
    )
}

fn db(dir: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(dir.join("review.sqlite3")).unwrap()
}

fn draft(id: &str, snapshot: &Snapshot) -> Draft {
    Draft {
        id: DraftId(id.into()),
        snapshot: snapshot.id.clone(),
        file: snapshot.patch.files[0].id.clone(),
        side: Side::Right,
        start_line: 1,
        line: 1,
        file_level: false,
        body: format!("body {id}"),
        version: 1,
        saved_version: 0,
        published: false,
    }
}

#[test]
fn put_snapshot_enriches_recent_with_metadata_drafts_and_reviewed_files() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    let s = remote_snapshot("hosted");
    store.put_snapshot(&s).unwrap();

    // One unpublished draft, and one that publication confirmed earlier.
    store.save_draft(draft("open", &s)).unwrap();
    store.save_draft(draft("sent", &s)).unwrap();
    let written = db(temp.path());
    written
        .execute("UPDATE drafts SET published=1 WHERE id='sent'", [])
        .unwrap();
    drop(written);

    let mut view = SavedView {
        revision: 1,
        ..Default::default()
    };
    view.preferences
        .viewed
        .insert(s.patch.files[0].id.0.clone(), true);
    view.preferences.viewed.insert("b".into(), true);
    view.preferences.viewed.insert("c".into(), false);
    store.save_view(&s.id, &view).unwrap();

    // Pin the timestamp so the assertion cannot depend on the wall clock.
    let written = db(temp.path());
    written
        .execute("UPDATE snapshots SET updated_at=1700000000", [])
        .unwrap();
    let meta: (
        i64,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<String>,
    ) = written
        .query_row(
            "SELECT file_count,provider,repo_slug,pr_number,head_oid FROM snapshot_meta",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    drop(written);

    assert_eq!(meta.0, 1, "one file in the patch");
    assert_eq!(meta.1.as_deref(), Some("GitHub"));
    assert_eq!(meta.2.as_deref(), Some("o/r"));
    assert_eq!(meta.3, Some(12));
    assert_eq!(meta.4, Some("b".repeat(40)));
    let db_local_path: Option<String> = db(temp.path())
        .query_row("SELECT local_path FROM snapshot_meta", [], |r| r.get(0))
        .unwrap();
    assert_eq!(db_local_path, None, "a hosted snapshot has no local path");

    let recent = store.recent().unwrap();
    assert_eq!(recent.len(), 1);
    let entry = &recent[0];
    assert_eq!(entry.id, s.id);
    assert_eq!(entry.title, "hosted");
    assert_eq!(entry.updated_at, 1_700_000_000);
    assert_eq!(entry.total_files, 1);
    assert_eq!(entry.draft_count, 1, "published drafts are not counted");
    assert_eq!(entry.reviewed_files, 1, "only marks for this patch count");
    view.preferences
        .viewed
        .insert(s.patch.files[0].id.0.clone(), false);
    store.save_view(&s.id, &view).unwrap();
    assert_eq!(
        store.recent().unwrap()[0].reviewed_files,
        0,
        "a stale key is not a mark"
    );
    assert_eq!(entry.provider.as_ref(), Some(&ProviderId::GITHUB));
    assert_eq!(entry.repo_slug.as_deref(), Some("o/r"));
    assert_eq!(entry.pr_number, Some(12));
    assert_eq!(entry.head_oid, Some("b".repeat(40)));
    assert_eq!(entry.local_path, None);
}

#[test]
fn a_matching_patch_on_another_review_does_not_inherit_marks() {
    use diffz_core::progress::RevisionProgress;
    let mut old = remote_snapshot("old");
    let mut next = remote_snapshot("new");
    let target = next.remote.as_mut().unwrap();
    target.pr += 1;
    assert!(RevisionProgress::compare(&old, &next, true).is_none());
    next.remote.as_mut().unwrap().pr -= 1;
    next.remote.as_mut().unwrap().repository.id += 1;
    assert!(RevisionProgress::compare(&old, &next, true).is_none());
    let mut compare = remote_target(0, "c".repeat(40));
    compare.compare = Some(CompareRefs {
        base: "main".into(),
        head: "topic".into(),
        direct: false,
    });
    old.remote = Some(compare.clone());
    compare.compare.as_mut().unwrap().direct = true;
    next.remote = Some(compare);
    assert!(RevisionProgress::compare(&old, &next, true).is_none());
}

#[test]
fn an_older_view_round_trips_and_acceptance_leaves_it_alone() {
    use diffz_core::progress::RevisionProgress;
    let temp = tempfile::tempdir().unwrap();
    let s = remote_snapshot("before");
    let id = &s.patch.files[0].id;
    let raw = format!(
        r#"{{"revision":4,"preferences":{{"viewed":{{"{}":true}}}},"anchors":{{}},"selected_file":"{}"}}"#,
        id.0, id.0
    );
    {
        let store = Store::open(temp.path()).unwrap();
        store.put_snapshot(&s).unwrap();
        let conn = db(temp.path());
        conn.execute("DROP TABLE snapshot_file_ids", []).unwrap();
        conn.execute("INSERT INTO views VALUES (?1,4,?2)", [&s.id.0, &raw])
            .unwrap();
    }
    let store = Store::open(temp.path()).unwrap();
    let before = store.opened(&s.id).unwrap();
    assert_eq!(store.recent().unwrap()[0].reviewed_files, 1);
    assert_eq!(before.view.selected_file.as_ref(), Some(id));
    assert!(before.view.preferences.reviewed(id));
    assert!(before.view.preferences.changed_since_review.is_empty());
    let next = remote_snapshot("next");
    store.put_snapshot(&next).unwrap();
    let mut view = store.view(&next.id).unwrap();
    RevisionProgress::compare(&s, &next, false).unwrap().apply(
        &s.id,
        &before.view.preferences,
        &mut view.preferences,
    );
    store.save_view(&next.id, &view).unwrap();
    assert!(store.view(&next.id).unwrap().preferences.reviewed(id));
    let saved: String = db(temp.path())
        .query_row(
            "SELECT data FROM views WHERE snapshot_id=?1",
            [&s.id.0],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, raw);
}

#[test]
fn resume_promotes_only_the_chosen_review_even_with_tied_timestamps() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::{Cancellation, WorkbenchServices};
    let temp = tempfile::tempdir().unwrap();
    let services = Services::new(temp.path(), false).unwrap();
    let open = |name: &str| {
        services
            .open(OpenRequest::Fixture(name.into()), Default::default())
            .unwrap()
            .snapshot
            .id
    };
    let a = open("F01");
    let b = open("F18");
    let saved = SavedView {
        revision: 8,
        review_summary: "Keep this".into(),
        ..Default::default()
    };
    services.save_view(&a, saved).unwrap();
    let conn = db(temp.path());
    conn.execute_batch(
        "CREATE TRIGGER reject_snapshot BEFORE UPDATE ON snapshots
             BEGIN SELECT RAISE(ABORT,'unexpected snapshot write'); END;
         CREATE TRIGGER reject_view BEFORE UPDATE ON views
             BEGIN SELECT RAISE(ABORT,'unexpected view write'); END;",
    )
    .unwrap();
    let resume = |id: &SnapshotId| OpenRequest::Resume(id.clone());
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(services.open(resume(&a), cancelled).is_err());
    services.preview(resume(&a), Default::default()).unwrap();
    assert_eq!(services.recent().unwrap()[0].id, b);
    services.hide_recent(Some(a.clone())).unwrap();
    services.preview(resume(&a), Default::default()).unwrap();
    assert_eq!(services.recent().unwrap().len(), 1);
    let opened = services.open(resume(&a), Default::default()).unwrap();
    assert_eq!(opened.view.review_summary, "Keep this");
    assert_eq!(services.recent().unwrap()[0].id, a);
    assert_eq!(services.recent().unwrap()[1].id, b);
    // Force a tie even on a slow machine. Creation order alone would put B first.
    conn.execute(
        "UPDATE snapshot_opens SET opened_at=(SELECT MAX(updated_at) FROM snapshots)",
        [],
    )
    .unwrap();
    assert_eq!(services.recent().unwrap()[0].id, a);
    drop(services);
    let store = Store::open(temp.path()).unwrap();
    assert_eq!(store.recent().unwrap()[0].id, a);
    assert_eq!(store.prune(1).unwrap(), 1);
    assert_eq!(store.snapshot(&a).unwrap().id, a);
}

#[test]
fn legacy_membership_is_backfilled_once_only_for_visible_sessions_with_marks() {
    let temp = tempfile::tempdir().unwrap();
    let marked = remote_snapshot("marked");
    let hidden = remote_snapshot("hidden");
    let unmarked = remote_snapshot("unmarked");
    let conn = {
        let store = Store::open(temp.path()).unwrap();
        let mut view = SavedView::default();
        for s in [&marked, &hidden, &unmarked] {
            store.put_snapshot(s).unwrap();
            view.preferences
                .viewed
                .insert("gone".into(), s.id != unmarked.id);
            store.save_view(&s.id, &view).unwrap();
        }
        store.hide_recent(Some(&hidden.id)).unwrap();
        let conn = db(temp.path());
        conn.execute("DROP TABLE snapshot_file_ids", []).unwrap();
        conn
    };
    let store = Store::open(temp.path()).unwrap();
    let count = || {
        conn.query_row("SELECT COUNT(*) FROM snapshot_file_ids", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(count(), 0);
    let recent = store.recent().unwrap();
    assert_eq!(recent.len(), 2);
    assert!(
        recent
            .iter()
            .all(|r| (r.reviewed_files, r.total_files) == (0, 1))
    );
    assert_eq!(count(), 1);
    let mut view = store.view(&marked.id).unwrap();
    assert_eq!(view.preferences.viewed.len(), 1);
    view.preferences.toggle_reviewed(&marked.patch.files[0].id);
    store.save_view(&marked.id, &view).unwrap();
    // A second visit must use the index, not the patch or the raw mark count.
    conn.execute(
        "UPDATE snapshots SET data='not JSON' WHERE id=?1",
        [&marked.id.0],
    )
    .unwrap();
    let recent = store.recent().unwrap();
    assert_eq!(
        recent
            .iter()
            .find(|r| r.id == marked.id)
            .unwrap()
            .reviewed_files,
        1
    );
    assert_eq!(count(), 1);
}

#[test]
fn previews_are_reads_and_revisiting_a_revision_restores_the_whole_view() {
    use diffz_adapters::service::Services;
    use diffz_core::{
        progress::RevisionProgress,
        provider::{Cancellation, WorkbenchServices},
    };
    let temp = tempfile::tempdir().unwrap();
    let services = Services::new(temp.path(), false).unwrap();
    let path = temp.path().join("demo.patch");
    let request = OpenRequest::Patch(path.clone());
    let write = |limit| {
        let patch: String = [("limits",limit),("retry",4),("timing",200)].into_iter().map(|(name,n)| {
            format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n@@ -1 +1 @@\n-old\n+{n}\n")
        }).collect();
        std::fs::write(&path, patch).unwrap();
    };
    write(32);
    let mut a = services.open(request.clone(), Default::default()).unwrap();
    let ids: Vec<_> = a
        .snapshot
        .patch
        .files
        .iter()
        .map(|f| f.id.clone())
        .collect();
    a.view.selected_file = Some(ids[2].clone());
    for id in &ids[..2] {
        a.view.preferences.toggle_reviewed(id);
    }
    // Even revision zero can be a persisted view.
    services.save_view(&a.snapshot.id, a.view.clone()).unwrap();
    let conn = db(temp.path());
    let version = || {
        conn.query_row("PRAGMA data_version", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let saved = || {
        conn.query_row(
            "SELECT data FROM views WHERE snapshot_id=?1",
            [&a.snapshot.id.0],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
    };
    let original = saved();
    let before = version();
    write(64);
    let cancel = Cancellation::default();
    let mut b = services.preview(request.clone(), cancel.clone()).unwrap();
    assert!(
        services
            .save_refresh(&a.snapshot.id, &b.snapshot, &cancel)
            .is_err()
    );
    cancel.cancel();
    assert!(services.preview(request.clone(), cancel).is_err());
    let recent = services.recent().unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].id, a.snapshot.id);
    let resume = services
        .preview(
            OpenRequest::Resume(recent[0].id.clone()),
            Default::default(),
        )
        .unwrap();
    assert_eq!(resume.view.selected_file, a.view.selected_file);
    assert_eq!(
        version(),
        before,
        "no write while reading or dropping an offer or previewing a saved session"
    );
    let mut initial = Preferences::default();
    RevisionProgress::compare(&a.snapshot, &b.snapshot, true)
        .unwrap()
        .apply(&a.snapshot.id, &a.view.preferences, &mut initial);
    services.accept_revision(&mut b, initial).unwrap();
    assert_eq!(services.recent().unwrap().len(), 1);
    assert_eq!(services.recent().unwrap()[0].id, a.snapshot.id);
    services.record_resume(&b.snapshot.id).unwrap();
    assert_eq!(services.recent().unwrap()[0].id, b.snapshot.id);
    assert!(b.view.preferences.reviewed(&ids[1]));
    assert!(b.view.preferences.changed_since_review.contains(&ids[0]));
    b.view.preferences.toggle_reviewed(&ids[2]);
    services.save_view(&b.snapshot.id, b.view.clone()).unwrap();
    write(32);
    let before = version();
    let mut back = services.preview(request, Default::default()).unwrap();
    assert_eq!(version(), before);
    let mut initial = Preferences::default();
    RevisionProgress::compare(&b.snapshot, &back.snapshot, true)
        .unwrap()
        .apply(&b.snapshot.id, &b.view.preferences, &mut initial);
    assert!(initial.reviewed(&ids[2]));
    back.snapshot.title = "Not installed".into();
    services.accept_revision(&mut back, initial).unwrap();
    let recent = services.recent().unwrap();
    assert_eq!(recent[0].id, b.snapshot.id);
    assert_eq!(recent[1].title, a.snapshot.title);
    services.record_resume(&back.snapshot.id).unwrap();
    assert_eq!(back.view.selected_file, a.view.selected_file);
    assert_eq!(back.view.preferences.viewed, a.view.preferences.viewed);
    assert_eq!(saved(), original);
    assert_eq!(services.recent().unwrap()[0].id, a.snapshot.id);
    assert!(
        services
            .recent()
            .unwrap()
            .iter()
            .all(|r| (r.reviewed_files, r.total_files) == (2, 3))
    );
}

#[test]
fn staging_normal_opens_neither_replaces_metadata_nor_reorders_saved_sessions() {
    use diffz_adapters::service::Services;
    use diffz_core::provider::WorkbenchServices;
    let temp = tempfile::tempdir().unwrap();
    let services = Services::new(temp.path(), false).unwrap();
    let open = |id: &str| {
        services
            .open(OpenRequest::Fixture(id.into()), Default::default())
            .unwrap()
    };
    let mut a = open("F01");
    let b = open("F18");
    let title = a.snapshot.title.clone();
    a.snapshot.title = "New title".into();
    let recent = services.recent().unwrap();
    let db = db(temp.path());
    db.execute(
        "UPDATE snapshots SET updated_at=1 WHERE id=?1",
        [&a.snapshot.id.0],
    )
    .unwrap();
    db.execute(
        "UPDATE snapshot_opens SET opened_at=1 WHERE snapshot_id=?1",
        [&a.snapshot.id.0],
    )
    .unwrap();
    let mut forged = a.clone();
    forged.snapshot.patch.files.clear();
    assert!(
        services
            .stage_source(&mut forged, &Default::default())
            .is_err()
    );
    let cancelled = diffz_core::provider::Cancellation::default();
    cancelled.cancel();
    assert!(services.stage_source(&mut a, &cancelled).is_err());
    services.stage_source(&mut a, &Default::default()).unwrap();
    let staged = services.recent().unwrap();
    assert_eq!(staged[0].id, b.snapshot.id);
    assert_eq!(staged[1].title, title);
    assert_eq!(staged[1].updated_at, 1);
    services.record_install(&a.snapshot).unwrap();
    let installed = services.recent().unwrap();
    assert_eq!(installed[0].title, "New title");
    assert_eq!(installed[1].updated_at, recent[0].updated_at);
    services.hide_recent(Some(b.snapshot.id.clone())).unwrap();
    let mut previous = b.clone();
    let mut inherited = Preferences::default();
    inherited.toggle_reviewed(&b.snapshot.patch.files[0].id);
    services.accept_revision(&mut previous, inherited).unwrap();
    assert!(previous.view.preferences.viewed.is_empty());
    assert_eq!(services.recent().unwrap().len(), 1);
    services.record_install(&previous.snapshot).unwrap();
    assert_eq!(services.recent().unwrap()[0].id, b.snapshot.id);
}

#[test]
fn same_id_refresh_is_atomic_and_does_not_write_views_or_drafts() {
    use diffz_adapters::service::Services;
    use diffz_core::{
        provider::{Cancellation, WorkbenchServices},
        review_details::ReviewDecision,
    };
    let temp = tempfile::tempdir().unwrap();
    let mut snapshot = remote_snapshot("saved");
    let id = snapshot.id.clone();
    let mut view = SavedView {
        revision: 5,
        selected_file: Some(snapshot.patch.files[0].id.clone()),
        ..Default::default()
    };
    view.preferences
        .toggle_reviewed(view.selected_file.as_ref().unwrap());
    {
        let store = Store::open(temp.path()).unwrap();
        store.put_snapshot(&snapshot).unwrap();
        store.save_view(&id, &view).unwrap();
        store.save_draft(draft("note", &snapshot)).unwrap();
    }
    let services = Services::new(temp.path(), false).unwrap();
    let conn = db(temp.path());
    let saved = || {
        conn.query_row(
            "SELECT v.data,d.data FROM views v JOIN drafts d USING(snapshot_id)",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .unwrap()
    };
    let original = saved();
    snapshot.overview.decision = Some(ReviewDecision::Approved);
    snapshot.title = "New title".into();
    // Comparing saved bytes alone would miss a redundant write of the same view or draft.
    conn.execute_batch(
        "CREATE TRIGGER reject_view BEFORE UPDATE ON views
             BEGIN SELECT RAISE(ABORT,'unexpected view write'); END;
         CREATE TRIGGER reject_draft BEFORE UPDATE ON drafts
             BEGIN SELECT RAISE(ABORT,'unexpected draft write'); END;
         CREATE TRIGGER reject_refresh AFTER UPDATE ON snapshots
             BEGIN SELECT RAISE(ABORT,'refresh refused'); END;",
    )
    .unwrap();
    let error = services
        .save_refresh(&id, &snapshot, &Default::default())
        .unwrap_err();
    assert!(
        error.message.contains("refresh refused"),
        "{}",
        error.message
    );
    conn.execute_batch("DROP TRIGGER reject_refresh;").unwrap();
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(services.save_refresh(&id, &snapshot, &cancel).is_err());
    let resume = || {
        services
            .open(OpenRequest::Resume(id.clone()), Default::default())
            .unwrap()
    };
    assert_eq!(resume().snapshot.overview.decision, None);
    assert_eq!(services.recent().unwrap()[0].title, "saved");
    services
        .save_refresh(&id, &snapshot, &Default::default())
        .unwrap();
    assert_eq!(
        resume().snapshot.overview.decision,
        Some(ReviewDecision::Approved)
    );
    assert_eq!(services.recent().unwrap()[0].title, "New title");
    assert_eq!(saved(), original);
}

#[test]
fn a_local_git_origin_fills_in_the_local_path() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    let repo = temp.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let s = local_snapshot(&repo, "working tree");
    store.put_snapshot(&s).unwrap();

    let recent = store.recent().unwrap();
    assert_eq!(recent.len(), 1);
    // The origin round-trips through its JSON-escaped quoted form.
    assert_eq!(recent[0].local_path.as_deref(), Some(repo.as_path()));
    assert_eq!(recent[0].total_files, 1);
    assert!(recent[0].provider.is_none());
    assert!(recent[0].repo_slug.is_none());
    assert!(recent[0].pr_number.is_none());
    assert!(recent[0].head_oid.is_none());
}

#[test]
fn legacy_snapshot_rows_without_metadata_still_list_cleanly() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    let s = remote_snapshot("legacy");
    store.put_snapshot(&s).unwrap();
    // An older build wrote snapshots before `snapshot_meta` existed.
    db(temp.path())
        .execute("DELETE FROM snapshot_meta", [])
        .unwrap();

    let recent = store.recent().unwrap();
    assert_eq!(recent.len(), 1);
    let entry = &recent[0];
    assert_eq!(entry.id, s.id);
    assert_eq!(entry.total_files, 0);
    assert_eq!(entry.draft_count, 0);
    assert_eq!(entry.reviewed_files, 0);
    assert!(entry.provider.is_none());
    assert!(entry.repo_slug.is_none());
    assert!(entry.pr_number.is_none());
    assert!(entry.head_oid.is_none());
    assert!(entry.local_path.is_none());
    // The snapshot itself remains readable.
    assert_eq!(store.snapshot(&s.id).unwrap().id, s.id);
}

#[test]
fn pruning_removes_metadata_for_pruned_snapshots() {
    let temp = tempfile::tempdir().unwrap();
    let store = Store::open(temp.path()).unwrap();
    let snapshots: Vec<_> = ["old", "middle", "new"]
        .iter()
        .map(|t| remote_snapshot(t))
        .collect();
    for s in &snapshots {
        store.put_snapshot(s).unwrap();
    }
    let written = db(temp.path());
    for (i, s) in snapshots.iter().enumerate() {
        written
            .execute(
                "UPDATE snapshots SET updated_at=?1 WHERE id=?2",
                rusqlite::params![i as i64, s.id.0],
            )
            .unwrap();
    }
    drop(written);

    assert_eq!(store.prune(1).unwrap(), 2);
    assert!(store.snapshot(&snapshots[0].id).is_err());
    assert!(store.snapshot(&snapshots[1].id).is_err());
    assert!(store.snapshot(&snapshots[2].id).is_ok());

    let remaining: Vec<String> = {
        let written = db(temp.path());
        let mut q = written
            .prepare("SELECT snapshot_id FROM snapshot_meta ORDER BY snapshot_id")
            .unwrap();
        q.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(remaining, vec![snapshots[2].id.0.clone()]);
    // The surviving row is still enriched.
    let recent = store.recent().unwrap();
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].id, snapshots[2].id);
    assert_eq!(recent[0].total_files, 1);
}

#[test]
fn detect_source_finds_normal_repositories_and_worktrees() {
    let temp = tempfile::tempdir().unwrap();

    // A normal repository has a `.git` directory.
    let repo = temp.path().join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let detected = detect_source(repo.to_str().unwrap()).expect("repository");
    assert_eq!(
        detected.request,
        OpenRequest::LocalWorktree(std::path::absolute(&repo).unwrap())
    );
    assert_eq!(detected.label, "Local Git · Working tree");

    // A linked worktree has a `.git` file pointing at the real git directory.
    let worktree = temp.path().join("worktree");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(
        worktree.join(".git"),
        format!(
            "gitdir: {}\n",
            repo.join(".git/worktrees/worktree").display()
        ),
    )
    .unwrap();
    let detected = detect_source(worktree.to_str().unwrap()).expect("worktree");
    assert_eq!(
        detected.request,
        OpenRequest::LocalWorktree(std::path::absolute(&worktree).unwrap())
    );
    assert_eq!(detected.label, "Local Git · Working tree");

    // A plain directory is still nothing.
    let plain = temp.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert!(detect_source(plain.to_str().unwrap()).is_none());
}
