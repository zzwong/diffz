//! The lens file loader: it runs after install and only the review it began for takes its result.
use super::{Workbench, rich_ownership_test::opened};
use diffz_core::{
    domain::*,
    export::ContextExport,
    patch::FileChange,
    provider::*,
    registry::Registry,
    review::*,
    revisions::{FileClaim, FileRead, RevisionFiles},
};
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Reader {
    reads: Mutex<Vec<(String, Side)>>,
    /// Cancelled from inside the first read, as installing another review would.
    switch_during_read: Mutex<Option<Cancellation>>,
    next: Mutex<Option<Opened>>,
    tag: Mutex<String>,
}
impl WorkbenchServices for Reader {
    fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        panic!("unexpected open")
    }
    fn preview(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        self.next
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| ServiceError::from("no queued preview"))
    }
    fn read_file(&self, s: &Snapshot, file: &FileId, side: Side, _: Cancellation) -> FileRead {
        let path = s.file(file).unwrap().display_path();
        self.reads.lock().unwrap().push((path.clone(), side));
        if let Some(cancel) = self.switch_during_read.lock().unwrap().take() {
            cancel.cancel();
        }
        let tag = self.tag.lock().unwrap().clone();
        if path == "Cargo.lock" {
            // Valid empty lockfile so the dependencies comparison succeeds on both sides.
            return FileRead::Text(format!("version = 4\n# {side:?}{tag}\n").into());
        }
        FileRead::Text(format!("{side:?} {path}{tag}").into())
    }
    fn save_draft(&self, _: Draft) -> Result<u64, ServiceError> {
        panic!("unexpected write")
    }
    fn discard_draft(&self, _: DraftId, _: u64) -> Result<(), ServiceError> {
        panic!("unexpected discard")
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
        "reader".into()
    }
}
/// Claims every Rust file, so a review of other files starts no loader.
struct RustFiles;
impl FileClaim for RustFiles {
    fn id(&self) -> &str {
        "rust"
    }
    fn reads(&self, file: &FileChange) -> bool {
        file.display_path().ends_with(".rs")
    }
}
/// A second claim over the same files.
struct AlsoRust;
impl FileClaim for AlsoRust {
    fn id(&self) -> &str {
        "rust-too"
    }
    fn reads(&self, file: &FileChange) -> bool {
        file.display_path().ends_with(".rs")
    }
}
fn workbench_with_claims(
    cx: &mut TestAppContext,
    reader: Arc<Reader>,
    claims: Vec<Arc<dyn FileClaim>>,
) -> (AnyWindowHandle, Entity<Workbench>) {
    cx.update(gpui_kit::init);
    let mut registry = Registry::default();
    for claim in claims {
        registry.add_file_claim(claim);
    }
    cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Workbench::new(reader, Arc::new(registry), None, None, window, cx))
        })
        .unwrap()
    })
}
fn workbench(cx: &mut TestAppContext, reader: Arc<Reader>) -> (AnyWindowHandle, Entity<Workbench>) {
    workbench_with_claims(cx, reader, vec![Arc::new(RustFiles)])
}
fn two_files() -> Opened {
    let mut review = opened("a.rs", "new");
    let second = opened("b.rs", "new").snapshot.patch.files.remove(0);
    review.snapshot.patch.files.push(second);
    review.snapshot = Snapshot::new(review.snapshot.title, review.snapshot.patch, None, vec![]);
    review
}

#[gpui_kit::test]
fn files_are_read_after_install_for_the_review_still_open(cx: &mut TestAppContext) {
    let reader = Arc::new(Reader::default());
    let (window, workbench) = workbench(cx, reader.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("first.rs", "new"), vec![], cx);
            assert!(app.active.is_some());
            assert!(app.revisions.is_none(), "install does not wait for reads");
            app.install(opened("second.rs", "new"), vec![], cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        let files = app.revisions.as_ref().expect("the open review's files");
        let path = RepoPath::new(b"second.rs".to_vec()).unwrap();
        assert_eq!(
            files.file(Side::Right, &path),
            Some(&FileRead::Text("Right second.rs".into()))
        );
        let first = RepoPath::new(b"first.rs".to_vec()).unwrap();
        assert_eq!(files.file(Side::Left, &first), None);
        assert_eq!(
            *reader.reads.lock().unwrap(),
            [
                ("second.rs".to_string(), Side::Left),
                ("second.rs".to_string(), Side::Right)
            ],
            "the replaced review's loader started no read"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_read_finished_for_a_review_since_replaced_installs_nothing(cx: &mut TestAppContext) {
    let reader = Arc::new(Reader::default());
    let (window, workbench) = workbench(cx, reader.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| app.install(two_files(), vec![], cx));
    })
    .unwrap();
    // Run single tasks until the loader's reads are done but before its result reaches the
    // window, then open a review the claim reads nothing from.
    while reader.reads.lock().unwrap().len() < 4 {
        assert!(cx.executor().tick(), "the loader stalled");
    }
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(app.revisions.is_none(), "the result has not landed yet");
            app.install(opened("notes.md", "new"), vec![], cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        assert!(workbench.read(cx).revisions.is_none());
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_loader_cancelled_during_a_read_starts_no_other_and_installs_nothing(cx: &mut TestAppContext) {
    let reader = Arc::new(Reader::default());
    let (window, workbench) = workbench(cx, reader.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(two_files(), vec![], cx);
            *reader.switch_during_read.lock().unwrap() = Some(app.revisions_cancel.clone());
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        assert!(workbench.read(cx).revisions.is_none());
        assert_eq!(reader.reads.lock().unwrap().len(), 1);
    })
    .unwrap();
}

#[gpui_kit::test]
fn disabled_claims_skip_reads_and_reenable_uses_only_this_reviews_cache(cx: &mut TestAppContext) {
    let reader = Arc::new(Reader::default());
    let (window, app) = workbench(cx, reader.clone());
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.settings.lenses_off.insert("rust".into());
            app.install(opened("a.rs", "new"), vec![], cx);
        })
    })
    .unwrap();
    cx.run_until_parked();
    assert!(reader.reads.lock().unwrap().is_empty());
    for enabled in [true, false, true] {
        cx.update_window(window, |_, _, cx| {
            app.update(cx, |app, cx| {
                if enabled {
                    app.settings.lenses_off.remove("rust");
                } else {
                    app.settings.lenses_off.insert("rust".into());
                }
                app.read_revisions(cx);
            })
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(reader.reads.lock().unwrap().len(), 2);
    }
    cx.update_window(window, |_, _, cx| {
        app.update(cx, |app, cx| {
            app.install(opened("a.rs", "later"), vec![], cx)
        })
    })
    .unwrap();
    cx.run_until_parked();
    assert_eq!(reader.reads.lock().unwrap().len(), 4);
}

#[gpui_kit::test]
fn toggling_a_lens_off_during_a_read_keeps_it_off_and_drops_the_stale_result(
    cx: &mut TestAppContext,
) {
    let reader = Arc::new(Reader::default());
    let (window, workbench) = workbench(cx, reader.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| app.install(opened("a.rs", "new"), vec![], cx));
    })
    .unwrap();
    // Let the background read finish before its result reaches the window.
    while reader.reads.lock().unwrap().len() < 2 {
        assert!(cx.executor().tick(), "the loader stalled");
    }
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(app.revisions.is_none(), "the result has not landed yet");
            app.toggle_lens("rust", cx);
            assert!(app.settings.lenses_off.contains("rust"));
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        assert!(app.settings.lenses_off.contains("rust"));
        assert!(app.lenses.comparisons.is_empty());
        assert!(app.lenses.pending.is_empty());
        assert!(
            app.revisions.is_none(),
            "the stale read installed its files after the lens was switched off"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn disabling_one_of_two_claims_sharing_a_file_keeps_the_other_working(cx: &mut TestAppContext) {
    let reader = Arc::new(Reader::default());
    let (window, workbench) = workbench_with_claims(
        cx,
        reader.clone(),
        vec![Arc::new(RustFiles), Arc::new(AlsoRust)],
    );
    let path = RepoPath::new(b"a.rs".to_vec()).unwrap();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            let files = app.revisions.as_ref().expect("both claims share one read");
            assert_eq!(
                files.file(Side::Right, &path),
                Some(&FileRead::Text("Right a.rs".into()))
            );
            assert_eq!(
                reader.reads.lock().unwrap().len(),
                2,
                "the shared file is read once per side"
            );
            app.toggle_lens("rust", cx);
            assert!(app.settings.lenses_off.contains("rust"));
            assert_eq!(app.lenses.pending, vec!["rust-too".to_string()]);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        let files = app
            .revisions
            .as_ref()
            .expect("the remaining claim keeps its files");
        assert_eq!(
            files.file(Side::Right, &path),
            Some(&FileRead::Text("Right a.rs".into()))
        );
        assert_eq!(
            reader.reads.lock().unwrap().len(),
            2,
            "the cache serves the remaining claim"
        );
        assert!(app.lenses.pending.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn refresh_during_a_revision_read_discards_the_stale_result_and_completes_fresh(
    cx: &mut TestAppContext,
) {
    let reader = Arc::new(Reader::default());
    let review = opened("a.rs", "new");
    *reader.next.lock().unwrap() = Some(review.clone());
    *reader.tag.lock().unwrap() = " stale".into();
    let (window, workbench) = workbench(cx, reader.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| app.install(review, vec![], cx));
    })
    .unwrap();
    // Let the first read finish in the background, but not install its result yet.
    while reader.reads.lock().unwrap().len() < 2 {
        assert!(cx.executor().tick(), "the loader stalled");
    }
    *reader.tag.lock().unwrap() = " fresh".into();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            assert!(app.revisions.is_none());
            app.open(OpenRequest::Fixture("refresh".into()), true, cx);
            assert!(app.loading);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        assert!(!app.loading);
        let files = app.revisions.as_ref().expect("the fresh read completed");
        let path = RepoPath::new(b"a.rs".to_vec()).unwrap();
        assert_eq!(
            files.file(Side::Left, &path),
            Some(&FileRead::Text("Left a.rs fresh".into()))
        );
        assert_eq!(
            files.file(Side::Right, &path),
            Some(&FileRead::Text("Right a.rs fresh".into()))
        );
        assert_eq!(
            reader.reads.lock().unwrap().len(),
            4,
            "the refresh read both sides again instead of reusing the stale load"
        );
        assert!(app.lenses.pending.is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn refresh_offer_during_a_revision_read_keeps_the_read_and_clears_pending(cx: &mut TestAppContext) {
    let reader = Arc::new(Reader::default());
    *reader.next.lock().unwrap() = Some(opened("next.rs", "replacement"));
    let (window, workbench) = workbench_with_claims(
        cx,
        reader.clone(),
        vec![Arc::new(diffz_core::lens::model::Claim("dependencies"))],
    );
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("Cargo.lock", "new"), vec![], cx);
            assert!(!app.lenses.pending.is_empty());
            let generation = app.open_generation;
            app.open(OpenRequest::Fixture("refresh".into()), true, cx);
            assert!(app.open_generation > generation);
            assert!(app.loading);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        assert!(!app.loading);
        assert!(app.offered.is_some(), "refresh returned an offer");
        assert_eq!(
            app.active.as_ref().unwrap().snapshot.patch.files[0].display_path(),
            "Cargo.lock"
        );
        assert!(
            app.lenses.pending.is_empty(),
            "the in-flight read still clears pending"
        );
        assert_eq!(app.lenses.comparisons.len(), 1);
        assert_eq!(app.lenses.comparisons[0].lens, "dependencies");
        assert!(app.revisions.is_some(), "the in-flight read finished");
    })
    .unwrap();
}
