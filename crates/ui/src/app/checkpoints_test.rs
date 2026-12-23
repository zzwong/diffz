//! On-demand checkpoint state: session filtering, badges, truthful failure
//! messages, stale-read rejection, and no saved prompt or checkpoint content.
use super::{Workbench, conversation::Load, rich_ownership_test::rooted_workbench};
use crate::review_panels::ContextKind;
use diffz_core::{
    domain::*,
    export::ContextExport,
    patch::parse_patch,
    provider::*,
    review::*,
    review_details::{CheckpointReport, CheckpointRow, CheckpointStatus, ReviewNotice},
};
use gpui_kit::{
    Entity, TestAppContext, VisualTestContext, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Clone)]
enum Reply {
    Report(CheckpointReport),
    Error(String),
}

struct TestServices {
    replies: Mutex<VecDeque<Reply>>,
    reads: AtomicUsize,
}
impl TestServices {
    fn new(replies: impl IntoIterator<Item = Reply>) -> Self {
        Self {
            replies: Mutex::new(replies.into_iter().collect()),
            reads: AtomicUsize::new(0),
        }
    }
    fn reply(&self) -> Result<CheckpointReport, ServiceError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        match self.replies.lock().unwrap().pop_front() {
            Some(Reply::Report(report)) => Ok(report),
            Some(Reply::Error(error)) => Err(error.into()),
            None => Err("This provider cannot read checkpoints".into()),
        }
    }
}
impl WorkbenchServices for TestServices {
    fn checkpoints(
        &self,
        _: &RemoteTarget,
        _: Cancellation,
    ) -> Result<CheckpointReport, ServiceError> {
        self.reply()
    }
    fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        panic!("unexpected open")
    }
    fn save_draft(&self, _: Draft) -> Result<u64, ServiceError> {
        panic!("unexpected write")
    }
    fn discard_draft(&self, _: DraftId, _: u64) -> Result<(), ServiceError> {
        Ok(())
    }
    fn save_view(&self, _: &SnapshotId, _: SavedView) -> Result<(), ServiceError> {
        Ok(())
    }
    fn recent(&self) -> Result<Vec<RecentSession>, ServiceError> {
        Ok(vec![])
    }
    fn prepare(
        &self,
        _: &SnapshotId,
        _: Vec<Draft>,
        _: Verdict,
        _: String,
    ) -> Result<PreparedReview, ServiceError> {
        panic!("unexpected prepare")
    }
    fn publish(&self, _: PreparedReview) -> Result<OutboxEntry, ServiceError> {
        panic!("unexpected publish")
    }
    fn outbox(&self) -> Result<Vec<OutboxEntry>, ServiceError> {
        Ok(vec![])
    }
    fn reconcile(&self, _: OperationId) -> Result<OutboxEntry, ServiceError> {
        panic!("unexpected reconcile")
    }
    fn export(&self, _: ContextExport, _: PathBuf) -> Result<(), ServiceError> {
        panic!("unexpected export")
    }
    fn writes_enabled(&self) -> bool {
        false
    }
    fn fresh_id(&self) -> String {
        "checkpoint-test".into()
    }
}

struct WrappedServices {
    inner: Arc<diffz_adapters::service::Services>,
    replies: Mutex<VecDeque<Reply>>,
}
impl WrappedServices {
    fn new(
        inner: Arc<diffz_adapters::service::Services>,
        replies: impl IntoIterator<Item = Reply>,
    ) -> Self {
        Self {
            inner,
            replies: Mutex::new(replies.into_iter().collect()),
        }
    }
}
impl WorkbenchServices for WrappedServices {
    fn checkpoints(
        &self,
        _: &RemoteTarget,
        _: Cancellation,
    ) -> Result<CheckpointReport, ServiceError> {
        match self.replies.lock().unwrap().pop_front() {
            Some(Reply::Report(report)) => Ok(report),
            Some(Reply::Error(error)) => Err(error.into()),
            None => Err("This provider cannot read checkpoints".into()),
        }
    }
    fn open(&self, request: OpenRequest, cancel: Cancellation) -> Result<Opened, ServiceError> {
        self.inner.open(request, cancel)
    }
    fn preview(&self, request: OpenRequest, cancel: Cancellation) -> Result<Opened, ServiceError> {
        self.inner.preview(request, cancel)
    }
    fn record_resume(&self, id: &SnapshotId) -> Result<(), ServiceError> {
        self.inner.record_resume(id)
    }
    fn record_install(&self, snapshot: &Snapshot) -> Result<(), ServiceError> {
        self.inner.record_install(snapshot)
    }
    fn save_draft(&self, draft: Draft) -> Result<u64, ServiceError> {
        self.inner.save_draft(draft)
    }
    fn discard_draft(&self, id: DraftId, version: u64) -> Result<(), ServiceError> {
        self.inner.discard_draft(id, version)
    }
    fn save_view(&self, snapshot: &SnapshotId, view: SavedView) -> Result<(), ServiceError> {
        self.inner.save_view(snapshot, view)
    }
    fn settings(&self) -> Result<Settings, ServiceError> {
        self.inner.settings()
    }
    fn save_settings(&self, settings: Settings) -> Result<(), ServiceError> {
        self.inner.save_settings(settings)
    }
    fn recent(&self) -> Result<Vec<RecentSession>, ServiceError> {
        self.inner.recent()
    }
    fn prepare(
        &self,
        snapshot: &SnapshotId,
        drafts: Vec<Draft>,
        verdict: Verdict,
        summary: String,
    ) -> Result<PreparedReview, ServiceError> {
        self.inner.prepare(snapshot, drafts, verdict, summary)
    }
    fn publish(&self, prepared: PreparedReview) -> Result<OutboxEntry, ServiceError> {
        self.inner.publish(prepared)
    }
    fn outbox(&self) -> Result<Vec<OutboxEntry>, ServiceError> {
        self.inner.outbox()
    }
    fn reconcile(&self, operation: OperationId) -> Result<OutboxEntry, ServiceError> {
        self.inner.reconcile(operation)
    }
    fn export(&self, context: ContextExport, destination: PathBuf) -> Result<(), ServiceError> {
        self.inner.export(context, destination)
    }
    fn writes_enabled(&self) -> bool {
        self.inner.writes_enabled()
    }
    fn fresh_id(&self) -> String {
        self.inner.fresh_id()
    }
    fn providers(&self) -> Vec<Arc<dyn ReviewRules>> {
        self.inner.providers()
    }
}

fn entire_remote(pr: u64, head: &str) -> RemoteTarget {
    RemoteTarget {
        provider: ProviderId::ENTIRE,
        repository: RepositoryKey {
            host: "entire.com".into(),
            id: 0,
            owner: "acme".into(),
            name: "widget".into(),
        },
        account: "account_1".into(),
        pr,
        target_tip: "a".repeat(40),
        comparison_base: "c".repeat(40),
        head: head.into(),
        open: true,
        draft: false,
        merged: false,
        pending_review: false,
        compare: None,
        entire: Some(EntireTarget {
            forge: "et".into(),
            repository_id: "repo_test".into(),
            placement_id: "01JBBBBBBBBBBBBBBBBBBBBBBB".into(),
            change_id: "01JEEEEEEEEEEEEEEEEEEEEEEE".into(),
            api_origin: "https://aws-eu-west-1.api.entire.io".into(),
            address: format!("https://entire.com/et/acme/-/trails/42/changes/widget/{pr}"),
            project_trail_id: Some("01JDDDDDDDDDDDDDDDDDDDDDDD".into()),
        }),
    }
}

fn review_with(title: &str, pr: u64, head: &str, files: &[(&str, &str)]) -> Opened {
    let mut patch = String::new();
    for (path, body) in files {
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+{body}\n"
        ));
    }
    let report = parse_patch(patch.as_bytes(), Default::default()).unwrap();
    let snapshot = Snapshot::with_origin(
        title.into(),
        report,
        Some(entire_remote(pr, head)),
        vec![],
        format!("fixture:{title}"),
    );
    Opened {
        snapshot,
        drafts: vec![],
        view: SavedView::default(),
    }
}

fn review(files: &[(&str, &str)]) -> Opened {
    let head = "b".repeat(40);
    review_with("change", 7, &head, files)
}

fn row(id: &str, agent: &str, files: &[&str], sessions: Option<u32>) -> CheckpointRow {
    CheckpointRow {
        id: id.into(),
        agent: Some(agent.into()),
        created_at: Some("2026-11-08T10:15:00Z".into()),
        commit: "b".repeat(40),
        files: files.iter().map(|f| (*f).into()).collect(),
        session_count: sessions,
    }
}

fn available(rows: Vec<CheckpointRow>) -> CheckpointReport {
    CheckpointReport {
        commits: vec![diffz_core::review_details::CheckpointCommit {
            sha: "b".repeat(40),
            subject: Some("Add reporting".into()),
        }],
        status: CheckpointStatus::Available {
            capped_at: None,
            commits_capped_at: None,
        },
        rows,
    }
}

fn settle(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) {
    window.render_frame(cx);
    window.render_frame(cx);
}

fn workbench_with(
    cx: &mut TestAppContext,
    services: Arc<dyn WorkbenchServices>,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(1400.), px(900.)));
    visual.update(|_, cx| {
        app.update(cx, |app, _| app.services = services);
    });
    (app, visual)
}

fn open_sessions(
    app: &Entity<Workbench>,
    visual: &mut VisualTestContext,
    review: Opened,
    park: bool,
) {
    visual.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.showing_home = false;
            app.files_visible = true;
            app.inspector_visible = true;
            app.choose_kind(ContextKind::Sessions, window, cx);
        });
    });
    if park {
        visual.run_until_parked();
    }
    visual.update(settle);
}

fn visible_paths(app: &Workbench) -> Vec<String> {
    let snapshot = &app.active.as_ref().unwrap().snapshot;
    app.browser
        .visible_files
        .iter()
        .filter_map(|id| snapshot.file(id).map(|f| f.display_path()))
        .collect()
}

#[gpui_kit::test]
fn timeline_keeps_commits_without_checkpoints_and_reveals_matching_paths(cx: &mut TestAppContext) {
    let mut report = available(vec![row("cp_one", "Codex", &["a.rs", "b.rs"], Some(1))]);
    report.commits.insert(
        0,
        diffz_core::review_details::CheckpointCommit {
            sha: "a".repeat(40),
            subject: Some("Prepare release".into()),
        },
    );
    let services = Arc::new(TestServices::new([Reply::Report(report)]));
    let (app, visual) = workbench_with(cx, services);
    open_sessions(&app, visual, review(&[("a.rs", "1"), ("b.rs", "2")]), true);
    visual.update(|w, cx| {
        let commit = w.find(("checkpoint-commit", 0usize));
        assert_eq!(commit.label(), Some("Prepare release"));
        assert_eq!(commit.description(), Some("No listed checkpoint"));
        w.click(("checkpoint", 0usize), cx);
        settle(w, cx);
        let agent = w.find(("checkpoint", 0usize)).bounds();
        let first = w.find("checkpoint-file-0-0").bounds();
        let second = w.find("checkpoint-file-0-1").bounds();
        assert!(first.left() > agent.left());
        assert!(first.top() >= agent.bottom() + crate::design::SPACE_4);
        assert!(second.top() >= first.bottom() + crate::design::SPACE_4);
        w.click("checkpoint-file-0-1", cx);
        settle(w, cx);
        let active = app.read(cx).active.as_ref().unwrap();
        assert_eq!(
            active.view.selected_file.as_ref(),
            Some(&active.snapshot.patch.files[1].id)
        );
    });
}

#[gpui_kit::test]
fn two_sessions_filter_overlapping_files_and_show_outside_diff_summary(cx: &mut TestAppContext) {
    let report = available(vec![
        row(
            "cp_current_01",
            "Claude Code",
            &["a.rs", "b.rs", "outside/notes.md"],
            Some(2),
        ),
        row(
            "2026-12/session:a1b2",
            "Codex",
            &["b.rs", "c.rs", "other/outside.rs"],
            Some(1),
        ),
    ]);
    let services = Arc::new(TestServices::new([Reply::Report(report)]));
    let (app, visual) = workbench_with(cx, services);
    open_sessions(
        &app,
        visual,
        review(&[("a.rs", "1"), ("b.rs", "2"), ("c.rs", "3")]),
        true,
    );
    visual.update(|window, cx| {
        let app_ref = app.read(cx);
        assert_eq!(
            visible_paths(app_ref),
            ["a.rs", "b.rs", "c.rs"],
            "all diff files show before filtering"
        );
        assert!(window.try_find(("checkpoint", 0usize)).is_some());
        assert!(window.try_find(("checkpoint", 1usize)).is_some());
        let outside = window
            .find("checkpoints-outside-diff")
            .label()
            .unwrap()
            .to_owned();
        assert!(outside.contains("outside/notes.md"), "{outside}");
        assert!(outside.contains("other/outside.rs"), "{outside}");
        for index in 0..3usize {
            assert!(
                window.try_find(("tree-session", index)).is_some(),
                "touched file {index} carries the subtle session chip"
            );
        }
        window.click(("checkpoint", 0usize), cx);
        settle(window, cx);
    });
    visual.update(|_, cx| {
        let app_ref = app.read(cx);
        assert_eq!(
            app_ref.checkpoints.session_filter.as_deref(),
            Some("cp_current_01")
        );
        assert_eq!(visible_paths(app_ref), ["a.rs", "b.rs"]);
        assert!(app_ref.active.as_ref().unwrap().snapshot.remote.is_some());
    });
    visual.update(|window, cx| {
        assert!(window.try_find("session-filter-clear").is_some());
        window.click(("checkpoint", 1usize), cx);
        settle(window, cx);
    });
    visual.update(|_, cx| {
        let app_ref = app.read(cx);
        assert_eq!(
            app_ref.checkpoints.session_filter.as_deref(),
            Some("2026-12/session:a1b2")
        );
        assert_eq!(visible_paths(app_ref), ["b.rs", "c.rs"]);
    });
    visual.update(|window, cx| {
        assert!(window.try_find("session-filter-clear").is_some());
        window.click("session-filter-clear", cx);
        settle(window, cx);
    });
    visual.update(|window, cx| {
        let app_ref = app.read(cx);
        assert_eq!(app_ref.checkpoints.session_filter, None);
        assert_eq!(visible_paths(app_ref), ["a.rs", "b.rs", "c.rs"]);
        assert!(window.try_find("session-filter-clear").is_none());
    });
}

#[gpui_kit::test]
fn checkpoint_notes_stay_out_of_the_annotations_tab_and_count(cx: &mut TestAppContext) {
    use diffz_core::review_details::is_checkpoint_annotation;
    let report = available(vec![row("cp", "Claude Code", &["a.rs"], Some(1))]);
    let services = Arc::new(TestServices::new([Reply::Report(report)]));
    let (app, visual) = workbench_with(cx, services);
    open_sessions(&app, visual, review(&[("a.rs", "1")]), true);
    visual.update(|window, cx| {
        let app_ref = app.read(cx);
        assert!(
            app_ref.annotations.iter().any(is_checkpoint_annotation),
            "the tree and diff still receive the file-level checkpoint note"
        );
        assert_eq!(
            app_ref.kind_count(ContextKind::Annotations),
            Some(0),
            "checkpoint notes must not inflate the Annotations count"
        );
        app.update(cx, |app, cx| {
            app.choose_kind(ContextKind::Annotations, window, cx)
        });
        settle(window, cx);
    });
    visual.update(|window, cx| {
        assert!(window.try_find("annotations-empty").is_some());
        assert!(window.try_find(("annotation", 0usize)).is_none());
        assert!(
            window
                .try_find_by_label("Touched by an agent session")
                .is_none(),
            "checkpoint notes must not appear in the Annotations list"
        );
        let _ = cx;
    });
}

#[gpui_kit::test]
fn typing_a_filter_while_a_session_filter_is_active_does_not_jump_the_file(
    cx: &mut TestAppContext,
) {
    let report = available(vec![row("cp", "Claude Code", &["a.rs", "b.rs"], Some(1))]);
    let services = Arc::new(TestServices::new([Reply::Report(report)]));
    let (app, visual) = workbench_with(cx, services);
    open_sessions(&app, visual, review(&[("a.rs", "1"), ("b.rs", "2")]), true);
    let b_id = visual.update(|_, cx| {
        let app_ref = app.read(cx);
        let b = app_ref.active.as_ref().unwrap().snapshot.patch.files[1]
            .id
            .clone();
        app.update(cx, |app, cx| app.select_file(b.clone(), cx));
        b
    });
    visual.update(|window, cx| {
        window.click(("checkpoint", 0usize), cx);
        settle(window, cx);
    });
    visual.update(|window, cx| {
        let app_ref = app.read(cx);
        assert_eq!(app_ref.checkpoints.session_filter.as_deref(), Some("cp"));
        assert_eq!(visible_paths(app_ref), ["a.rs", "b.rs"]);
        assert_eq!(app_ref.viewport.as_ref().unwrap().borrow().file, b_id);
        app_ref.filter_input.clone().update(cx, |input, cx| {
            input.set_value("a.rs", window, cx);
            cx.emit(super::InputEvent::Change);
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        let app_ref = app.read(cx);
        assert_eq!(visible_paths(app_ref), ["a.rs"]);
        assert_eq!(
            app_ref.viewport.as_ref().unwrap().borrow().file,
            b_id,
            "typing in the search box must not jump the selected file"
        );
        settle(window, cx);
    });
}

#[gpui_kit::test]
fn capped_results_are_labelled(cx: &mut TestAppContext) {
    let report = CheckpointReport {
        commits: vec![diffz_core::review_details::CheckpointCommit {
            sha: "b".repeat(40),
            subject: None,
        }],
        status: CheckpointStatus::Available {
            capped_at: Some(50),
            commits_capped_at: None,
        },
        rows: vec![row("cp_0", "Claude Code", &["a.rs"], Some(1))],
    };
    let services = Arc::new(TestServices::new([Reply::Report(report)]));
    let (app, visual) = workbench_with(cx, services);
    open_sessions(&app, visual, review(&[("a.rs", "1")]), true);
    visual.update(|window, cx| {
        assert_eq!(
            window.find("checkpoints-capped").label(),
            Some("Result capped at 50")
        );
        let _ = cx;
    });
}

#[gpui_kit::test]
fn inaccessible_checkpoint_storage_is_stated_not_called_empty(cx: &mut TestAppContext) {
    for label in ["checkpoint-status", "permission-404"] {
        let services = Arc::new(TestServices::new([Reply::Report(
            CheckpointReport::inaccessible(),
        )]));
        let (app, visual) = workbench_with(cx, services);
        open_sessions(&app, visual, review(&[("a.rs", label)]), true);
        visual.update(|window, _| {
            assert_eq!(
                window.find("checkpoints-status").label(),
                Some("Checkpoint storage is not accessible to you."),
                "{label}"
            );
            assert!(window.try_find("checkpoints-empty").is_none());
            assert!(window.try_find(("checkpoint", 0usize)).is_none());
        });
    }
}

#[gpui_kit::test]
fn an_empty_available_list_has_the_non_exhaustive_sentence(cx: &mut TestAppContext) {
    let services = Arc::new(TestServices::new([Reply::Report(available(vec![]))]));
    let (app, visual) = workbench_with(cx, services);
    open_sessions(&app, visual, review(&[("a.rs", "1")]), true);
    visual.update(|window, _| {
        assert_eq!(
            window.find("checkpoints-empty").label(),
            Some(
                "Entire reports no checkpoints for these commits. This does not rule out unrecorded work."
            )
        );
        assert!(window.try_find(("checkpoint", 0usize)).is_none());
        assert!(window.try_find(("checkpoint-commit", 0usize)).is_none());
    });
}

#[gpui_kit::test]
fn a_failed_checkpoint_read_never_labels_files_and_leaves_the_diff_usable(cx: &mut TestAppContext) {
    let services = Arc::new(TestServices::new([Reply::Error(
        "network unavailable".into(),
    )]));
    let (app, visual) = workbench_with(cx, services);
    open_sessions(&app, visual, review(&[("a.rs", "1"), ("b.rs", "2")]), true);
    visual.update(|window, cx| {
        assert_eq!(
            window.find("checkpoints-status").label(),
            Some("Checkpoints unavailable")
        );
        let app_ref = app.read(cx);
        assert_eq!(visible_paths(app_ref), ["a.rs", "b.rs"]);
        assert!(app_ref.viewport.is_some());
        assert!(app_ref.annotations.is_empty());
        for index in 0..2usize {
            assert!(window.try_find(("tree-session", index)).is_none());
        }
        // The tree carries no session badge or "not in a session" filter.
        assert!(window.try_find("session-filter-clear").is_none());
        for row in app_ref.browser.rows.iter() {
            assert!(
                !row.label.to_lowercase().contains("not in a session"),
                "{}",
                row.label
            );
        }
    });
}

#[gpui_kit::test]
fn opening_a_change_never_waits_for_the_checkpoint_read(cx: &mut TestAppContext) {
    let services = Arc::new(TestServices::new([Reply::Report(available(vec![row(
        "cp_0",
        "Claude Code",
        &["a.rs"],
        Some(1),
    )]))]));
    let (app, visual) = workbench_with(cx, services.clone());
    open_sessions(&app, visual, review(&[("a.rs", "1")]), false);
    visual.update(|window, cx| {
        let app_ref = app.read(cx);
        assert!(app_ref.active.is_some(), "the review is on screen");
        assert!(
            matches!(app_ref.checkpoints.load, Load::Loading),
            "the checkpoint read is still running after install returned"
        );
        assert_eq!(visible_paths(app_ref), ["a.rs"]);
        let _ = window;
        let _ = cx;
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        let app_ref = app.read(cx);
        assert!(app_ref.checkpoints_complete().is_some());
        assert_eq!(services.reads.load(Ordering::SeqCst), 1);
    });
}

#[gpui_kit::test]
fn switching_changes_mid_read_keeps_the_new_review_and_its_saved_state(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let inner = Arc::new(diffz_adapters::service::Services::new(dir.path(), false).unwrap());
    let head_a = "b".repeat(40);
    let head_b = "d".repeat(40);
    let source_a = review_with("A", 7, &head_a, &[("a.rs", "a")]);
    let source_b = review_with("B", 8, &head_b, &[("b.rs", "b")]);
    let id_a = source_a.snapshot.id.clone();
    let id_b = source_b.snapshot.id.clone();
    let report_a = available(vec![row("cp_a", "Claude Code", &["a.rs"], Some(1))]);
    let report_b = available(vec![row("cp_b", "Codex", &["b.rs"], Some(1))]);
    let wrapped = Arc::new(WrappedServices::new(
        inner.clone(),
        [Reply::Report(report_a), Reply::Report(report_b)],
    ));
    let (app, visual) = workbench_with(cx, wrapped);
    let saved_before_b = {
        visual.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.install(source_a, vec![], cx);
                assert!(matches!(app.checkpoints.load, Load::Loading));
                // Switch Changes before the first checkpoint read finishes.
                app.install(source_b, vec![], cx);
                assert!(matches!(app.checkpoints.load, Load::Loading));
                app.showing_home = false;
                app.inspector_visible = true;
                app.choose_kind(ContextKind::Sessions, window, cx);
            });
        });
        visual.run_until_parked();
        visual.update(settle);
        inner
            .open(OpenRequest::Resume(id_b.clone()), Cancellation::default())
            .unwrap()
    };
    visual.update(|_, cx| {
        let app_ref = app.read(cx);
        assert_eq!(
            app_ref.active.as_ref().unwrap().snapshot.id,
            id_b,
            "the first Change's late checkpoint result installed nothing"
        );
        let report = app_ref.checkpoints_complete().unwrap();
        assert_eq!(report.rows[0].id, "cp_b");
        assert_eq!(report.rows.len(), 1);
    });
    let saved_b_after = inner
        .open(OpenRequest::Resume(id_b.clone()), Cancellation::default())
        .unwrap();
    assert_eq!(
        serde_json::to_string(&saved_before_b.snapshot).unwrap(),
        serde_json::to_string(&saved_b_after.snapshot).unwrap()
    );
    assert_eq!(
        serde_json::to_string(&saved_before_b.view).unwrap(),
        serde_json::to_string(&saved_b_after.view).unwrap()
    );
    let saved_a = inner
        .open(OpenRequest::Resume(id_a.clone()), Cancellation::default())
        .unwrap();
    assert_eq!(saved_a.snapshot.id, id_a);
    let text = serde_json::to_string(&saved_a.snapshot).unwrap();
    for checkpoint in ["cp_a", "cp_b", "Claude Code", "Codex"] {
        assert!(!text.contains(checkpoint), "{checkpoint} was saved");
    }
}

#[test]
fn stale_checkpoint_tickets_and_resets_are_dropped() {
    let id = SnapshotId("review".into());
    let mut state = super::conversation::CheckpointsState::default();
    let old = state.begin(&id, "head");
    state.reset();
    assert!(old.cancel.cancelled());
    assert!(!state.finish(&old, Some((&id, "head")), Ok(available(vec![]))));
    assert!(matches!(state.load, Load::NotLoaded));
    let current = state.begin(&id, "head");
    assert!(state.finish(
        &current,
        Some((&id, "head")),
        Ok(available(vec![row("cp", "Agent", &["a.rs"], None)]))
    ));
    assert!(!state.finish(&current, Some((&id, "head")), Ok(available(vec![]))));
    state.session_filter = Some("cp".into());
    state.reset();
    assert_eq!(state.session_filter, None);
    assert!(current.cancel.cancelled());
}

#[gpui_kit::test]
fn home_cancels_in_flight_checkpoints_and_reloads_on_return_while_keeping_loaded_state(
    cx: &mut TestAppContext,
) {
    let report = available(vec![row("cp_one", "Claude Code", &["a.rs"], Some(1))]);
    let services = Arc::new(TestServices::new([
        Reply::Report(report.clone()),
        Reply::Report(report),
    ]));
    let (app, visual) = workbench_with(cx, services.clone());
    // 1. Going Home while checkpoints are still Loading cancels the read, and
    // returning to the reader reloads them.
    open_sessions(&app, visual, review(&[("a.rs", "1")]), false);
    visual.update(|window, cx| {
        app.update(cx, |app, cx| {
            assert!(matches!(app.checkpoints.load, Load::Loading));
            app.enter_home(window, cx);
            assert!(matches!(app.checkpoints.load, Load::NotLoaded));
        });
    });
    visual.run_until_parked();
    visual.update(|_, cx| {
        app.update(cx, |app, cx| {
            assert!(
                matches!(app.checkpoints.load, Load::NotLoaded),
                "cancelled ticket dropped late reply"
            );
            app.return_to_reader(cx);
            assert!(matches!(app.checkpoints.load, Load::Loading));
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(app.checkpoints_complete().unwrap().rows[0].id, "cp_one");
            // 2. Once conversation and checkpoints are already loaded, going
            // Home and returning preserves both without forcing a reload.
            let (id, head) = app.shown_source().unwrap();
            let conv_ticket = app.conversation.begin(&id, &head);
            assert!(app.conversation.finish(
                &conv_ticket,
                Some((&id, head.as_str())),
                Ok(super::conversation::Rows {
                    more: false,
                    rows: vec![],
                }),
            ));
            app.enter_home(window, cx);
            assert!(
                matches!(app.conversation.list, Load::Loaded(_)),
                "loaded conversation must survive a trip to Home"
            );
            assert!(
                matches!(app.checkpoints.load, Load::Loaded(_)),
                "loaded checkpoints must survive a trip to Home"
            );
            app.return_to_reader(cx);
            assert!(matches!(app.conversation.list, Load::Loaded(_)));
            assert_eq!(app.checkpoints_complete().unwrap().rows[0].id, "cp_one");
        });
    });
    assert_eq!(services.reads.load(Ordering::SeqCst), 2);
}

#[gpui_kit::test]
fn checkpoint_metadata_never_reaches_sqlite(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let inner = Arc::new(diffz_adapters::service::Services::new(dir.path(), false).unwrap());
    let report = available(vec![row(
        "cp_session_one",
        "Claude Code",
        &["a.rs", "outside/notes.md"],
        Some(2),
    )]);
    let services = Arc::new(WrappedServices::new(inner.clone(), [Reply::Report(report)]));
    let (app, visual) = workbench_with(cx, services);
    let head = "b".repeat(40);
    let mut source = review_with("clean", 7, &head, &[("a.rs", "new")]);
    source.snapshot.overview.notices.push(ReviewNotice::Fact(
        "Saved without checkpoint metadata".into(),
    ));
    open_sessions(&app, visual, source, true);
    let (debug, active_id) = visual.update(|_, cx| {
        let app_ref = app.read(cx);
        assert_eq!(
            app_ref.checkpoints_complete().unwrap().rows[0].id,
            "cp_session_one"
        );
        (
            format!(
                "{:?} {:?}",
                app_ref.checkpoints.load,
                app_ref.active.as_ref().unwrap().snapshot.overview
            ),
            app_ref.active.as_ref().unwrap().snapshot.id.clone(),
        )
    });
    assert!(debug.contains("cp_session_one"));
    let saved = inner
        .open(OpenRequest::Resume(active_id), Cancellation::default())
        .unwrap();
    let serialized = serde_json::to_string(&saved.snapshot).unwrap();
    for private in [
        "PRIVATE CHECKPOINT PROMPT MUST NOT PERSIST",
        "PRIVATE CHECKPOINT SUMMARY MUST NOT PERSIST",
        "PRIVATE CHECKPOINT TRANSCRIPT MUST NOT PERSIST",
    ] {
        assert!(!debug.contains(private), "{private} appeared in UI state");
    }
    for persisted in [
        "PRIVATE CHECKPOINT PROMPT MUST NOT PERSIST",
        "PRIVATE CHECKPOINT SUMMARY MUST NOT PERSIST",
        "PRIVATE CHECKPOINT TRANSCRIPT MUST NOT PERSIST",
        "cp_session_one",
        "Claude Code",
    ] {
        assert!(!serialized.contains(persisted), "{persisted} was saved");
    }
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            for private in [
                "PRIVATE CHECKPOINT PROMPT MUST NOT PERSIST",
                "PRIVATE CHECKPOINT SUMMARY MUST NOT PERSIST",
                "PRIVATE CHECKPOINT TRANSCRIPT MUST NOT PERSIST",
                "cp_session_one",
                "Claude Code",
            ] {
                assert!(
                    !text.contains(private),
                    "{private} was persisted in {path:?}"
                );
            }
        }
    }
}

#[cfg(unix)]
#[gpui_kit::test]
fn real_entire_fixture_checkpoints_render_without_transcripts(cx: &mut TestAppContext) {
    use diffz_adapters::{
        entire::{EntireProvider, EntireReader, TrailAddress},
        service::Services,
    };
    let dir = tempfile::tempdir().unwrap();
    let (entire, curl) = super::entire_fixture::install(dir.path(), "normal");
    let reader = EntireReader::with_curl(entire, curl);
    let snapshot = reader
        .snapshot(
            &TrailAddress::parse("https://entire.com/et/acme/-/trails/42/changes/widget/7")
                .unwrap(),
            Cancellation::default(),
        )
        .unwrap();
    let state = dir.path().join("state");
    let mut services = Services::new(&state, false).unwrap();
    services.register(Arc::new(EntireProvider::new(Some(Arc::new(reader)))), false);
    let services = Arc::new(services);
    let (app, visual) = workbench_with(cx, services.clone());
    open_sessions(
        &app,
        visual,
        Opened {
            snapshot: snapshot.clone(),
            drafts: vec![],
            view: SavedView::default(),
        },
        true,
    );
    let debug = visual.update(|_, cx| format!("{:?}", app.read(cx).checkpoints.load));
    assert!(debug.contains("cp_session_one"), "{debug}");
    assert!(debug.contains("2026-12/session:a1b2"), "{debug}");
    let saved = services
        .open(
            OpenRequest::Resume(snapshot.id.clone()),
            Cancellation::default(),
        )
        .unwrap();
    let serialized = serde_json::to_string(&saved.snapshot).unwrap();
    for private in [
        "PRIVATE CHECKPOINT PROMPT MUST NOT PERSIST",
        "PRIVATE CHECKPOINT SUMMARY MUST NOT PERSIST",
        "PRIVATE CHECKPOINT TRANSCRIPT MUST NOT PERSIST",
        "PRIVATE SESSION PROMPT MUST NOT PERSIST",
    ] {
        assert!(!debug.contains(private), "{private} appeared in UI state");
        assert!(!serialized.contains(private), "{private} was saved");
    }
    assert!(
        !serialized.contains("cp_session_one"),
        "checkpoint id was saved"
    );
    for entry in std::fs::read_dir(&state).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            for private in [
                "PRIVATE CHECKPOINT PROMPT MUST NOT PERSIST",
                "PRIVATE CHECKPOINT SUMMARY MUST NOT PERSIST",
                "PRIVATE CHECKPOINT TRANSCRIPT MUST NOT PERSIST",
                "cp_session_one",
            ] {
                assert!(
                    !text.contains(private),
                    "{private} was persisted in {path:?}"
                );
            }
        }
    }
}
