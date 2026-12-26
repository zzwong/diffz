//! Lens reports through every way a snapshot is installed, and their flags in the one
//! annotation list.
use super::{Workbench, rich_ownership_test::rooted_workbench};
use diffz_core::{
    annotation::{Anchor, Annotation, DiffCheck, Severity},
    commits::{CommitFile, CommitInfo, CommitList, Trailer},
    domain::*,
    export::ContextExport,
    lens::{
        Found, Lens, Mark, Spec,
        model::{Change, Comparison, Entity as LensEntity},
        noise::Reason,
    },
    presentation::DisplayRow,
    provider::*,
    registry::Registry,
    review::*,
    revisions::{FileRead, MAX_FILE_BYTES},
};
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, Focusable, TestAppContext, VisualTestContext,
    WindowOptions, px, size, test::TestWindowExt,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

/// Opens whatever was queued last, and keeps settings in memory.
#[derive(Default)]
struct Queued {
    next: Mutex<Option<Opened>>,
    settings: Mutex<Settings>,
    reads: Mutex<HashMap<String, FileRead>>,
}
impl WorkbenchServices for Queued {
    fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        Ok(self.next.lock().unwrap().clone().expect("a queued review"))
    }
    fn preview(&self, r: OpenRequest, c: Cancellation) -> Result<Opened, ServiceError> {
        self.open(r, c)
    }
    fn read_file(&self, snapshot: &Snapshot, file: &FileId, _: Side, _: Cancellation) -> FileRead {
        let path = snapshot
            .file(file)
            .map(|f| f.display_path())
            .unwrap_or_default();
        self.reads
            .lock()
            .unwrap()
            .get(&path)
            .cloned()
            .unwrap_or_else(|| {
                FileRead::Unavailable(
                    "Needs file contents, which this review does not have.".into(),
                )
            })
    }
    fn accept_revision(
        &self,
        opened: &mut Opened,
        initial: Preferences,
    ) -> Result<(), ServiceError> {
        opened.view.preferences = initial;
        Ok(())
    }
    fn save_draft(&self, draft: Draft) -> Result<u64, ServiceError> {
        Ok(draft.version)
    }
    fn discard_draft(&self, _: DraftId, _: u64) -> Result<(), ServiceError> {
        Ok(())
    }
    fn save_view(&self, _: &SnapshotId, _: SavedView) -> Result<(), ServiceError> {
        Ok(())
    }
    fn settings(&self) -> Result<Settings, ServiceError> {
        Ok(self.settings.lock().unwrap().clone())
    }
    fn save_settings(&self, settings: Settings) -> Result<(), ServiceError> {
        *self.settings.lock().unwrap() = settings;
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
        "lens".into()
    }
}

/// Flags each added line reading `flag me`, and counts its runs in the summary.
#[derive(Default)]
struct Flagger(AtomicUsize);
impl Lens for Flagger {
    fn spec(&self) -> Spec {
        Spec {
            id: "flagger",
            title: "Flagger",
            limits: "Test rules only.",
        }
    }
    fn marks(&self, s: &Snapshot, _: &Cancellation) -> Result<Option<Found>, String> {
        let run = self.0.fetch_add(1, Ordering::Relaxed) + 1;
        let mut marks = vec![];
        for file in &s.patch.files {
            for row in file.hunks.iter().flat_map(|h| h.rows.iter()) {
                if let Some(line) = row.new_line()
                    && row.text() == "flag me"
                {
                    marks.push(Mark::Flag(Annotation {
                        anchor: Anchor::Lines {
                            path: file.display_path(),
                            side: Side::Right,
                            start: line,
                            end: line,
                        },
                        severity: Severity::Warning,
                        title: "Flagged".into(),
                        body: None,
                        source: String::new(),
                    }));
                }
            }
        }
        Ok(Some(Found {
            summary: format!("run {run}"),
            marks,
        }))
    }
}

#[derive(Debug)]
struct Choices(Vec<SourceChoice>, Opened);
impl SourceChoices for Choices {
    fn title(&self) -> &str {
        "Choose"
    }
    fn possibly_partial(&self) -> bool {
        false
    }
    fn entries(&self) -> &[SourceChoice] {
        &self.0
    }
    fn open(&self, _: usize, _: Cancellation) -> Result<Opened, ServiceError> {
        Ok(self.1.clone())
    }
}

/// Line 2 has trailing whitespace for the diff check; line 3 is for the lens.
fn review(path: &str) -> Opened {
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,3 @@\n keep\n-old\n+new \n+flag me\n"
    );
    let report = diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
    Opened {
        snapshot: Snapshot::new(path.into(), report, None, vec![]),
        drafts: vec![],
        view: SavedView::default(),
    }
}

fn request() -> OpenRequest {
    OpenRequest::Fixture("lens".into())
}

fn workbench(
    cx: &mut TestAppContext,
    services: Arc<Queued>,
) -> (AnyWindowHandle, Entity<Workbench>, Arc<Flagger>) {
    let lens = Arc::new(Flagger::default());
    let mut registry = Registry::default();
    registry.add_annotator(Arc::new(DiffCheck));
    registry.add_lens(lens.clone());
    let registry = Arc::new(registry);
    cx.update(gpui_kit::init);
    let (window, workbench) =
        crate::test_support::open_window(cx, WindowOptions::default(), |window, cx| {
            cx.new(|cx| Workbench::new(services, registry, None, None, window, cx))
        });
    (window, workbench, lens)
}

fn with<R>(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    workbench: &Entity<Workbench>,
    f: impl FnOnce(&mut Workbench, &mut gpui_kit::Window, &mut gpui_kit::Context<Workbench>) -> R,
) -> R {
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| f(app, window, cx))
    })
    .unwrap()
}

/// (source, path, first line) of each entry in the Annotations tab's list.
fn listed(app: &Workbench) -> Vec<(String, String, u32)> {
    app.annotations
        .iter()
        .map(|n| match &n.anchor {
            Anchor::Lines { path, start, .. } => (n.source.clone(), path.clone(), *start),
            Anchor::File { path } => (n.source.clone(), path.clone(), 0),
        })
        .collect()
}

fn both(path: &str) -> Vec<(String, String, u32)> {
    vec![
        ("diff check".into(), path.into(), 2),
        ("flagger".into(), path.into(), 3),
    ]
}

/// Settles the view save, which waits on a real-time timer the test executor does not run, so
/// a refresh is not refused for unsaved changes.
fn saved(app: &mut Workbench) {
    let a = app.active.as_mut().unwrap();
    a.view_ack = a.view.revision;
}

fn reviewing(app: &Workbench) -> String {
    app.active.as_ref().unwrap().snapshot.patch.files[0].display_path()
}

#[gpui_kit::test]
fn lens_flags_are_listed_at_install_and_join_the_annotators_results(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (window, workbench, _) = workbench(cx, services);
    with(cx, window, &workbench, |app, _, cx| {
        let opened = review("a.txt");
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        assert_eq!(
            listed(app),
            [("flagger".into(), "a.txt".into(), 3)],
            "the lens flag is there before the annotators return"
        );
        let v = app.viewport.as_ref().unwrap().borrow();
        assert_eq!(
            v.markers.severity((Side::Right, 3)),
            Some(Severity::Warning)
        );
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(listed(app), both("a.txt"));
        let v = app.viewport.as_ref().unwrap().borrow();
        assert!(v.markers.severity((Side::Right, 2)).is_some());
        assert!(v.markers.severity((Side::Right, 3)).is_some());
    });
}

#[gpui_kit::test]
fn a_normal_open_installs_the_reports_for_its_snapshot(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    *services.next.lock().unwrap() = Some(review("open.txt"));
    let (window, workbench, _) = workbench(cx, services);
    with(cx, window, &workbench, |app, _, cx| {
        app.open(request(), false, cx)
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(reviewing(app), "open.txt");
        assert_eq!(app.lens_reports.len(), 1);
        assert_eq!(listed(app), both("open.txt"));
    });
}

// Exercise Home's real SQLite read without starting its independent provider sync.
fn show_saved_reviews(app: &mut Workbench, cx: &mut gpui_kit::Context<Workbench>) {
    app.showing_home = true;
    app.refresh_recent(cx);
}

fn saved_reviews() -> (
    tempfile::TempDir,
    Arc<dyn WorkbenchServices>,
    [SnapshotId; 2],
) {
    use diffz_adapters::{service::Services, store::Store};

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let ids = ["a.txt", "b.txt"].map(|path| {
        let mut snapshot = review(path).snapshot;
        snapshot.title = "Defaults".into();
        store.put_snapshot(&snapshot).unwrap();
        store.show_recent(&snapshot.id).unwrap();
        if path == "a.txt" {
            let mut view = SavedView {
                revision: 7,
                ..Default::default()
            };
            view.preferences
                .toggle_reviewed(&snapshot.patch.files[0].id);
            store.save_view(&snapshot.id, &view).unwrap();
        }
        snapshot.id
    });
    drop(store);
    let services = Arc::new(Services::new(dir.path(), false).unwrap());
    (dir, services, ids)
}

#[gpui_kit::test]
fn rejected_source_and_revision_leave_the_installed_review_first(cx: &mut TestAppContext) {
    let (_dir, services, [a, b]) = saved_reviews();
    let (window, workbench, _) = workbench(cx, Default::default());
    with(cx, window, &workbench, |app, _, cx| {
        app.services = services.clone();
        app.open(OpenRequest::Resume(b.clone()), false, cx);
    });
    cx.run_until_parked();
    for revision in [false, true] {
        with(cx, window, &workbench, |app, _, cx| {
            if revision {
                app.offered = Some(super::RevisionOffer {
                    opened: services
                        .preview(OpenRequest::Resume(a.clone()), Default::default())
                        .unwrap(),
                    reports: vec![],
                    progress: None,
                });
                app.accept_offer(cx);
            } else {
                app.open(OpenRequest::Fixture("F01".into()), false, cx);
            }
            app.toggle_reviewed(cx);
        });
        cx.run_until_parked();
        with(cx, window, &workbench, |app, _, _| {
            assert_eq!(reviewing(app), "b.txt");
            assert!(app.unsaved());
        });
        let recent = services.recent().unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].id, b);
        assert_eq!(recent[1].id, a);
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(300));
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn returning_from_home_cancels_a_queued_resume_and_same_active_never_reads(
    cx: &mut TestAppContext,
) {
    let (_dir, services, [a, b]) = saved_reviews();
    let (window, workbench, lens) = workbench(cx, Default::default());
    with(cx, window, &workbench, |app, _, cx| {
        app.services = services.clone();
        app.open(OpenRequest::Resume(b.clone()), false, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, window, cx| {
        show_saved_reviews(app, cx);
        app.open(OpenRequest::Resume(a.clone()), false, cx);
        app.home.focus.focus(window, cx);
        app.command(crate::commands::Command::Cancel, window, cx);
        assert!(!app.showing_home && !app.loading);
    });
    cx.run_until_parked();
    for home in [false, true] {
        services.record_resume(&a).unwrap();
        with(cx, window, &workbench, |app, _, cx| {
            app.showing_home = home;
            app.recent = services.recent().unwrap();
            app.last_request = Some(request());
            app.open(OpenRequest::Resume(b.clone()), false, cx);
            assert!(!app.loading && !app.showing_home);
            assert_eq!(app.last_request, Some(request()));
            assert_eq!(app.recent[0].id, b);
        });
        cx.run_until_parked();
        assert_eq!(services.recent().unwrap()[0].id, b);
        assert_eq!(lens.0.load(Ordering::Relaxed), 1);
    }
}

#[gpui_kit::test]
fn resume_superseded_after_projection_never_becomes_recent(cx: &mut TestAppContext) {
    let (_dir, services, [a, b]) = saved_reviews();
    let (window, workbench, lens) = workbench(cx, Default::default());
    with(cx, window, &workbench, |app, _, cx| {
        app.services = services.clone();
        app.open(OpenRequest::Resume(b.clone()), false, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, cx| {
        show_saved_reviews(app, cx);
        app.open(OpenRequest::Resume(a), false, cx);
    });
    // The background read has finished, but the foreground hasn't accepted it yet.
    while lens.0.load(Ordering::Relaxed) < 2 {
        assert!(cx.dispatcher.tick(false));
    }
    with(cx, window, &workbench, |app, window, cx| {
        assert!(app.loading);
        app.command(crate::commands::Command::Palette, window, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, cx| {
        assert_eq!(reviewing(app), "b.txt");
        app.open(OpenRequest::Resume(b.clone()), false, cx);
        assert!(!app.loading && !app.showing_home);
    });
    cx.run_until_parked();
    assert_eq!(services.recent().unwrap()[0].id, b);
}

#[gpui_kit::test]
fn resume_does_not_replace_a_review_with_a_newly_pending_save(cx: &mut TestAppContext) {
    let (_dir, services, [a, b]) = saved_reviews();
    let (window, workbench, _) = workbench(cx, Default::default());
    with(cx, window, &workbench, |app, _, cx| {
        app.services = services.clone();
        app.open(OpenRequest::Resume(b.clone()), false, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, cx| {
        app.open(OpenRequest::Resume(a), false, cx);
        app.toggle_reviewed(cx);
        assert!(app.unsaved());
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(reviewing(app), "b.txt");
        assert_eq!(app.active.as_ref().unwrap().progress, (1, 1));
        assert!(app.view_task.is_some());
    });
    assert_eq!(services.recent().unwrap()[0].id, b);
}

#[gpui_kit::test]
fn resume_updates_home_immediately_and_later_opens_win_on_disk(cx: &mut TestAppContext) {
    let (_dir, services, [a, b]) = saved_reviews();
    let (window, workbench, _) = workbench(cx, Default::default());
    with(cx, window, &workbench, |app, _, _| {
        app.services = services.clone();
        app.recent = services.recent().unwrap();
    });
    for id in [&a, &b, &a] {
        with(cx, window, &workbench, |app, _, cx| {
            app.open(OpenRequest::Resume(id.clone()), false, cx);
        });
        // Return to Home on the very next foreground turn, before the write can run.
        while workbench.read_with(cx, |app, _| app.loading) {
            assert!(cx.dispatcher.tick(false));
        }
        with(cx, window, &workbench, |app, _, cx| {
            assert_eq!(&app.active.as_ref().unwrap().snapshot.id, id);
            show_saved_reviews(app, cx);
            assert_eq!(&app.recent[0].id, id);
            assert_eq!(
                (app.recent[0].reviewed_files, app.recent[0].total_files),
                app.active.as_ref().unwrap().progress
            );
        });
    }
    with(cx, window, &workbench, |app, _, cx| {
        app.open(OpenRequest::Fixture("F01".into()), false, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        let disk = services.recent().unwrap();
        assert_eq!(disk[0].id, app.active.as_ref().unwrap().snapshot.id);
        assert_eq!(app.recent[0].id, disk[0].id);
        assert_eq!(disk[1].id, a);
        assert_eq!(disk[2].id, b);
    });
}

#[gpui_kit::test]
fn resume_keeps_the_selected_briefing_when_titles_match(cx: &mut TestAppContext) {
    use crate::home::state::{HomeNav, HomeRow};
    let (_dir, services, [a, b]) = saved_reviews();
    let (window, workbench, _) = workbench(cx, Default::default());
    with(cx, window, &workbench, |app, window, cx| {
        app.services = services.clone();
        app.recent = services.recent().unwrap();
        assert_eq!(app.recent[0].id, b);
        app.showing_home = true;
        app.home.nav = HomeNav::Continue;
        app.home.selected = 1;
        app.activate_home_row(1, window, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, cx| {
        assert_eq!(reviewing(app), "a.txt");
        show_saved_reviews(app, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, cx| {
        assert_eq!(app.recent[0].id, a);
        let rows = app.home_rows(cx);
        let HomeRow::Continue(s) = &rows[app.home.selected].1 else {
            panic!()
        };
        assert_eq!(s.id, a);
        assert_eq!((s.reviewed_files, s.total_files), (1, 1));
        assert_eq!(app.active.as_ref().unwrap().view.revision, 7);
        assert!(app.view_task.is_none());
    });
}

#[gpui_kit::test]
fn a_source_choice_installs_the_reports_for_its_snapshot(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (window, workbench, _) = workbench(cx, services);
    with(cx, window, &workbench, |app, _, cx| {
        app.source_choices = Some(Arc::new(Choices(
            vec![SourceChoice {
                label: "chosen".into(),
                request: request(),
            }],
            review("chosen.txt"),
        )));
        app.choose_source(0, cx);
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(reviewing(app), "chosen.txt");
        assert_eq!(listed(app), both("chosen.txt"));
    });
}

#[gpui_kit::test]
fn a_cancelled_refresh_cannot_offer_or_install_its_late_result(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    *services.next.lock().unwrap() = Some(review("second.txt"));
    let (window, workbench, _) = workbench(cx, services);
    with(cx, window, &workbench, |app, _, cx| {
        app.install(review("first.txt"), vec![], cx);
        app.open(request(), true, cx);
        assert!(app.loading);
        app.cancel_source_selection();
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(reviewing(app), "first.txt");
        assert!(!app.loading && app.offered.is_none());
        assert_eq!(app.active.as_ref().unwrap().view.revision, 0);
        assert!(app.view_task.is_none());
    });
}

#[gpui_kit::test]
fn an_offered_revision_keeps_its_reports_until_accepted(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    *services.next.lock().unwrap() = Some(review("first.txt"));
    let (window, workbench, lens) = workbench(cx, services.clone());
    with(cx, window, &workbench, |app, _, cx| {
        app.open(request(), false, cx)
    });
    cx.run_until_parked();

    // The same snapshot again keeps the reports on screen.
    with(cx, window, &workbench, |app, _, cx| {
        saved(app);
        app.open(request(), true, cx)
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(lens.0.load(Ordering::Relaxed), 2, "{}", app.status);
        assert_eq!(reviewing(app), "first.txt");
        assert_eq!(app.lens_reports[0].summary, "run 1");
        assert!(app.offered.is_none());
    });

    *services.next.lock().unwrap() = Some(review("second.txt"));
    with(cx, window, &workbench, |app, _, cx| {
        saved(app);
        app.open(request(), true, cx)
    });
    cx.run_until_parked();
    let installed = std::rc::Rc::new(std::cell::OnceCell::new());
    let _subscription = with(cx, window, &workbench, |app, _, cx| {
        let offer = app.offered.as_ref().unwrap();
        assert_eq!(
            offer.opened.snapshot.patch.files[0].display_path(),
            "second.txt"
        );
        assert_eq!(offer.reports[0].summary, "run 3");
        assert_eq!(reviewing(app), "first.txt");
        assert_eq!(app.lens_reports[0].summary, "run 1");
        assert_eq!(listed(app), both("first.txt"));
        saved(app);
        let first = installed.clone();
        let observer = cx.observe_self(move |app, _| {
            if reviewing(app) == "second.txt" {
                first.get_or_init(|| listed(app));
            }
        });
        app.accept_offer(cx);
        assert_eq!(reviewing(app), "first.txt", "wait for the store");
        observer
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(reviewing(app), "second.txt");
        assert_eq!(app.lens_reports[0].summary, "run 3");
        assert_eq!(
            installed.get().unwrap().as_slice(),
            [("flagger".into(), "second.txt".into(), 3)]
        );
        assert_eq!(listed(app), both("second.txt"));
    });
}

#[gpui_kit::test]
fn a_switched_off_lens_loses_its_flags_without_another_run(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    services
        .settings
        .lock()
        .unwrap()
        .lenses_off
        .insert("flagger".into());
    *services.next.lock().unwrap() = Some(review("off.txt"));
    let (window, workbench, lens) = workbench(cx, services);
    with(cx, window, &workbench, |app, _, cx| {
        app.open(request(), false, cx)
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(listed(app), [("diff check".into(), "off.txt".into(), 2)]);
        assert!(
            app.viewport
                .as_ref()
                .unwrap()
                .borrow()
                .markers
                .severity((Side::Right, 3))
                .is_none()
        );
        app.settings.lenses_off.clear();
        app.merge_annotations();
        assert_eq!(listed(app), both("off.txt"));
        assert_eq!(lens.0.load(Ordering::Relaxed), 1);
    });
}

#[gpui_kit::test]
fn choosing_an_entry_in_the_annotations_tab_lands_on_its_line(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let mut opened = review("one.txt");
    let other = review("two.txt").snapshot.patch.files.remove(0);
    opened.snapshot.patch.files.push(other);
    *services.next.lock().unwrap() = Some(opened);
    let (window, workbench, _) = workbench(cx, services);
    with(cx, window, &workbench, |app, _, cx| {
        app.open(request(), false, cx)
    });
    cx.run_until_parked();
    let entries = with(cx, window, &workbench, |app, _, _| listed(app));
    assert_eq!(entries.len(), 4);
    assert!(entries.iter().any(|(source, ..)| source == "flagger"));
    assert!(entries.iter().any(|(source, ..)| source == "diff check"));
    // Walk the list backwards so each entry moves the view to another place.
    for (index, (_, path, line)) in entries.iter().enumerate().rev() {
        with(cx, window, &workbench, |app, window, cx| {
            app.jump_to_annotation(index, window, cx);
            let a = app.active.as_ref().unwrap();
            let v = app.viewport.as_ref().unwrap().borrow();
            assert_eq!(a.snapshot.file(&v.file).unwrap().display_path(), *path);
            let selection = v.selection.as_ref().unwrap();
            assert_eq!(
                (selection.start.side, selection.start.line),
                (Side::Right, *line)
            );
        });
    }
}

/// The built-in permissions lens on a settings change: a flag on a removed deny entry lands on
/// the old side in the gutter, and both flags are in the Annotations tab's list.
#[gpui_kit::test]
fn a_permissions_flag_on_a_removed_line_marks_the_old_side(cx: &mut TestAppContext) {
    let path = ".claude/settings.json";
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,6 +1,6 @@\n {{\n   \"permissions\": {{\n     \"allow\": [\"Read\"],\n-    \"deny\": [\"Bash(curl *)\"],\n+    \"deny\": [],\n+    \"defaultMode\": \"bypassPermissions\"\n-    \"defaultMode\": \"plan\"\n   }}\n"
    );
    let report = diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
    let services = Arc::new(Queued::default());
    *services.next.lock().unwrap() = Some(Opened {
        snapshot: Snapshot::new(path.into(), report, None, vec![]),
        drafts: vec![],
        view: SavedView::default(),
    });
    let mut registry = Registry::default();
    registry.add_lens(Arc::new(diffz_core::lens::permissions::Permissions));
    let registry = Arc::new(registry);
    cx.update(gpui_kit::init);
    let (window, workbench) =
        crate::test_support::open_window(cx, WindowOptions::default(), |window, cx| {
            cx.new(|cx| Workbench::new(services, registry, None, None, window, cx))
        });
    with(cx, window, &workbench, |app, _, cx| {
        app.open(request(), false, cx)
    });
    cx.run_until_parked();
    with(cx, window, &workbench, |app, _, _| {
        assert_eq!(
            listed(app),
            [
                ("permissions".into(), path.into(), 4),
                ("permissions".into(), path.into(), 5),
            ]
        );
        let v = app.viewport.as_ref().unwrap().borrow();
        assert_eq!(v.markers.severity((Side::Left, 4)), Some(Severity::Warning));
        assert_eq!(
            v.markers.severity((Side::Right, 5)),
            Some(Severity::Warning)
        );
        assert!(v.markers.severity((Side::Right, 4)).is_none());
    });
}

#[gpui_kit::test]
fn lenses_open_from_the_palette_and_keep_drafts_on_the_flagged_line(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (window, app, _) = workbench(cx, services);
    with(cx, window, &app, |app, w, cx| {
        app.registry = Arc::new(Registry::builtin());
        let mut opened = review("changes");
        let patch=b"diff --git a/.github/workflows/publish.yml b/.github/workflows/publish.yml\n--- a/.github/workflows/publish.yml\n+++ b/.github/workflows/publish.yml\n@@ -6,2 +6,2 @@\n permissions:\n-  contents: read\n+  contents: write\n";
        opened.snapshot = Snapshot::new(
            "changes".into(),
            diffz_core::patch::parse_patch(patch, Default::default()).unwrap(),
            None,
            vec![],
        );
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.command(crate::commands::Command::ShowLenses, w, cx);
        assert!(app.inspector_visible);
        assert_eq!(app.shown_kind(), crate::review_panels::ContextKind::Lenses);
        app.navigate_lens("permissions", cx);
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .unwrap();
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Right, 7)
        );
        app.settings.lenses_off.insert("future".into());
        app.toggle_lens("permissions", cx);
        assert!(listed(app).is_empty());
        app.toggle_lens("permissions", cx);
        assert_eq!(listed(app).len(), 1);
        assert!(app.settings.lenses_off.contains("future"));
        app.command(crate::commands::Command::Comment, w, cx);
        assert!(app.panel == super::Panel::Line);
    });
}

struct Nothing;
impl Lens for Nothing {
    fn spec(&self) -> Spec {
        Spec {
            id: "nothing",
            title: "Nothing",
            limits: "Test lens that applies to nothing.",
        }
    }
    fn marks(&self, _: &Snapshot, _: &Cancellation) -> Result<Option<Found>, String> {
        Ok(None)
    }
}

fn opened_patch(id: &str, patch: &str) -> Opened {
    let report = diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
    Opened {
        snapshot: Snapshot::new(id.into(), report, None, vec![]),
        drafts: vec![],
        view: SavedView::default(),
    }
}

fn hunk_patch(path: &str, start: u32, rows: &[&str]) -> String {
    let old = rows.iter().filter(|row| !row.starts_with('+')).count();
    let new = rows.iter().filter(|row| !row.starts_with('-')).count();
    let mut out = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{start},{old} +{start},{new} @@\n"
    );
    for row in rows {
        out.push_str(row);
        out.push('\n');
    }
    out
}

fn rooted_ui(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (workbench, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(1400.), px(900.)));
    (workbench, visual)
}

fn ui_update(
    visual: &mut VisualTestContext,
    workbench: &Entity<Workbench>,
    f: impl FnOnce(&mut Workbench, &mut gpui_kit::Window, &mut gpui_kit::Context<Workbench>),
) {
    ui_update_return(visual, workbench, f);
}

fn ui_update_return<R>(
    visual: &mut VisualTestContext,
    workbench: &Entity<Workbench>,
    f: impl FnOnce(&mut Workbench, &mut gpui_kit::Window, &mut gpui_kit::Context<Workbench>) -> R,
) -> R {
    visual.update(|window, cx| {
        let result = workbench.update(cx, |app, cx| f(app, window, cx));
        window.render_frame(cx);
        window.render_frame(cx);
        result
    })
}

fn ui_texts(visual: &mut VisualTestContext, workbench: &Entity<Workbench>) -> Vec<String> {
    ui_update(visual, workbench, |_, _, _| ());
    visual.update(|window, _| {
        use gpui_kit::test::TestQueryExt;
        let mut out = Vec::new();
        for element in window.elements() {
            if !element.visible() {
                continue;
            }
            if let Some(label) = element.label() {
                out.push(label.to_owned());
            }
            if let Some(description) = element.description() {
                out.push(description.to_owned());
            }
        }
        out
    })
}

fn scroll_lens_content_to(visual: &mut VisualTestContext, row: gpui_kit::ElementId) {
    let delta = visual.update(|window, _| {
        let content = window.find("lens-content").bounds();
        let target = window.find(row.clone()).bounds();
        if target.top() >= content.top() && target.bottom() <= content.bottom() {
            px(0.)
        } else if target.size.height >= content.size.height {
            // A viewport shorter than the row can only align its top for a top-left click.
            content.top() - target.top()
        } else {
            content.center().y - target.center().y
        }
    });
    visual.update(|window, cx| {
        window.scroll(
            "lens-content",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), delta)),
            cx,
        );
    });
    visual.update(|window, _| {
        let content = window.find("lens-content").bounds();
        let target = window.find(row).bounds();
        let fits = target.size.height < content.size.height;
        assert!(
            target.top() >= content.top() && (!fits || target.bottom() <= content.bottom()),
            "row not inside lens content: target={target:?} content={content:?}"
        );
    });
}

fn first_row_label(app: &Workbench) -> String {
    let v = app.viewport.as_ref().unwrap().borrow();
    match v.rows.get(&v.snapshot, 0) {
        Some(DisplayRow::Notice(text)) => text,
        Some(DisplayRow::Hunk { label, .. }) => label,
        Some(DisplayRow::Line { .. }) => "<<line>>".into(),
        None => "<<none>>".into(),
    }
}

fn file_id(app: &Workbench, path: &str) -> FileId {
    app.active
        .as_ref()
        .unwrap()
        .snapshot
        .patch
        .files
        .iter()
        .find(|file| file.display_path() == path)
        .unwrap()
        .id
        .clone()
}

fn provenance_review(agent_paths: &[&str]) -> Opened {
    let mut opened = review("a.txt");
    opened
        .snapshot
        .patch
        .files
        .push(review("b.txt").snapshot.patch.files.remove(0));
    fn commit_file(path: &str) -> CommitFile {
        CommitFile {
            path: path.into(),
            previous: None,
            added: false,
            deleted: false,
        }
    }
    let agent: Vec<_> = agent_paths.iter().map(|path| commit_file(path)).collect();
    let human: Vec<_> = ["a.txt", "b.txt"]
        .into_iter()
        .filter(|path| !agent_paths.contains(path))
        .map(commit_file)
        .collect();
    opened.snapshot.overview.commits = Some(CommitList {
        commits: vec![
            CommitInfo {
                sha: "1111111111111111111111111111111111111111".into(),
                parent: None,
                other_parents: vec![],
                subject: "Agent edit".into(),
                trailers: vec![Trailer {
                    key: "Entire-Checkpoint".into(),
                    value: "cp".into(),
                }],
                files: agent,
            },
            CommitInfo {
                sha: "2222222222222222222222222222222222222222".into(),
                parent: Some("1111111111111111111111111111111111111111".into()),
                other_parents: vec![],
                subject: "Human edit".into(),
                trailers: vec![],
                files: human,
            },
        ],
        truncated: false,
        root: None,
    });
    opened
}

#[gpui_kit::test]
fn a_registered_lens_appears_in_the_overview_and_navigation(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        let mut registry = Registry::default();
        registry.add_lens(Arc::new(Flagger::default()));
        app.registry = Arc::new(registry);
        let opened = review("a.txt");
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("", cx);
    });
    let texts = ui_texts(visual, &workbench);
    let joined = texts.join(" | ");
    assert!(joined.contains("Flagger"), "{joined}");
    assert!(joined.contains("run 1"), "{joined}");
    assert!(joined.contains("Flagged"), "{joined}");
    assert!(
        !joined.contains("No lens applies to this change."),
        "{joined}"
    );
}

#[gpui_kit::test]
fn an_overview_without_applicable_lenses_says_no_lens_applies(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        let mut registry = Registry::default();
        registry.add_lens(Arc::new(Nothing));
        app.registry = Arc::new(registry);
        let opened = review("a.txt");
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("", cx);
    });
    let texts = ui_texts(visual, &workbench);
    let joined = texts.join(" | ");
    assert!(
        joined.contains("No lens applies to this change."),
        "{joined}"
    );
}

#[gpui_kit::test]
fn provenance_summary_pluralises_its_agent_files(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    for (agent_paths, expected) in [
        (vec!["a.txt"], "agent trailers · 1 file"),
        (vec!["a.txt", "b.txt"], "agent trailers · 2 files"),
    ] {
        let opened = provenance_review(&agent_paths);
        ui_update(visual, &workbench, |app, window, cx| {
            app.registry = Arc::new(Registry::builtin());
            let reports = app
                .registry
                .project(&opened.snapshot, &Cancellation::default());
            app.install(opened, reports, cx);
            app.show_lenses(window, cx);
            app.navigate_lens("", cx);
        });
        let summary = ui_update_return(visual, &workbench, |app, _, _| {
            app.summary("provenance").expect("provenance has a summary")
        });
        assert!(
            summary.contains(expected),
            "expected {expected:?} in {summary}"
        );
    }
}

#[gpui_kit::test]
fn agent_only_toggle_reconciles_selection_when_the_file_is_filtered_out(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (window, workbench, _) = workbench(cx, services);
    cx.simulate_window_resize(window, size(px(1400.), px(900.)));
    let opened = provenance_review(&["a.txt"]);
    with(cx, window, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        let b = app
            .active
            .as_ref()
            .unwrap()
            .snapshot
            .patch
            .files
            .iter()
            .find(|file| file.display_path() == "b.txt")
            .unwrap()
            .id
            .clone();
        app.show_lenses(window, cx);
        app.navigate_lens("provenance", cx);
        app.select_file(b.clone(), cx);
        assert_eq!(app.viewport.as_ref().unwrap().borrow().file, b);
    });
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |_, cx| cx.notify());
        window.render_frame(cx);
        window.click("agent-only", cx);
    })
    .unwrap();
    with(cx, window, &workbench, |app, _, _| {
        assert!(app.lenses.agent_only);
        let a = app
            .active
            .as_ref()
            .unwrap()
            .snapshot
            .patch
            .files
            .iter()
            .find(|file| file.display_path() == "a.txt")
            .unwrap()
            .id
            .clone();
        assert_eq!(app.browser.visible_files, vec![a.clone()]);
        assert_eq!(app.viewport.as_ref().unwrap().borrow().file, a);
    });
}

#[gpui_kit::test]
fn show_noise_toggles_its_lens_and_clears_and_restores_folds(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = r#"diff --git a/api/model.pb.go b/api/model.pb.go
--- a/api/model.pb.go
+++ b/api/model.pb.go
@@ -1 +1 @@
-old
+new
diff --git a/src/model.rs b/src/model.rs
--- a/src/model.rs
+++ b/src/model.rs
@@ -1,3 +1,1 @@
-print(
-    label(p)
-);
+print(label(p));
"#;
    let ids = ui_update_return(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("noise", patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        let ids = opened
            .snapshot
            .patch
            .files
            .iter()
            .map(|file| (file.display_path(), file.id.clone()))
            .collect::<std::collections::HashMap<_, _>>();
        app.install(opened, reports, cx);
        assert_eq!(
            app.fold_info(&ids["api/model.pb.go"]).0,
            Some(Reason::Generated)
        );
        assert!(first_row_label(app).starts_with("Generated · "));
        assert_eq!(
            app.viewport.as_ref().unwrap().borrow().fold_target(),
            Some(None)
        );
        app.command(crate::commands::Command::ShowNoise, window, cx);
        assert!(app.settings.lenses_off.contains("noise"));
        assert_eq!(app.fold_info(&ids["api/model.pb.go"]), (None, vec![]));
        assert!(!first_row_label(app).starts_with("Generated · "));
        assert!(
            app.viewport
                .as_ref()
                .unwrap()
                .borrow()
                .fold_target()
                .is_none()
        );
        ids
    });
    ui_update(visual, &workbench, |app, _, cx| {
        app.select_file(ids["src/model.rs"].clone(), cx);
        assert!(!first_row_label(app).contains("Re-wrapped"));
    });
    ui_update(visual, &workbench, |app, window, cx| {
        app.command(crate::commands::Command::ShowNoise, window, cx);
        assert!(!app.settings.lenses_off.contains("noise"));
        assert_eq!(
            app.fold_info(&ids["src/model.rs"]),
            (None, vec![(0, Reason::Rewrapped)])
        );
        assert!(
            first_row_label(app).contains("Re-wrapped"),
            "{}",
            first_row_label(app)
        );
    });
    ui_update(visual, &workbench, |app, _, cx| {
        app.select_file(ids["api/model.pb.go"].clone(), cx);
        assert!(first_row_label(app).starts_with("Generated · "));
        assert_eq!(
            app.viewport.as_ref().unwrap().borrow().fold_target(),
            Some(None)
        );
    });
}

#[gpui_kit::test]
fn jump_other_move_end_toggles_between_both_ends_of_an_intra_file_move(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (window, workbench, _) = workbench(cx, services);
    let patch = r#"diff --git a/src/moved.rs b/src/moved.rs
--- a/src/moved.rs
+++ b/src/moved.rs
@@ -10,3 +9,0 @@
-first();
-second();
-third();
@@ -40,0 +43,3 @@
+first();
+second();
+third();
"#;
    with(cx, window, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("moves", patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.command(crate::commands::Command::JumpOtherEnd, window, cx);
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .unwrap();
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Left, 10)
        );
        app.command(crate::commands::Command::JumpOtherEnd, window, cx);
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .unwrap();
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Right, 43)
        );
        app.command(crate::commands::Command::JumpOtherEnd, window, cx);
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .unwrap();
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Left, 10)
        );
    });
}

#[gpui_kit::test]
fn permissions_rows_carry_structured_access_facts(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let path = ".github/workflows/ci.yml";
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,2 +1,3 @@\n permissions:\n   contents: read\n+  packages: write\n"
    );
    ui_update(visual, &workbench, |app, window, cx| {
        let mut registry = Registry::default();
        registry.add_lens(Arc::new(diffz_core::lens::permissions::Permissions));
        app.registry = Arc::new(registry);
        let opened = opened_patch("permissions", &patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 1);
    let fact = rows[0]
        .access
        .as_ref()
        .expect("the row carries an access fact");
    assert_eq!(fact.resource, "packages");
    assert_eq!(fact.kind, diffz_core::lens::permissions::AccessKind::Added);
    assert_eq!(fact.before, None);
    assert_eq!(fact.after.as_deref(), Some("write"));
}

#[gpui_kit::test]
fn inline_lenses_close_from_the_header_or_escape_and_restore_the_diff(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    visual.simulate_resize(size(px(640.), px(560.)));
    ui_update(visual, &workbench, |a, w, c| {
        a.install(review("lib.rs"), vec![], c);
        a.show_lenses(w, c);
    });
    for keyboard in [true, false] {
        visual.update(|w, c| {
            workbench.update(c, |a, c| a.show_lenses(w, c));
            w.render_frame(c);
            assert!(workbench.read(c).inline_lenses(w));
            let beside = workbench.read(c).files_width;
            workbench.update(c, |a, _| {
                a.inspector_visible = false;
                a.layout_panels(w);
                assert_eq!(a.files_width, beside, "inline lenses must not move Files");
                a.inspector_visible = true;
                a.layout_panels(w);
            });
            if keyboard {
                w.press("escape", c);
            } else {
                w.click("close-lenses", c);
            }
            w.render_frame(c);
            let app = workbench.read(c);
            assert!(!app.inspector_visible && app.diff_focus.is_focused(w));
        });
    }
}

#[gpui_kit::test]
fn an_api_single_error_row_is_not_hidden(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let error =
        "lib.rs: malformed Rust syntax. The selected revision could not be compared with its base.";
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = review("lib.rs");
        app.install(opened, vec![], cx);
        let file = app.active.as_ref().unwrap().snapshot.patch.files[0]
            .id
            .clone();
        app.lenses.comparisons.push(Comparison {
            lens: "api".into(),
            file,
            result: Err(error.into()),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("api", cx);
    });
    let texts = ui_texts(visual, &workbench);
    let count = texts.iter().filter(|text| *text == error).count();
    assert!(count >= 2, "error row was hidden: {texts:?}");
    visual.update(|w, _| {
        let result = w.find(("lens-result", 0usize)).bounds();
        assert!(result.size.height > crate::design::ROW_HEIGHT_TWO_LINE);
    });
}

#[gpui_kit::test]
fn dependency_summary_separates_changed_path_packages(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = review("Cargo.lock");
        app.install(opened, vec![], cx);
        let file = app.active.as_ref().unwrap().snapshot.patch.files[0]
            .id
            .clone();
        let mut old = LensEntity {
            id: "path:app".into(),
            kind: "path".into(),
            label: "app".into(),
            ..Default::default()
        };
        old.fields.insert("version".into(), "0.1.0".into());
        let mut new = old.clone();
        new.fields.insert("version".into(), "0.1.1".into());
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("", cx);
    });
    let summary = ui_update_return(visual, &workbench, |app, _, _| {
        app.summary("dependencies")
            .expect("dependencies has a summary")
    });
    assert_eq!(summary, "0 external · 1 path package");
}

#[gpui_kit::test]
fn dependency_links_strip_the_path_prefix(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = review("Cargo.lock");
        app.install(opened, vec![], cx);
        let file = app.active.as_ref().unwrap().snapshot.patch.files[0]
            .id
            .clone();
        let mut old = LensEntity {
            id: "crate:serde".into(),
            kind: "crate".into(),
            label: "serde".into(),
            ..Default::default()
        };
        old.fields.insert("version".into(), "1.0.0".into());
        old.links.insert("path:app".into(), "path:app".into());
        let mut new = old.clone();
        new.links.clear();
        let change = Change {
            old: Some(old),
            new: Some(new),
            side: Side::Right,
            line: 2,
            end: 2,
        };
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: file.clone(),
            result: Ok(vec![change]),
        });
        // A second report keeps the single-report relationship map out of the way
        // so the result list renders the link text.
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file,
            result: Ok(vec![]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("dependencies", cx);
    });
    let texts = ui_texts(visual, &workbench);
    let joined = texts.join(" | ");
    assert!(joined.contains("−app"), "{joined}");
    assert!(!joined.contains("path:app"), "{joined}");
}

#[gpui_kit::test]
fn selecting_a_result_with_no_hunk_on_its_side_says_it_is_not_in_the_diff(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (window, workbench, _) = workbench(cx, services);
    let patch = r#"diff --git a/lib.rs b/lib.rs
new file mode 100644
--- /dev/null
+++ b/lib.rs
@@ -0,0 +1 @@
+fn f() {}
"#;
    with(cx, window, &workbench, |app, _, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("no-hunk", patch);
        app.install(opened, vec![], cx);
        let file = app.active.as_ref().unwrap().snapshot.patch.files[0]
            .id
            .clone();
        app.lenses.comparisons.push(Comparison {
            lens: "api".into(),
            file,
            result: Ok(vec![Change {
                old: None,
                new: Some(LensEntity {
                    id: "function:f".into(),
                    kind: "function".into(),
                    label: "f".into(),
                    line: 1,
                    end: 1,
                    ..Default::default()
                }),
                side: Side::Left,
                line: 10,
                end: 10,
            }]),
        });
        app.navigate_lens("api", cx);
        assert!(
            app.status.contains("Line 10 is not in the diff"),
            "{}",
            app.status
        );
        assert!(
            app.status.contains("no hunk on this side"),
            "{}",
            app.status
        );
        assert!(!app.status.contains("nearest available"), "{}", app.status);
    });
}

#[gpui_kit::test]
fn noise_summary_counts_whole_files_and_hunks_separately(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = r#"diff --git a/api/model.pb.go b/api/model.pb.go
--- a/api/model.pb.go
+++ b/api/model.pb.go
@@ -1 +1 @@
-old
+new
diff --git a/src/model.rs b/src/model.rs
--- a/src/model.rs
+++ b/src/model.rs
@@ -1 +1 @@
-  foo()
+foo()
"#;
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("fold-summary", patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("", cx);
    });
    let summary = ui_update_return(visual, &workbench, |app, _, _| {
        app.summary("noise").expect("noise has a summary")
    });
    assert_eq!(summary, "1 file, 1 hunk folded");
}

#[gpui_kit::test]
fn lenses_open_from_the_palette_and_step_through_context_kinds(cx: &mut TestAppContext) {
    use crate::review_panels::ContextKind;
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = review("a.txt");
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.command(crate::commands::Command::Palette, window, cx);
        app.palette_input
            .update(cx, |input, cx| input.set_value("Show Lenses", window, cx));
        let hits = app.palette_matches(cx);
        app.palette_index = hits
            .iter()
            .position(|hit| {
                crate::commands::COMMANDS[hit.index].0 == crate::commands::Command::ShowLenses
            })
            .expect("the palette lists Show Lenses");
        assert!(app.panel == super::Panel::Palette);
    });
    visual.update(|window, cx| window.press("enter", cx));
    ui_update(visual, &workbench, |app, window, cx| {
        assert!(app.inspector_visible);
        assert_eq!(app.shown_kind(), ContextKind::Lenses);
        assert!(app.lenses.open);
        for kind in [
            ContextKind::Description,
            ContextKind::Comments,
            ContextKind::Checks,
            ContextKind::Annotations,
            ContextKind::Evidence,
            ContextKind::Lenses,
        ] {
            app.choose_kind(kind, window, cx);
            assert_eq!(app.shown_kind(), kind);
        }
        assert!(app.lenses.open);
    });
}

fn schema_changes(count: usize) -> Vec<Change> {
    (0..count)
        .map(|i| {
            let line = i as u32 + 1;
            let old = LensEntity {
                id: format!("model-{i}"),
                kind: "model".into(),
                label: format!("Model {i:02}"),
                line,
                end: line,
                ..Default::default()
            };
            let mut new = old.clone();
            new.fields.insert("field".into(), format!("value-{i}"));
            Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line,
                end: line,
            }
        })
        .collect()
}

#[gpui_kit::test]
fn open_file_then_show_lenses_restores_state_scroll_and_focus(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch(
            "restore",
            "diff --git a/schema.prisma b/schema.prisma\n--- a/schema.prisma\n+++ b/schema.prisma\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        let mut changes = schema_changes(16);
        {
            let selected = &mut changes[5];
            let old = selected.old.as_mut().unwrap();
            let new = selected.new.as_mut().unwrap();
            for i in 0..12 {
                let name = format!("field-{i}");
                old.fields.insert(name.clone(), format!("old-{i}"));
                new.fields.insert(name, format!("new-{i}"));
            }
        }
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file: file.clone(),
            result: Ok(changes),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
        app.lenses.reverse = true;
        app.lenses.agent_only = true;
        app.lenses.tables.insert("workflow");
        app.select_result(5, false, None, cx);
    });
    visual.update(|window, cx| {
        window.scroll(
            "lens-content",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-140.))),
            cx,
        );
    });
    let (saved_content_scroll, saved_small_scroll) =
        ui_update_return(visual, &workbench, |app, _, _| {
            assert_eq!(app.lenses.page, "schema");
            assert_eq!(app.lenses.selected, 5);
            assert!(app.lenses.tables.contains("workflow"));
            assert!(app.lenses.reverse);
            assert!(app.lenses.agent_only);
            // The result list is its own scroll container under the pointer, so the
            // wheel moves `small_scroll`. The selected schema detail makes
            // `#lens-content` overflow too; seed its handle to cover that restore path.
            assert!(
                app.lenses.content_scroll.max_offset().y > px(48.),
                "lens content max offset: {:?}",
                app.lenses.content_scroll.max_offset()
            );
            app.lenses
                .content_scroll
                .set_offset(gpui_kit::point(px(0.), px(-48.)));
            (
                app.lenses.content_scroll.offset().y,
                app.lenses.small_scroll.offset().y,
            )
        });
    assert_eq!(saved_content_scroll, px(-48.));
    assert!(
        saved_small_scroll < px(0.),
        "lens result list did not scroll: {saved_small_scroll:?}"
    );
    visual.update(|window, cx| {
        assert!(window.try_find("lens-open").is_some(), "Open File missing");
        window.click("lens-open", cx);
    });
    ui_update(visual, &workbench, |app, window, _cx| {
        assert!(!app.lenses.open);
        assert!(app.diff_focus.is_focused(window));
        // Move the reader away from the row the lens opened; returning must not jump back.
        app.viewport.as_ref().unwrap().borrow_mut().selection = None;
    });
    ui_update(visual, &workbench, |app, window, cx| {
        app.show_lenses(window, cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.page, "schema");
        assert_eq!(app.lenses.selected, 5);
        assert!(app.lenses.tables.contains("workflow"));
        assert!(app.lenses.reverse);
        assert!(app.lenses.agent_only);
        assert_eq!(app.lenses.content_scroll.offset().y, saved_content_scroll);
        assert_eq!(app.lenses.small_scroll.offset().y, saved_small_scroll);
        assert!(
            app.viewport.as_ref().unwrap().borrow().selection.is_none(),
            "returning to lenses jumped the diff selection again"
        );
    });
    visual.update(|window, _| {
        assert_eq!(window.find("lens-content").focused(), Some(true));
    });
}

#[gpui_kit::test]
fn small_lens_list_keyboard_navigation_scrolls_selected_row_into_view(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch(
            "small-scroll",
            "diff --git a/schema.prisma b/schema.prisma\n--- a/schema.prisma\n+++ b/schema.prisma\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file: file.clone(),
            result: Ok(schema_changes(12)),
        });
        // A second report keeps the relationship map out of the way so the
        // result list renders directly in `#lens-content`.
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file,
            result: Ok(vec![]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
        assert_eq!(app.lenses.selected, 0);
    });
    visual.update(|window, cx| {
        assert_eq!(window.find("lens-content").focused(), Some(true));
        window.press("down", cx);
    });
    assert_eq!(visual.update(|_, cx| workbench.read(cx).lenses.selected), 1);
    visual.update(|window, cx| {
        window.press("end", cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 11);
        let scroll = &app.lenses.small_scroll;
        assert!(
            scroll.offset().y < px(0.),
            "End did not scroll the small list: {:?}",
            scroll.offset()
        );
        let viewport = scroll.bounds();
        let selected = scroll.bounds_for_item(11).expect("row 11 measured");
        let painted_top = selected.top() + scroll.offset().y;
        let painted_bottom = selected.bottom() + scroll.offset().y;
        assert!(
            painted_top >= viewport.top() && painted_bottom <= viewport.bottom(),
            "selected row is outside the viewport: row={selected:?} offset={:?} viewport={viewport:?}",
            scroll.offset()
        );
    });
}

fn schema_restore_workbench(
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch(
            "virtual-restore",
            "diff --git a/schema.prisma b/schema.prisma\n--- a/schema.prisma\n+++ b/schema.prisma\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file,
            result: Ok(schema_changes(24)),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
    });
    (workbench, visual)
}

#[gpui_kit::test]
fn virtual_lens_list_restores_its_scroll_after_open_file(cx: &mut TestAppContext) {
    let (workbench, visual) = schema_restore_workbench(cx);
    visual.update(|window, cx| {
        assert_eq!(window.find("lens-content").focused(), Some(true));
        window.press("end", cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 23);
        let top = app
            .lenses
            .list
            .get()
            .expect("virtual list")
            .logical_scroll_top();
        assert!(top.item_ix > 0, "End did not scroll the list: {top:?}");
    });
    visual.update(|window, cx| {
        assert!(window.try_find("lens-open").is_some(), "Open File missing");
        window.click("lens-open", cx);
    });
    let saved = ui_update_return(visual, &workbench, |app, _, _| {
        assert!(!app.lenses.open);
        let saved = app
            .lenses
            .saved_list_scroll
            .expect("Open File saves the virtual list scroll");
        assert!(saved.0 > 0, "saved scroll was at the top: {saved:?}");
        saved
    });
    ui_update(visual, &workbench, |app, window, cx| {
        app.show_lenses(window, cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.page, "schema");
        assert_eq!(app.lenses.selected, 23);
        let top = app
            .lenses
            .list
            .get()
            .expect("virtual list")
            .logical_scroll_top();
        assert_eq!((top.item_ix, top.offset_in_item), saved);
    });
}

#[gpui_kit::test]
fn virtual_lens_list_skips_restore_when_the_selected_row_changes(cx: &mut TestAppContext) {
    let (workbench, visual) = schema_restore_workbench(cx);
    visual.update(|window, cx| {
        window.press("end", cx);
    });
    visual.update(|window, cx| {
        window.click("lens-open", cx);
    });
    ui_update(visual, &workbench, |app, window, cx| {
        assert!(!app.lenses.open);
        if let Some(Comparison {
            result: Ok(changes),
            ..
        }) = app.lenses.comparisons.first_mut()
        {
            changes[23].new.as_mut().unwrap().label = "Different row".into();
        }
        app.lenses
            .list
            .get()
            .expect("virtual list")
            .scroll_to_reveal_item(0);
        app.show_lenses(window, cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 23);
        let top = app
            .lenses
            .list
            .get()
            .expect("virtual list")
            .logical_scroll_top();
        assert_eq!(top.item_ix, 0, "stale scroll applied to a changed row");
    });
}

#[gpui_kit::test]
fn virtual_lens_list_skips_restore_when_the_row_count_changes(cx: &mut TestAppContext) {
    let (workbench, visual) = schema_restore_workbench(cx);
    visual.update(|window, cx| {
        window.press("end", cx);
    });
    visual.update(|window, cx| {
        window.click("lens-open", cx);
    });
    ui_update(visual, &workbench, |app, window, cx| {
        assert!(!app.lenses.open);
        if let Some(Comparison {
            result: Ok(changes),
            ..
        }) = app.lenses.comparisons.first_mut()
        {
            changes.truncate(20);
        }
        app.show_lenses(window, cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        let list = app.lenses.list.get().expect("virtual list");
        assert_eq!(list.item_count(), 20);
        assert_eq!(list.logical_scroll_top().item_ix, 0);
    });
}

#[gpui_kit::test]
fn comment_on_removed_lens_range_survives_preview_file_switch_and_lens_setting_round_trip(
    cx: &mut TestAppContext,
) {
    let services = Arc::new(Queued::default());
    let (app_entity, visual) = rooted_ui(cx);
    let path = ".claude/settings.json";
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,6 +1,6 @@\n {{\n   \"permissions\": {{\n     \"allow\": [\"Read\"],\n-    \"deny\": [\"Bash(curl *)\"],\n+    \"deny\": [],\n+    \"defaultMode\": \"bypassPermissions\"\n-    \"defaultMode\": \"plan\"\n   }}\ndiff --git a/other.txt b/other.txt\n--- a/other.txt\n+++ b/other.txt\n@@ -1 +1 @@\n-old\n+new\n"
    );
    let other_id = ui_update_return(visual, &app_entity, |app, window, cx| {
        app.services = services.clone();
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("old-side", &patch);
        let other = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "other.txt")
            .unwrap()
            .id
            .clone();
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
        let rows = app.results();
        let left = rows
            .iter()
            .position(|row| row.range.is_some_and(|(side, _, _)| side == Side::Left))
            .expect("a removed old-side permission row");
        app.select_result(left, false, Some(window), cx);
        app.command(crate::commands::Command::Comment, window, cx);
        assert_eq!(app.panel, super::Panel::Line);
        other
    });
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes("r e m o v e d space o l d space d e n y");
    visual.simulate_keystrokes("escape");
    ui_update(visual, &app_entity, |app, window, cx| {
        let draft = app
            .active
            .as_ref()
            .unwrap()
            .drafts
            .iter()
            .find(|d| d.body == "removed old deny")
            .expect("comment created a draft")
            .clone();
        assert_eq!(draft.side, Side::Left);
        assert_eq!((draft.start_line, draft.line), (4, 4));
        assert!(!draft.is_file_level());
        app.command(crate::commands::Command::Preview, window, cx);
        assert_eq!(app.panel, super::Panel::Preview);
        app.select_file(other_id.clone(), cx);
        let after = app
            .active
            .as_ref()
            .unwrap()
            .drafts
            .iter()
            .find(|d| d.id == draft.id)
            .expect("switching files kept the draft");
        assert_eq!(
            (after.side, after.start_line, after.line, after.file.clone()),
            (Side::Left, 4, 4, draft.file.clone())
        );
        app.command(crate::commands::Command::Cancel, window, cx);
        assert_eq!(app.panel, super::Panel::None);
        app.toggle_reviewed(cx);
        assert_eq!(app.active.as_ref().unwrap().progress, (1, 2));
        app.toggle_lens("permissions", cx);
        assert!(app.settings.lenses_off.contains("permissions"));
    });
    visual.run_until_parked();
    assert!(
        services
            .settings
            .lock()
            .unwrap()
            .lenses_off
            .contains("permissions")
    );
    // A fresh window loads the switched-off lens from persisted settings.
    let (fresh_window, fresh, _) = workbench(cx, services.clone());
    with(cx, fresh_window, &fresh, |app, _, _| {
        assert!(app.settings.lenses_off.contains("permissions"));
        assert!(app.summary("permissions").is_none());
    });
    // Toggling it back on saves the removal for the next session too.
    cx.update(|cx| {
        app_entity.update(cx, |app, cx| {
            app.toggle_lens("permissions", cx);
            assert!(!app.settings.lenses_off.contains("permissions"));
        });
    });
    cx.run_until_parked();
    assert!(
        !services
            .settings
            .lock()
            .unwrap()
            .lenses_off
            .contains("permissions")
    );
}

#[gpui_kit::test]
fn unavailable_patch_only_and_oversized_files_expose_view_patch(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    {
        let mut reads = services.reads.lock().unwrap();
        reads.insert(
            "Cargo.lock".into(),
            FileRead::Unavailable("Needs file contents, which this review does not have.".into()),
        );
        reads.insert(
            "schema.prisma".into(),
            FileRead::from_bytes(vec![b'a'; MAX_FILE_BYTES + 1]),
        );
    }
    let patch = concat!(
        "diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-old\n+new\n",
        "diff --git a/schema.prisma b/schema.prisma\n--- a/schema.prisma\n+++ b/schema.prisma\n@@ -1 +1 @@\n-old\n+new\n"
    );
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.services = services.clone();
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("lens-errors", patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
    });
    visual.run_until_parked();
    for (lens, file, reason) in [
        (
            "dependencies",
            "Cargo.lock",
            "Needs file contents, which this review does not have.",
        ),
        ("schema", "schema.prisma", "2 MiB cap"),
    ] {
        ui_update(visual, &workbench, |app, _window, cx| {
            app.navigate_lens(lens, cx);
            assert!(app.lenses.open);
        });
        let detail = ui_update_return(visual, &workbench, |app, _, _| {
            let comparisons: Vec<_> = app
                .lenses
                .comparisons
                .iter()
                .filter(|comparison| comparison.lens == lens)
                .collect();
            assert_eq!(comparisons.len(), 1);
            assert!(
                comparisons[0].result.is_err(),
                "the failed file must not speculate entities"
            );
            let rows = app.results();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].error);
            assert!(rows[0].range.is_none());
            rows[0].detail.clone()
        });
        assert!(detail.contains(file), "{detail}");
        assert!(detail.contains(reason), "{detail}");
        visual.update(|window, cx| {
            assert!(
                window.try_find("lens-view-patch").is_some(),
                "View Patch button missing for {lens}"
            );
            window.click("lens-view-patch", cx);
        });
        ui_update(visual, &workbench, |app, window, _cx| {
            assert!(!app.lenses.open);
            assert!(app.diff_focus.is_focused(window));
            let view = app.viewport.as_ref().unwrap().borrow();
            assert_eq!(view.snapshot.file(&view.file).unwrap().display_path(), file);
        });
        if lens == "dependencies" {
            ui_update(visual, &workbench, |app, window, cx| {
                app.show_lenses(window, cx);
            });
        }
    }
}

#[gpui_kit::test]
fn thousand_row_lens_list_traverses_by_keyboard_to_both_ends(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch(
            "many",
            "diff --git a/schema.prisma b/schema.prisma\n--- a/schema.prisma\n+++ b/schema.prisma\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        let changes: Vec<_> = (0..1000)
            .map(|i| {
                let entity = LensEntity {
                    id: format!("model-{i:04}"),
                    kind: "model".into(),
                    label: format!("Model {i:04}"),
                    line: (i % 1000 + 1) as u32,
                    end: (i % 1000 + 1) as u32,
                    ..Default::default()
                };
                Change {
                    old: None,
                    new: Some(entity),
                    side: Side::Right,
                    line: (i % 1000 + 1) as u32,
                    end: (i % 1000 + 1) as u32,
                }
            })
            .collect();
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file,
            result: Ok(changes),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
        assert_eq!(app.lenses.selected, 0);
    });
    visual.update(|window, cx| {
        assert_eq!(window.find("lens-content").focused(), Some(true));
        assert_eq!(workbench.read(cx).lenses.selected, 0);
    });
    visual.update(|window, cx| {
        window.press("down", cx);
    });
    assert_eq!(visual.update(|_, cx| workbench.read(cx).lenses.selected), 1);
    visual.update(|window, cx| {
        window.press("pagedown", cx);
    });
    assert_eq!(
        visual.update(|_, cx| workbench.read(cx).lenses.selected),
        11
    );
    visual.update(|window, cx| {
        window.press("end", cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 999);
        let top = app
            .lenses
            .list
            .get()
            .expect("virtual list")
            .logical_scroll_top();
        assert!(top.item_ix > 0, "End did not scroll the list: {top:?}");
    });
    visual.update(|window, cx| {
        window.press("home", cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 0);
        assert_eq!(
            app.lenses
                .list
                .get()
                .expect("virtual list")
                .logical_scroll_top()
                .item_ix,
            0
        );
    });
    visual.update(|window, cx| {
        window.press("enter", cx);
    });
    ui_update(visual, &workbench, |app, window, _| {
        assert!(!app.lenses.open);
        assert!(app.diff_focus.is_focused(window));
    });
}

#[gpui_kit::test]
fn generated_paths_editor_folds_and_unfolds_live_and_persists(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (workbench, visual) = rooted_ui(cx);
    let patch = r#"diff --git a/vendor/generated.rs b/vendor/generated.rs
--- a/vendor/generated.rs
+++ b/vendor/generated.rs
@@ -1 +1 @@
-old
+new
diff --git a/src/plain.rs b/src/plain.rs
--- a/src/plain.rs
+++ b/src/plain.rs
@@ -1 +1 @@
-old
+new
"#;
    ui_update(visual, &workbench, |app, window, cx| {
        app.services = services.clone();
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("generated-paths", patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("settings", cx);
        assert!(app.lenses.generated_paths_input.is_some());
        let generated = file_id(app, "vendor/generated.rs");
        assert_eq!(app.fold_info(&generated), (None, vec![]));
        assert!(!app.folded(&generated, None));
    });
    // The editor sits below the Noise row inside the scrollable lens panel.
    visual.update(|window, cx| {
        window.scroll(
            "lens-content",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-160.))),
            cx,
        );
        window.render_frame(cx);
    });
    ui_update(visual, &workbench, |app, window, cx| {
        let input = app.lenses.generated_paths_input.clone().unwrap();
        input.update(cx, |input, cx| {
            input.set_value("  vendor/**  ", window, cx);
        });
    });
    visual.update(|window, cx| window.click("generated-path-add", cx));
    let notice = ui_update_return(visual, &workbench, |app, _, cx| {
        assert_eq!(app.settings.generated_paths, ["vendor/**"]);
        let input = app.lenses.generated_paths_input.clone().unwrap();
        assert!(input.read(cx).value().is_empty());
        let generated = file_id(app, "vendor/generated.rs");
        assert_eq!(app.fold_info(&generated), (Some(Reason::Generated), vec![]));
        assert!(app.folded(&generated, None));
        first_row_label(app)
    });
    assert_eq!(notice, "Generated · +1 −1 · Show Lines");
    visual.run_until_parked();
    assert_eq!(
        services.settings.lock().unwrap().generated_paths,
        ["vendor/**"]
    );
    // Duplicate and blank entries are ignored.
    ui_update(visual, &workbench, |app, window, cx| {
        let input = app.lenses.generated_paths_input.clone().unwrap();
        input.update(cx, |input, cx| input.set_value("vendor/**", window, cx));
    });
    visual.update(|window, cx| window.click("generated-path-add", cx));
    ui_update(visual, &workbench, |app, _, cx| {
        assert_eq!(app.settings.generated_paths.len(), 1);
        assert_eq!(app.status, "Pattern already listed.");
        let input = app.lenses.generated_paths_input.clone().unwrap();
        assert!(input.read(cx).value().is_empty());
    });
    ui_update(visual, &workbench, |app, window, cx| {
        let input = app.lenses.generated_paths_input.clone().unwrap();
        input.update(cx, |input, cx| input.set_value("   ", window, cx));
        input.read(cx).focus_handle(cx).focus(window, cx);
    });
    visual.update(|window, cx| window.press("enter", cx));
    ui_update(visual, &workbench, |app, _, cx| {
        assert_eq!(app.settings.generated_paths.len(), 1);
        let input = app.lenses.generated_paths_input.clone().unwrap();
        assert!(input.read(cx).value().is_empty());
    });
    // Enter adds a trimmed pattern and folds its matching file.
    ui_update(visual, &workbench, |app, window, cx| {
        let input = app.lenses.generated_paths_input.clone().unwrap();
        input.update(cx, |input, cx| {
            input.set_value(" src/plain.rs ", window, cx);
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
    });
    visual.update(|window, cx| window.press("enter", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.settings.generated_paths, ["vendor/**", "src/plain.rs"]);
        let generated = file_id(app, "vendor/generated.rs");
        let plain = file_id(app, "src/plain.rs");
        assert!(app.folded(&generated, None));
        assert_eq!(app.fold_info(&plain), (Some(Reason::Generated), vec![]));
        assert!(app.folded(&plain, None));
    });
    visual.run_until_parked();
    assert_eq!(
        services.settings.lock().unwrap().generated_paths,
        ["vendor/**", "src/plain.rs"]
    );
    // Removing a pattern re-projects and unfolds its file immediately.
    visual.update(|window, cx| window.click(("generated-path-remove", 1usize), cx));
    ui_update(visual, &workbench, |app, _, cx| {
        assert_eq!(app.settings.generated_paths, ["vendor/**"]);
        let generated = file_id(app, "vendor/generated.rs");
        let plain = file_id(app, "src/plain.rs");
        assert!(app.folded(&generated, None));
        assert_eq!(app.fold_info(&plain), (None, vec![]));
        assert!(!app.folded(&plain, None));
        app.select_file(plain, cx);
        assert!(!first_row_label(app).starts_with("Generated · "));
    });
    visual.run_until_parked();
    assert_eq!(
        services.settings.lock().unwrap().generated_paths,
        ["vendor/**"]
    );
    visual.update(|window, cx| window.click(("generated-path-remove", 0usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert!(app.settings.generated_paths.is_empty());
        let generated = file_id(app, "vendor/generated.rs");
        assert_eq!(app.fold_info(&generated), (None, vec![]));
        assert!(!app.folded(&generated, None));
    });
    visual.run_until_parked();
    assert!(services.settings.lock().unwrap().generated_paths.is_empty());
}

#[gpui_kit::test]
fn manage_lenses_from_context_selector_initializes_editor_and_reruns_only_noise(
    cx: &mut TestAppContext,
) {
    let services = Arc::new(Queued::default());
    let (workbench, visual) = rooted_ui(cx);
    let patch = r#"diff --git a/vendor/generated.rs b/vendor/generated.rs
--- a/vendor/generated.rs
+++ b/vendor/generated.rs
@@ -1 +1 @@
-old
+new
diff --git a/src/plain.rs b/src/plain.rs
--- a/src/plain.rs
+++ b/src/plain.rs
@@ -1 +1 @@
-old
+new
"#;
    let lens = Arc::new(Flagger::default());
    ui_update(visual, &workbench, |app, window, cx| {
        app.services = services.clone();
        let mut registry = Registry::builtin();
        registry.add_lens(lens.clone());
        let opened = opened_patch("generated-paths-context", patch);
        let reports = registry.project(&opened.snapshot, &Cancellation::default());
        app.registry = Arc::new(registry);
        app.install(opened, reports, cx);
        app.inspector_visible = true;
        assert!(app.lenses.generated_paths_input.is_none());
        // Reach Manage Lenses through the context selector, not Show Lenses.
        app.choose_kind(crate::review_panels::ContextKind::Lenses, window, cx);
        app.navigate_lens("settings", cx);
        assert!(app.lenses.generated_paths_input.is_some());
    });
    visual.update(|w, _| {
        assert!(
            w.find("overview-permissions").bounds().size.height
                > crate::design::ROW_HEIGHT_TWO_LINE
        );
    });
    assert_eq!(lens.0.load(Ordering::Relaxed), 1);
    ui_update(visual, &workbench, |app, window, cx| {
        let input = app.lenses.generated_paths_input.clone().unwrap();
        input.update(cx, |input, cx| input.set_value("vendor/**", window, cx));
    });
    // The editor sits below the Noise row inside the scrollable lens panel.
    visual.update(|window, cx| {
        window.scroll(
            "lens-content",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-160.))),
            cx,
        );
        window.render_frame(cx);
    });
    assert!(visual.debug_bounds("generated-path-add").is_some());
    visual.update(|window, cx| window.click("generated-path-add", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.settings.generated_paths, ["vendor/**"]);
        let generated = file_id(app, "vendor/generated.rs");
        assert_eq!(app.fold_info(&generated), (Some(Reason::Generated), vec![]));
        assert!(app.folded(&generated, None));
    });
    // Re-projecting noise leaves other lens reports untouched.
    assert_eq!(lens.0.load(Ordering::Relaxed), 1);
}

fn commit_file(path: &str) -> CommitFile {
    CommitFile {
        path: path.into(),
        previous: None,
        added: false,
        deleted: false,
    }
}

#[gpui_kit::test]
fn commit_groups_put_noise_in_a_trailing_query_counted_group(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = r#"diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1 +1 @@
-old a
+new a
diff --git a/src/b.rs b/src/b.rs
--- a/src/b.rs
+++ b/src/b.rs
@@ -1 +1 @@
-old b
+new b
diff --git a/api/model.pb.go b/api/model.pb.go
--- a/api/model.pb.go
+++ b/api/model.pb.go
@@ -1 +1 @@
-old generated
+new generated
diff --git a/web/app.min.js b/web/app.min.js
--- a/web/app.min.js
+++ b/web/app.min.js
@@ -1 +1 @@
-old generated
+new generated
"#;
    ui_update(visual, &workbench, |app, _, cx| {
        app.registry = Arc::new(Registry::builtin());
        let mut opened = opened_patch("commit-noise", patch);
        let parent = "1".repeat(40);
        opened.snapshot.overview.commits = Some(CommitList {
            root: Some("demo".into()),
            commits: vec![
                CommitInfo {
                    sha: parent.clone(),
                    parent: None,
                    other_parents: vec![],
                    subject: "First".into(),
                    trailers: vec![],
                    files: vec![
                        commit_file("src/a.rs"),
                        commit_file("api/model.pb.go"),
                        commit_file("web/app.min.js"),
                    ],
                },
                CommitInfo {
                    sha: "2".repeat(40),
                    parent: Some(parent),
                    other_parents: vec![],
                    subject: "Second".into(),
                    trailers: vec![],
                    files: vec![commit_file("src/b.rs"), commit_file("api/model.pb.go")],
                },
            ],
            truncated: false,
        });
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.toggle_commit_groups(cx);
        assert!(app.group_by_commit);
    });
    let (a, b, model, js) = ui_update_return(visual, &workbench, |app, _, _| {
        let a = file_id(app, "src/a.rs");
        let b = file_id(app, "src/b.rs");
        let model = file_id(app, "api/model.pb.go");
        let js = file_id(app, "web/app.min.js");
        let rows: Vec<_> = app
            .browser
            .rows
            .iter()
            .map(|row| (row.depth, row.label.clone(), row.commit, row.file.clone()))
            .collect();
        assert_eq!(
            rows,
            [
                (0, "First".into(), Some(0), None),
                (1, "a.rs".into(), None, Some(a.clone())),
                (0, "Second".into(), Some(1), None),
                (1, "b.rs".into(), None, Some(b.clone())),
                (0, "Noise · 2".into(), None, None),
                (1, "model.pb.go".into(), None, Some(model.clone())),
                (1, "app.min.js".into(), None, Some(js.clone())),
            ]
        );
        assert_eq!(
            app.browser.visible_files,
            [a.clone(), b.clone(), model.clone(), js.clone()]
        );
        let mut files: Vec<_> = rows.iter().filter_map(|row| row.3.clone()).collect();
        let unique = files.len();
        files.sort_by(|x, y| x.0.cmp(&y.0));
        files.dedup();
        assert_eq!(files.len(), unique, "a file appeared under two groups");
        (a, b, model, js)
    });
    let set_filter = |visual: &mut VisualTestContext, query: &str| {
        ui_update(visual, &workbench, |app, window, cx| {
            app.filter_input.update(cx, |input, cx| {
                input.set_value(query, window, cx);
                cx.emit(super::InputEvent::Change);
            });
        });
    };
    set_filter(visual, "model");
    ui_update(visual, &workbench, |app, _, _| {
        let labels: Vec<_> = app
            .browser
            .rows
            .iter()
            .map(|row| row.label.clone())
            .collect();
        assert_eq!(labels, ["Noise · 1", "model.pb.go"]);
        assert_eq!(app.browser.visible_files, std::slice::from_ref(&model));
    });
    set_filter(visual, "min.js");
    ui_update(visual, &workbench, |app, _, _| {
        let labels: Vec<_> = app
            .browser
            .rows
            .iter()
            .map(|row| row.label.clone())
            .collect();
        assert_eq!(labels, ["Noise · 1", "app.min.js"]);
        assert_eq!(app.browser.visible_files, std::slice::from_ref(&js));
    });
    set_filter(visual, "a.rs");
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.browser.visible_files, std::slice::from_ref(&a));
        assert!(
            app.browser
                .rows
                .iter()
                .all(|row| !row.label.starts_with("Noise")),
            "an empty noise group stayed visible"
        );
    });
    set_filter(visual, "");
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.browser.visible_files,
            [a.clone(), b.clone(), model.clone(), js.clone()]
        );
        assert_eq!(app.browser.rows[4].label, "Noise · 2");
    });
    ui_update(visual, &workbench, |app, _, cx| {
        app.toggle_lens("noise", cx);
        assert!(app.settings.lenses_off.contains("noise"));
    });
    ui_update(visual, &workbench, |app, _, _| {
        let headers: Vec<_> = app
            .browser
            .rows
            .iter()
            .filter(|row| row.depth == 0)
            .map(|row| (row.label.clone(), row.commit))
            .collect();
        assert_eq!(
            headers,
            [("First".into(), Some(0)), ("Second".into(), Some(1))]
        );
        assert!(
            app.browser
                .rows
                .iter()
                .all(|row| !row.label.starts_with("Noise"))
        );
        let model_rows = app
            .browser
            .rows
            .iter()
            .filter(|row| row.file.as_ref() == Some(&model))
            .count();
        assert_eq!(
            model_rows, 2,
            "noise files return to every commit that touched them"
        );
        let mut listed: Vec<_> = app.browser.visible_files.clone();
        listed.sort_by(|x, y| x.0.cmp(&y.0));
        listed.dedup();
        assert_eq!(listed.len(), 4);
    });
    ui_update(visual, &workbench, |app, _, cx| {
        app.toggle_lens("noise", cx);
        assert!(!app.settings.lenses_off.contains("noise"));
    });
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.browser.rows[4].label, "Noise · 2");
        assert_eq!(
            app.browser.visible_files,
            [a.clone(), b.clone(), model.clone(), js.clone()]
        );
    });
}

#[gpui_kit::test]
fn noise_rendering_and_unfold_key_work_in_dark_and_light_skins(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = r#"diff --git a/api/model.pb.go b/api/model.pb.go
--- a/api/model.pb.go
+++ b/api/model.pb.go
@@ -1 +1 @@
-old
+new
diff --git a/src/ws.rs b/src/ws.rs
--- a/src/ws.rs
+++ b/src/ws.rs
@@ -1 +1 @@
-  foo()
+foo()
"#;
    for dark in [true, false] {
        ui_update(visual, &workbench, |app, _, cx| {
            app.dark = dark;
            app.registry = Arc::new(Registry::builtin());
            let opened = opened_patch("noise-skins", patch);
            let reports = app
                .registry
                .project(&opened.snapshot, &Cancellation::default());
            app.install(opened, reports, cx);
            app.files_visible = true;
            let generated = file_id(app, "api/model.pb.go");
            assert_eq!(
                first_row_label(app),
                "Generated · +1 −1 · Show Lines",
                "dark={dark}"
            );
            assert!(app.folded(&generated, None));
        });
        let generated = ui_update_return(visual, &workbench, |app, window, cx| {
            let id = file_id(app, "api/model.pb.go");
            let ws = file_id(app, "src/ws.rs");
            app.select_file(ws.clone(), cx);
            app.viewport
                .as_ref()
                .unwrap()
                .borrow_mut()
                .jump_first_hunk();
            app.diff_focus.focus(window, cx);
            id
        });
        let ws = ui_update_return(visual, &workbench, |app, _, _| file_id(app, "src/ws.rs"));
        ui_update(visual, &workbench, |app, _, _| {
            let label = first_row_label(app);
            assert!(label.ends_with(" · Whitespace only · Folded"), "{label}");
            assert!(app.format_only_file(app.active.as_ref().unwrap().snapshot.file(&ws).unwrap()));
        });
        let texts = ui_texts(visual, &workbench).join(" | ");
        assert!(texts.contains("format only"), "dark={dark}: {texts}");
        visual.update(|window, cx| window.press("right", cx));
        ui_update_return(visual, &workbench, |app, _, _| {
            assert!(app.expanded(&ws, Some(0)));
            assert!(!app.folded(&ws, Some(0)));
            assert!(!first_row_label(app).contains("Whitespace only · Folded"));
        });
        ui_update(visual, &workbench, |app, window, cx| {
            app.select_file(generated.clone(), cx);
            app.diff_focus.focus(window, cx);
        });
        visual.update(|window, cx| window.press("right", cx));
        ui_update(visual, &workbench, |app, _, _| {
            assert!(app.expanded(&generated, None));
            assert!(
                app.expanded(&ws, Some(0)),
                "unfolding another file dropped an earlier expansion"
            );
            assert!(!app.folded(&generated, None));
            assert!(!first_row_label(app).starts_with("Generated · "));
        });
        ui_update(visual, &workbench, |app, window, cx| {
            app.command(crate::commands::Command::Palette, window, cx);
            app.palette_input.update(cx, |input, cx| {
                input.set_value("Show noise", window, cx);
                cx.emit(super::InputEvent::Change);
            });
        });
        let palette_texts = ui_texts(visual, &workbench).join(" | ");
        assert!(palette_texts.contains("Show noise"), "{palette_texts}");
        visual.update(|window, cx| window.press("enter", cx));
        ui_update(visual, &workbench, |app, _, _| {
            assert!(app.settings.lenses_off.contains("noise"));
            assert!(app.expanded(&ws, Some(0)));
            assert!(app.expanded(&generated, None));
            assert!(!app.folded(&generated, None));
        });
        ui_update(visual, &workbench, |app, window, cx| {
            app.command(crate::commands::Command::ShowNoise, window, cx);
            assert!(!app.settings.lenses_off.contains("noise"));
            assert!(app.expanded(&ws, Some(0)));
            assert!(app.expanded(&generated, None));
            assert!(!app.folded(&generated, None));
        });
    }
}

#[gpui_kit::test]
fn dependencies_map_table_open_file_and_multi_lockfile_switching(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch(
        "Cargo.lock",
        1,
        &[" version = 4", "-old", "+new one", "+new two", "+new three"],
    ) + &hunk_patch(
        "crates/cli/Cargo.lock",
        1,
        &[" version = 4", "-old", "+cli one", "+cli two"],
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("deps-map", &patch);
        let file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "Cargo.lock")
            .unwrap()
            .id
            .clone();
        let cli_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "crates/cli/Cargo.lock")
            .unwrap()
            .id
            .clone();
        app.install(opened, vec![], cx);
        let change = |name: &str, old_version: &str, new_version: &str, links: &[&str]| {
            let mut old = LensEntity {
                id: format!("crate:{name}"),
                kind: "crate".into(),
                label: name.into(),
                line: 2,
                end: 2,
                ..Default::default()
            };
            old.fields.insert("version".into(), old_version.into());
            old.fields
                .insert("source".into(), "registry+example".into());
            let mut new = old.clone();
            new.fields.insert("version".into(), new_version.into());
            for link in links {
                new.links
                    .insert(format!("path:{link}"), format!("path:{link}"));
            }
            Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }
        };
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file,
            result: Ok(vec![
                change("alpha", "1.0.0", "1.1.0", &["app"]),
                change("beta", "1.0.0", "2.0.0", &["app", "cli"]),
                change("gamma", "0.1.0", "0.2.0", &["cli"]),
            ]),
        });
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: cli_file,
            result: Ok(vec![change("cli-dep", "1.0.0", "2.0.0", &["cli"])]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("dependencies", cx);
        assert_eq!(app.lenses.selected, 0);
        assert!(!app.lenses.tables.contains("dependencies"));
    });
    visual.update(|window, _| {
        assert!(window.try_find("lens-map").is_some(), "Map should render");
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("alpha"), "{texts}");
    assert!(texts.contains("Cargo.lock"), "{texts}");
    assert!(texts.contains("crates/cli/Cargo.lock"), "{texts}");
    // Map -> Table.
    visual.update(|window, cx| window.click("Table", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert!(app.lenses.tables.contains("dependencies"));
    });
    visual.update(|window, _| {
        assert!(
            window.try_find("lens-table").is_some(),
            "Table should render"
        );
    });
    visual.update(|window, cx| window.click(("table-crate", 1usize), cx));
    ui_update(visual, &workbench, |app, window, cx| {
        assert_eq!(app.lenses.selected, 1);
        // Table -> Open File.
        app.select_result(1, true, Some(window), cx);
        assert!(!app.lenses.open);
    });
    // Return keeping selection and table mode.
    ui_update(visual, &workbench, |app, window, cx| {
        app.show_lenses(window, cx);
    });
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.page, "dependencies");
        assert_eq!(app.lenses.selected, 1);
        assert!(app.lenses.tables.contains("dependencies"));
    });
    // Switch lockfiles: the active lockfile's rows and table are used.
    visual.update(|window, cx| window.click(("dep-lockfile", 1usize), cx));
    let rows = ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.dep_file, 1);
        assert_eq!(app.lenses.selected, 3);
        let rows = app.results();
        assert_eq!(rows.len(), 4);
        assert!(rows[0].detail.contains("Cargo.lock"), "{}", rows[0].detail);
        assert!(
            rows[3].detail.contains("crates/cli/Cargo.lock"),
            "{}",
            rows[3].detail
        );
        rows
    });
    assert_eq!(rows.len(), 4);
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("cli-dep"), "{texts}");
    assert!(
        !texts.contains("alpha"),
        "table should show only the active lockfile: {texts}"
    );
    // Switching back to Map keeps the active lockfile working too.
    visual.update(|window, cx| window.click("Map", cx));
    ui_update_return(visual, &workbench, |app, _, _| {
        assert!(!app.lenses.tables.contains("dependencies"));
        assert_eq!(app.lenses.dep_file, 1);
    });
    visual.update(|window, _| {
        assert!(window.try_find("lens-map").is_some(), "Map should render");
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("cli-dep"), "{texts}");
}

#[gpui_kit::test]
fn dependencies_display_order_sorts_multiple_versions_numerically(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch("Cargo.lock", 1, &[" version = 4", "-old", "+new"]);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("deps-semver", &patch);
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        let mut old = LensEntity {
            id: "crate:serde".into(),
            kind: "crate".into(),
            label: "serde".into(),
            line: 2,
            end: 2,
            ..Default::default()
        };
        old.fields
            .insert("version 10.0.0".into(), "registry+a".into());
        old.fields
            .insert("version 2.0.0".into(), "registry+a".into());
        let mut new = old.clone();
        new.fields
            .insert("version 10.0.0".into(), "registry+b".into());
        new.fields
            .insert("version 2.0.0".into(), "registry+b".into());
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("dependencies", cx);
    });
    let detail = ui_update_return(visual, &workbench, |app, _, _| {
        app.results()[0].detail.clone()
    });
    let two = detail.find("2.0.0").expect("2.0.0 in detail");
    let ten = detail.find("10.0.0").expect("10.0.0 in detail");
    assert!(two < ten, "2.0.0 should sort before 10.0.0: {detail}");
}

#[gpui_kit::test]
fn dependencies_initial_selection_counts_mark_and_error_rows(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch(
            "deps-offset",
            "diff --git a/Cargo.lock b/Cargo.lock\n--- a/Cargo.lock\n+++ b/Cargo.lock\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        app.lens_reports.push(diffz_core::lens::Report {
            spec: Spec {
                id: "dependencies",
                title: "Dependencies",
                limits: "",
            },
            state: diffz_core::lens::State::Ready,
            summary: "1 mark".into(),
            marks: vec![Mark::Fold(file.clone(), None, Reason::Lockfile)],
            limits: vec![],
            problems: vec![],
        });
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: file.clone(),
            result: Err("Could not read Cargo.lock".into()),
        });
        let mut old = LensEntity {
            id: "crate:serde".into(),
            kind: "crate".into(),
            label: "serde".into(),
            ..Default::default()
        };
        old.fields.insert("version".into(), "1.0.0".into());
        let mut new = old.clone();
        new.fields.insert("version".into(), "1.1.0".into());
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 1,
                end: 1,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("dependencies", cx);
        assert_eq!(app.lenses.selected, 2);
        let rows = app.results();
        assert_eq!(rows.len(), 3);
        assert!(!rows[2].error);
    });
}

#[gpui_kit::test]
fn dependencies_active_lockfile_follows_keyboard_selection(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch(
        "Cargo.lock",
        1,
        &[" version = 4", "-old", "+new one", "+new two"],
    ) + &hunk_patch(
        "crates/cli/Cargo.lock",
        1,
        &[" version = 4", "-old", "+cli one"],
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("deps-selection-lockfile", &patch);
        let cargo_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "Cargo.lock")
            .unwrap()
            .id
            .clone();
        let cli_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "crates/cli/Cargo.lock")
            .unwrap()
            .id
            .clone();
        app.install(opened, vec![], cx);
        let change = |name: &str, old_version: &str, new_version: &str| {
            let mut old = LensEntity {
                id: format!("crate:{name}"),
                kind: "crate".into(),
                label: name.into(),
                line: 2,
                end: 2,
                ..Default::default()
            };
            old.fields.insert("version".into(), old_version.into());
            let mut new = old.clone();
            new.fields.insert("version".into(), new_version.into());
            Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }
        };
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: cargo_file,
            result: Ok(vec![
                change("alpha", "1.0.0", "1.1.0"),
                change("beta", "1.0.0", "2.0.0"),
            ]),
        });
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: cli_file,
            result: Ok(vec![change("cli-dep", "1.0.0", "2.0.0")]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("dependencies", cx);
        assert_eq!(app.lenses.selected, 0);
        assert_eq!(app.lenses.dep_file, 0);
    });
    visual.update(|window, cx| window.press("down", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 1);
        assert_eq!(app.lenses.dep_file, 0);
    });
    visual.update(|window, cx| window.press("down", cx));
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 2);
        assert_eq!(
            app.lenses.dep_file, 1,
            "stepping into the second lockfile must switch the active lockfile"
        );
        let rows = app.results();
        assert!(
            rows[2].detail.contains("crates/cli/Cargo.lock"),
            "{}",
            rows[2].detail
        );
    });
    visual.update(|window, cx| window.press("up", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 1);
        assert_eq!(app.lenses.dep_file, 0);
    });
}

#[gpui_kit::test]
fn dependencies_opens_on_lockfile_with_first_bump(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch("Cargo.lock", 1, &[" version = 4", "-old", "+new"])
        + &hunk_patch(
            "crates/cli/Cargo.lock",
            1,
            &[" version = 4", "-old", "+new"],
        );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("deps-first-bump", &patch);
        let cargo_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "Cargo.lock")
            .unwrap()
            .id
            .clone();
        let cli_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "crates/cli/Cargo.lock")
            .unwrap()
            .id
            .clone();
        app.install(opened, vec![], cx);
        let mut old = LensEntity {
            id: "crate:cli-dep".into(),
            kind: "crate".into(),
            label: "cli-dep".into(),
            line: 2,
            end: 2,
            ..Default::default()
        };
        old.fields.insert("version".into(), "1.0.0".into());
        let mut new = old.clone();
        new.fields.insert("version".into(), "2.0.0".into());
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: cargo_file,
            result: Ok(vec![]),
        });
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: cli_file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("dependencies", cx);
        assert_eq!(app.lenses.selected, 0);
        assert_eq!(
            app.lenses.dep_file, 1,
            "opening Dependencies must select the lockfile with the first bump"
        );
        let rows = app.results();
        assert_eq!(rows.len(), 1);
        assert!(
            rows[0].detail.contains("crates/cli/Cargo.lock"),
            "{}",
            rows[0].detail
        );
    });
}

#[gpui_kit::test]
fn dependencies_failed_lockfile_stays_visible_in_switcher_and_shows_error_row(
    cx: &mut TestAppContext,
) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch("Cargo.lock", 1, &[" version = 4", "-old", "+new"])
        + &hunk_patch(
            "crates/cli/Cargo.lock",
            1,
            &[" version = 4", "-old", "+new"],
        );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("deps-error-lockfile", &patch);
        let cargo_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "Cargo.lock")
            .unwrap()
            .id
            .clone();
        let cli_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "crates/cli/Cargo.lock")
            .unwrap()
            .id
            .clone();
        app.install(opened, vec![], cx);
        let mut old = LensEntity {
            id: "crate:alpha".into(),
            kind: "crate".into(),
            label: "alpha".into(),
            line: 2,
            end: 2,
            ..Default::default()
        };
        old.fields.insert("version".into(), "1.0.0".into());
        let mut new = old.clone();
        new.fields.insert("version".into(), "1.1.0".into());
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: cargo_file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }]),
        });
        app.lenses.comparisons.push(Comparison {
            lens: "dependencies".into(),
            file: cli_file,
            result: Err("Could not read crates/cli/Cargo.lock".into()),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("dependencies", cx);
        assert_eq!(app.lenses.dep_file, 0);
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Cargo.lock"), "{texts}");
    assert!(
        texts.contains("crates/cli/Cargo.lock (error)"),
        "failed lockfile missing from switcher: {texts}"
    );
    visual.update(|window, cx| window.click(("dep-lockfile", 1usize), cx));
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.dep_file, 1);
        let rows = app.results();
        assert_eq!(rows.len(), 2);
        assert!(rows[1].error);
        assert!(
            rows[1].detail.contains("Could not read"),
            "{}",
            rows[1].detail
        );
        assert_eq!(app.lenses.selected, 1);
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Could not read"), "{texts}");
    visual.update(|window, _cx| {
        assert!(
            window.try_find("lens-map").is_none(),
            "failed lockfile should not render a map"
        );
        assert!(
            window.try_find("lens-table").is_none(),
            "failed lockfile should not render a table"
        );
        assert!(
            window.try_find("lens-view-patch").is_some(),
            "View Patch missing for the failed lockfile"
        );
    });
}

#[gpui_kit::test]
fn provenance_matrix_selection_traversal_agent_filter_and_annotations(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch("a.txt", 1, &[" old", "+new"])
        + &hunk_patch("b.txt", 1, &[" old", "+new"])
        + &hunk_patch("c.txt", 1, &[" old", "+new"])
        + &hunk_patch("d.txt", 1, &[" old", "+new"])
        + &hunk_patch("api/model.pb.go", 1, &["-old", "+new"])
        + &hunk_patch("web/app.min.js", 1, &["-old", "+new"]);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let mut opened = opened_patch("provenance-matrix", &patch);
        let file = |path: &str| CommitFile {
            path: path.into(),
            previous: None,
            added: false,
            deleted: false,
        };
        let sha = |digit: &str| digit.repeat(40);
        opened.snapshot.overview.commits = Some(diffz_core::commits::CommitList {
            commits: vec![
                CommitInfo {
                    sha: sha("1"),
                    parent: None,
                    other_parents: vec![],
                    subject: "Agent edit".into(),
                    trailers: vec![Trailer {
                        key: "Entire-Checkpoint".into(),
                        value: "cp".into(),
                    }],
                    files: vec![file("a.txt"), file("b.txt"), file("api/model.pb.go")],
                },
                CommitInfo {
                    sha: sha("2"),
                    parent: Some(sha("1")),
                    other_parents: vec![],
                    subject: "Tagged edit".into(),
                    trailers: vec![Trailer {
                        key: "Tag".into(),
                        value: "v1".into(),
                    }],
                    files: vec![file("c.txt"), file("d.txt")],
                },
                CommitInfo {
                    sha: sha("3"),
                    parent: Some(sha("2")),
                    other_parents: vec![],
                    subject: "Human edit".into(),
                    trailers: vec![],
                    files: vec![file("web/app.min.js")],
                },
            ],
            truncated: false,
            root: None,
        });
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("provenance", cx);
        app.toggle_commit_groups(cx);
    });
    let annotations_before =
        ui_update_return(visual, &workbench, |app, _, _| app.annotations.len());
    visual.update(|window, _| {
        assert!(
            window.try_find("provenance-matrix-headings").is_some(),
            "matrix headings should render"
        );
        assert!(
            window.try_find("provenance-matrix-body").is_some(),
            "matrix body should render"
        );
    });
    // Cell click selects the cell and updates status.
    visual.update(|window, cx| window.click(("matrix-touch", 0usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected_col, Some(0));
        assert_eq!(app.lenses.selected, 0);
        assert!(app.status.contains("Agent edit"), "{}", app.status);
        assert!(app.status.contains("Entire checkpoint"), "{}", app.status);
    });
    // Arrow keys traverse the matrix cells while the provenance body has focus.
    visual.update(|window, cx| window.press("right", cx));
    assert_eq!(
        visual.update(|_, cx| workbench.read(cx).lenses.selected_col),
        Some(1)
    );
    visual.update(|window, cx| window.press("down", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected_col, Some(1));
        assert_eq!(app.lenses.selected, 1);
    });
    visual.update(|window, cx| window.press("left", cx));
    assert_eq!(
        visual.update(|_, cx| workbench.read(cx).lenses.selected_col),
        Some(0)
    );
    visual.update(|window, cx| window.press("up", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected_col, Some(0));
        assert_eq!(app.lenses.selected, 0);
        assert!(app.status.contains("Agent edit"), "{}", app.status);
    });
    // Agent Commits Only narrows the trailing Noise group too.
    ui_update(visual, &workbench, |app, _, _| {
        let labels: Vec<_> = app
            .browser
            .rows
            .iter()
            .map(|row| row.label.clone())
            .collect();
        assert!(
            labels.iter().any(|label| label == "Noise · 2"),
            "{labels:?}"
        );
    });
    visual.update(|window, cx| window.click("agent-only", cx));
    ui_update_return(visual, &workbench, |app, _, _| {
        assert!(app.lenses.agent_only);
        let labels: Vec<_> = app
            .browser
            .rows
            .iter()
            .map(|row| row.label.clone())
            .collect();
        assert!(
            labels.iter().any(|label| label == "Noise · 1"),
            "{labels:?}"
        );
        assert!(
            labels.iter().all(|label| label != "Noise · 2"),
            "Noise group did not narrow: {labels:?}"
        );
        let model = file_id(app, "api/model.pb.go");
        let js = file_id(app, "web/app.min.js");
        assert!(app.browser.visible_files.contains(&model));
        assert!(!app.browser.visible_files.contains(&js));
        assert_eq!(app.annotations.len(), annotations_before);
    });
}

#[gpui_kit::test]
fn provenance_matrix_keyboard_navigation_scrolls_selected_row_into_view(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch: String = (1..=12)
        .map(|i| hunk_patch(&format!("file{i:02}.txt"), 1, &[" old", "+new"]))
        .collect();
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let mut opened = opened_patch("provenance-matrix-scroll", &patch);
        opened.snapshot.overview.commits = Some(diffz_core::commits::CommitList {
            commits: vec![CommitInfo {
                sha: "1".repeat(40),
                parent: None,
                other_parents: vec![],
                subject: "Touch all files".into(),
                trailers: vec![],
                files: (1..=12)
                    .map(|i| CommitFile {
                        path: format!("file{i:02}.txt"),
                        previous: None,
                        added: false,
                        deleted: false,
                    })
                    .collect(),
            }],
            truncated: false,
            root: None,
        });
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("provenance", cx);
        assert_eq!(app.lenses.selected, 0);
    });
    visual.update(|window, _cx| {
        assert_eq!(window.find("lens-content").focused(), Some(true));
    });
    for _ in 0..8 {
        visual.update(|window, cx| window.press("down", cx));
    }
    ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 8);
        let scroll = &app.lenses.matrix_scroll;
        assert!(
            scroll.offset().y < px(0.),
            "Down did not scroll the matrix: {:?}",
            scroll.offset()
        );
        let viewport = scroll.bounds();
        let selected = scroll.bounds_for_item(8).expect("matrix row 8 measured");
        let painted_top = selected.top() + scroll.offset().y;
        let painted_bottom = selected.bottom() + scroll.offset().y;
        assert!(
            painted_top >= viewport.top() && painted_bottom <= viewport.bottom(),
            "selected matrix row is outside the viewport: row={selected:?} offset={:?} viewport={viewport:?}",
            scroll.offset()
        );
    });
}

#[gpui_kit::test]
fn provenance_matrix_column_change_keeps_keyboard_selected_row(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch("a.txt", 1, &[" old", "+new"])
        + &hunk_patch("b.txt", 1, &[" old", "+new"])
        + &hunk_patch("c.txt", 1, &[" old", "+new"]);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let mut opened = opened_patch("provenance-stale-cell", &patch);
        let file = |path: &str| CommitFile {
            path: path.into(),
            previous: None,
            added: false,
            deleted: false,
        };
        let sha = |digit: &str| digit.repeat(40);
        opened.snapshot.overview.commits = Some(diffz_core::commits::CommitList {
            commits: vec![
                CommitInfo {
                    sha: sha("1"),
                    parent: None,
                    other_parents: vec![],
                    subject: "First edit".into(),
                    trailers: vec![],
                    files: vec![file("a.txt"), file("b.txt")],
                },
                CommitInfo {
                    sha: sha("2"),
                    parent: Some(sha("1")),
                    other_parents: vec![],
                    subject: "Second edit".into(),
                    trailers: vec![],
                    files: vec![file("c.txt")],
                },
            ],
            truncated: false,
            root: None,
        });
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("provenance", cx);
        assert_eq!(app.lenses.selected, 0);
    });
    visual.update(|window, cx| window.click(("matrix-touch", 0usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected_col, Some(0));
        assert_eq!(app.lenses.selected, 0);
    });
    visual.update(|window, cx| window.press("end", cx));
    let last = ui_update_return(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected_col, Some(0));
        assert_eq!(app.lenses.selected, 2);
        app.lenses.selected
    });
    visual.update(|window, cx| window.press("right", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses.selected, last,
            "Right jumped back to the stale selected row"
        );
        assert_eq!(app.lenses.selected_col, Some(1));
    });
}

#[gpui_kit::test]
fn provenance_matrix_cap_shows_list_view_caption(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch("a.txt", 1, &[" old", "+new"]);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let mut opened = opened_patch("provenance-cap", &patch);
        let sha = |digit: usize| format!("{digit:040}");
        opened.snapshot.overview.commits = Some(diffz_core::commits::CommitList {
            commits: (1..=7)
                .map(|i| CommitInfo {
                    sha: sha(i),
                    parent: (i > 1).then(|| sha(i - 1)),
                    other_parents: vec![],
                    subject: format!("Commit {i}"),
                    trailers: vec![],
                    files: vec![CommitFile {
                        path: "a.txt".into(),
                        previous: None,
                        added: false,
                        deleted: false,
                    }],
                })
                .collect(),
            truncated: false,
            root: None,
        });
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("provenance", cx);
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    let caption = "Showing list view (matrix fits up to 16 files and 6 commits).";
    assert!(texts.contains(caption), "{texts}");
    visual.update(|window, _| {
        assert!(
            window.try_find("provenance-matrix-headings").is_none(),
            "matrix should fall back to the list"
        );
    });
}

#[gpui_kit::test]
fn staged_and_worktree_reviews_omit_provenance(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    for capture in [LocalCapture::Staged, LocalCapture::WorkingTree] {
        ui_update(visual, &workbench, |app, window, cx| {
            app.registry = Arc::new(Registry::builtin());
            let mut opened = opened_patch(
                "local-capture",
                "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-old\n+new\n",
            );
            opened.snapshot.local = Some(LocalRepository {
                root: PathBuf::from("/repo"),
                capture,
                base: None,
            });
            let reports = app
                .registry
                .project(&opened.snapshot, &Cancellation::default());
            app.install(opened, reports, cx);
            app.show_lenses(window, cx);
            app.navigate_lens("", cx);
            assert!(app.summary("provenance").is_none());
            let report = app
                .lens_reports
                .iter()
                .find(|r| r.spec.id == "provenance")
                .expect("provenance report exists");
            assert_eq!(report.state, diffz_core::lens::State::NotApplicable);
        });
    }
}

#[gpui_kit::test]
fn workflow_permission_shows_changed_fact_and_inline_patch_excerpt(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch(
        ".github/workflows/ci.yml",
        6,
        &[" permissions:", "-  contents: read", "+  contents: write"],
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("workflow-perm", &patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 1);
    let fact = rows[0].access.as_ref().expect("workflow access fact");
    assert_eq!(fact.resource, "contents");
    assert_eq!(
        fact.kind,
        diffz_core::lens::permissions::AccessKind::Changed
    );
    assert_eq!(fact.before.as_deref(), Some("read"));
    assert_eq!(fact.after.as_deref(), Some("write"));
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Changed"), "{texts}");
    assert!(texts.contains("Before: read"), "{texts}");
    assert!(texts.contains("Requested: write"), "{texts}");
    let excerpts: Vec<_> = ui_texts(visual, &workbench)
        .into_iter()
        .filter(|text| text.starts_with("Old "))
        .collect();
    assert!(
        excerpts.iter().any(|text| {
            text.contains("Old 7 · New —") && text.contains("contents: read") && text.contains('-')
        }),
        "{excerpts:?}"
    );
    assert!(
        excerpts.iter().any(|text| {
            text.contains("Old — · New 7") && text.contains("contents: write") && text.contains('+')
        }),
        "{excerpts:?}"
    );
    assert!(
        excerpts
            .iter()
            .any(|text| text.contains("Old 6 · New 6") && text.contains("permissions:")),
        "{excerpts:?}"
    );
}

#[gpui_kit::test]
fn claude_settings_permissions_render_added_removed_and_changed_facts(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let path = ".claude/settings.json";
    let cases = vec![
        (
            "added-allow",
            hunk_patch(
                path,
                10,
                &[
                    "   \"permissions\": {",
                    "     \"allow\": [",
                    "+      \"Bash(curl *)\",",
                    "       \"Read\"",
                ],
            ),
            "Bash(curl *)",
            "Added",
            None,
            Some("allow"),
            "Requested: allow",
        ),
        (
            "removed-deny",
            hunk_patch(
                path,
                10,
                &[
                    "     \"deny\": [",
                    "-      \"Bash(rm *)\"",
                    "       \"Read(.env)\"",
                ],
            ),
            "Bash(rm *)",
            "Removed",
            Some("deny"),
            None,
            "Before: deny",
        ),
    ];
    for (id, patch, resource, state, before, after, card) in cases {
        ui_update(visual, &workbench, |app, window, cx| {
            app.registry = Arc::new(Registry::builtin());
            let opened = opened_patch(id, &patch);
            let reports = app
                .registry
                .project(&opened.snapshot, &Cancellation::default());
            app.install(opened, reports, cx);
            app.show_lenses(window, cx);
            app.navigate_lens("permissions", cx);
        });
        let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
        assert_eq!(rows.len(), 1, "{id}");
        let fact = rows[0].access.as_ref().expect("non-workflow access fact");
        assert_eq!(fact.resource, resource, "{id}");
        let expected_kind = if state == "Added" {
            diffz_core::lens::permissions::AccessKind::Added
        } else {
            diffz_core::lens::permissions::AccessKind::Removed
        };
        assert_eq!(fact.kind, expected_kind, "{id}");
        assert_eq!(fact.before.as_deref(), before, "{id}");
        assert_eq!(fact.after.as_deref(), after, "{id}");
        let texts = ui_texts(visual, &workbench).join(" | ");
        assert!(texts.contains(state), "{id}: {texts}");
        assert!(texts.contains(card), "{id}: {texts}");
        assert!(texts.contains(resource), "{id}: {texts}");
        assert!(
            texts.contains("Old ") && texts.contains("New "),
            "{id}: excerpt missing line numbers: {texts}"
        );
    }
    // Paired deny -> allow in the same hunk becomes Changed on both sides.
    let paired = hunk_patch(
        path,
        10,
        &[
            "   \"permissions\": {",
            "-    \"deny\": [",
            "+    \"allow\": [",
            "-      \"Bash(rm *)\"",
            "+      \"Bash(rm *)\"",
            "     ]",
        ],
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("paired-deny-allow", &paired);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 2, "old and new sides are both flagged");
    for row in &rows {
        let fact = row.access.as_ref().expect("paired access fact");
        assert_eq!(fact.resource, "Bash(rm *)");
        assert_eq!(
            fact.kind,
            diffz_core::lens::permissions::AccessKind::Changed
        );
        assert_eq!(fact.before.as_deref(), Some("deny"));
        assert_eq!(fact.after.as_deref(), Some("allow"));
    }
    assert!(rows.iter().any(|row| row.range.unwrap().0 == Side::Left));
    assert!(rows.iter().any(|row| row.range.unwrap().0 == Side::Right));
    for index in 0..rows.len() {
        ui_update(visual, &workbench, |app, _, cx| {
            app.select_result(index, false, None, cx);
        });
        let texts = ui_texts(visual, &workbench).join(" | ");
        assert!(texts.contains("Changed"), "{texts}");
        assert!(texts.contains("Before: deny"), "{texts}");
        assert!(texts.contains("Requested: allow"), "{texts}");
        assert!(
            texts.contains("Old 12 · New —") || texts.contains("Old — · New 12"),
            "paired excerpt should name both sides: {texts}"
        );
    }
}

#[gpui_kit::test]
fn unknown_list_permission_flag_renders_inline_patch_excerpt(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch(
        ".claude/settings.json",
        12,
        &[
            "       \"Bash(cargo test *)\",",
            "       \"Bash(cargo build *)\",",
            "-      \"Bash(make check)\"",
            "+      \"Bash(make check)\",",
            "+      \"Bash(curl *)\"",
            "     ],",
        ],
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("permissions-unknown-list", &patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].access.is_none(),
        "an unknown list flag must not invent an access fact"
    );
    assert_eq!(rows[0].range.map(|(side, _, _)| side), Some(Side::Right));
    let line = rows[0].range.unwrap().1;
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(
        texts.contains(&format!("Old — · New {line} · +")),
        "inline patch excerpt missing for fact-less permission flag: {texts}"
    );
    assert!(texts.contains("Bash(curl *)"), "{texts}");
}

#[gpui_kit::test]
fn permission_excerpt_shows_four_rows_centered_on_the_target_line(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch(
        ".claude/settings.json",
        10,
        &[
            "       \"Bash(cargo test *)\",",
            "       \"Bash(cargo build *)\",",
            "-      \"Bash(make check)\"",
            "+      \"Bash(make check)\",",
            "+      \"Bash(curl *)\"",
            "       \"Bash(cargo fmt *)\",",
            "       \"Bash(cargo clippy *)\",",
            "     ],",
            "     \"deny\": []",
        ],
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("permissions-excerpt-window", &patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 1);
    let excerpts: Vec<_> = ui_texts(visual, &workbench)
        .into_iter()
        .filter(|text| text.starts_with("Old "))
        .collect();
    assert_eq!(excerpts.len(), 4, "{excerpts:?}");
    assert!(
        excerpts[0].contains("Bash(make check)") && excerpts[0].contains('-'),
        "{excerpts:?}"
    );
    assert!(
        excerpts[1].contains("Bash(make check)") && excerpts[1].contains('+'),
        "{excerpts:?}"
    );
    assert!(
        excerpts[2].contains("Bash(curl *)")
            && excerpts[2].contains("New ")
            && excerpts[2].contains('+'),
        "{excerpts:?}"
    );
    assert!(excerpts[3].contains("Bash(cargo fmt *)"), "{excerpts:?}");
}

#[gpui_kit::test]
fn comment_on_removed_permission_entry_reopens_cleanly(cx: &mut TestAppContext) {
    let services = Arc::new(Queued::default());
    let (app_entity, visual) = rooted_ui(cx);
    let path = ".claude/settings.json";
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,6 +1,6 @@\n {{\n   \"permissions\": {{\n     \"allow\": [\"Read\"],\n-    \"deny\": [\"Bash(curl *)\"],\n+    \"deny\": [],\n+    \"defaultMode\": \"bypassPermissions\"\n-    \"defaultMode\": \"plan\"\n   }}\n"
    );
    ui_update_return(visual, &app_entity, |app, window, cx| {
        app.services = services.clone();
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("removed-permission-draft", &patch);
        let reports = app
            .registry
            .project(&opened.snapshot, &Cancellation::default());
        app.install(opened, reports, cx);
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
        let rows = app.results();
        let left = rows
            .iter()
            .position(|row| {
                row.range.is_some_and(|(side, _, _)| side == Side::Left)
                    && row.access.as_ref().is_some_and(|fact| {
                        fact.kind == diffz_core::lens::permissions::AccessKind::Removed
                    })
            })
            .expect("a removed permission row");
        app.select_result(left, false, Some(window), cx);
        app.command(crate::commands::Command::Comment, window, cx);
        assert_eq!(app.panel, super::Panel::Line);
    });
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes("r e m o v e d space d e n y");
    visual.simulate_keystrokes("escape");
    let draft = ui_update_return(visual, &app_entity, |app, window, cx| {
        let draft = app
            .active
            .as_ref()
            .unwrap()
            .drafts
            .iter()
            .find(|d| d.body == "removed deny")
            .expect("comment created a draft")
            .clone();
        assert_eq!(draft.side, Side::Left);
        assert_eq!((draft.start_line, draft.line), (4, 4));
        assert_eq!(app.active.as_ref().unwrap().drafts.len(), 1);
        // Reopen the removed permission from the lens and open the same draft cleanly.
        app.show_lenses(window, cx);
        app.navigate_lens("permissions", cx);
        let rows = app.results();
        let left = rows
            .iter()
            .position(|row| row.range.is_some_and(|(side, _, _)| side == Side::Left))
            .expect("a removed permission row");
        app.select_result(left, false, Some(window), cx);
        app.command(crate::commands::Command::Comment, window, cx);
        assert_eq!(app.panel, super::Panel::Line);
        assert_eq!(app.selected_draft.as_ref(), Some(&draft.id));
        assert_eq!(
            app.composer.draft_input.read(cx).value(),
            draft.body,
            "reopened editor should hold the draft body"
        );
        assert_eq!(app.active.as_ref().unwrap().drafts.len(), 1);
        let context = app.line_context.as_ref().expect("comment line context");
        assert_eq!(context.start.side, Side::Left);
        assert_eq!(context.start.line, draft.start_line);
        assert_eq!(context.end.line, draft.line);
        draft
    });
    assert_eq!(draft.start_line, 4);
}

fn lens_item(id: &str, kind: &str, label: &str, line: u32, end: u32) -> LensEntity {
    LensEntity {
        id: id.into(),
        kind: kind.into(),
        label: label.into(),
        line,
        end,
        ..Default::default()
    }
}

#[cfg(feature = "syntax")]
#[gpui_kit::test]
fn api_detail_renders_inline_signature_token_diff(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let old_sig = "pub fn open(path: &str, mode: Mode) -> bool";
    let new_sig = "pub fn open(file: &str, mode: Mode) -> u64";
    let patch = format!(
        "diff --git a/lib.rs b/lib.rs\n--- a/lib.rs\n+++ b/lib.rs\n@@ -1 +1 @@\n-{old_sig}\n+{new_sig}\n"
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("api-token-diff", &patch);
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        let mut old = lens_item("function:open", "function", "open", 1, 1);
        old.fields.insert("signature".into(), old_sig.into());
        old.evidence.insert("signature".into(), 1);
        let mut new = lens_item("function:open", "function", "open", 1, 1);
        new.fields.insert("signature".into(), new_sig.into());
        new.evidence.insert("signature".into(), 1);
        app.lenses.comparisons.push(Comparison {
            lens: "api".into(),
            file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 1,
                end: 1,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("api", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].api,
        Some((Some(old_sig.into()), Some(new_sig.into())))
    );
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(
        texts.contains(&format!("Old signature: {old_sig}")),
        "{texts}"
    );
    assert!(
        texts.contains(&format!("New signature: {new_sig}")),
        "{texts}"
    );
    let (old_segments, new_segments) =
        diffz_core::lens::api::signature_tokens_diff(old_sig, new_sig);
    let changed = |segments: &[(String, bool)]| {
        segments
            .iter()
            .filter(|(_, changed)| *changed)
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>()
            .join("")
    };
    assert!(changed(&old_segments).contains("path"));
    assert!(!changed(&old_segments).contains("mode"));
    assert!(changed(&new_segments).contains("file"));
    assert!(changed(&new_segments).contains("u64"));
    assert!(!changed(&new_segments).contains("Mode"));
    visual.update(|window, cx| {
        window.render_frame(cx);
        let painted = gpui_kit::base::test_support::texts(window);
        for (id, expected) in [
            ("api-old-signature", old_sig),
            ("api-new-signature", new_sig),
        ] {
            let row = window.find(id);
            let tokens: Vec<_> = painted
                .iter()
                .filter(|text| text.visible() && text.path().starts_with(row.path()))
                .collect();
            assert!(
                tokens.len() > 1,
                "{id} should render signature segments: {tokens:?}"
            );
            let joined: String = tokens.iter().map(|text| text.text()).collect();
            assert_eq!(
                joined, expected,
                "{id} tokens must not add spaces or line breaks"
            );
            let top = tokens[0].bounds().top();
            for token in &tokens {
                assert!(
                    (token.bounds().top() - top).abs() <= px(1.),
                    "{id} token {:?} stacked on its own line: {:?} vs {:?}",
                    token.text(),
                    token.bounds(),
                    tokens[0].bounds()
                );
            }
        }
    });
}

#[cfg(feature = "syntax")]
#[gpui_kit::test]
fn added_api_wraps_a_whole_signature_above_one_row_of_actions(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let first = "pub fn first(path: &str, options: Options, mode: AccessMode) -> bool { true }";
    let second = "pub fn second() {}";
    let patch = hunk_patch(
        "src/lib.rs",
        1,
        &[&format!("+{first}"), &format!("+{second}")],
    );
    let changes = diffz_core::lens::model::compare(
        diffz_core::lens::api::extract("").unwrap(),
        diffz_core::lens::api::extract(&format!("{first}\n{second}\n")).unwrap(),
    )
    .unwrap();
    ui_update(visual, &workbench, |app, window, cx| {
        let opened = opened_patch("api-added", &patch);
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        app.preferred_widths.overview = 280.;
        app.lenses.comparisons.push(Comparison {
            lens: "api".into(),
            file,
            result: Ok(changes),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("api", cx);
    });
    visual.update(|w, c| {
        let signature = w.find("api-new-signature").bounds();
        assert!(signature.size.height > px(20.));
        let y = w.find("Previous").bounds().top();
        assert_eq!(
            w.find("lens-comment").bounds().size.width,
            crate::design::CONTROL_HEIGHT
        );
        for id in ["Next", "lens-comment", "lens-open"] {
            assert_eq!(w.find(id).bounds().top(), y);
        }
        w.click("Previous", c);
        assert_eq!(workbench.read(c).lenses.selected, 1);
        w.render_frame(c);
        w.click("Next", c);
        assert_eq!(workbench.read(c).lenses.selected, 0);
    });
}

#[cfg(feature = "syntax")]
#[gpui_kit::test]
fn api_multiline_signature_narrows_to_changed_line_for_comments(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let old_source =
        "pub fn open(\n    path: &str,\n    mode: Mode,\n) -> Result<(), Error> {\n    old();\n}\n";
    let new_source =
        "pub fn open(\n    path: &str,\n    mode: u64,\n) -> Result<(), Error> {\n    new();\n}\n";
    let patch = concat!(
        "diff --git a/src/foo.rs b/src/foo.rs\n",
        "--- a/src/foo.rs\n+++ b/src/foo.rs\n",
        "@@ -2,3 +2,3 @@\n",
        "     path: &str,\n",
        "-    mode: Mode,\n",
        "+    mode: u64,\n",
        " ) -> Result<(), Error> {\n"
    );
    let old = diffz_core::lens::api::extract(old_source).unwrap();
    let new = diffz_core::lens::api::extract(new_source).unwrap();
    let changes = diffz_core::lens::model::compare(old, new).unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (changes[0].side, changes[0].line, changes[0].end),
        (Side::Right, 1, 4),
        "the extractor anchors the whole multiline signature"
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("api-range", patch);
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        app.lenses.comparisons.push(Comparison {
            lens: "api".into(),
            file,
            result: Ok(changes),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("api", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].range,
        Some((Side::Right, 3, 3)),
        "the changed parameter line inside the hunk wins over the signature start"
    );
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Old signature:"), "{texts}");
    visual.update(|window, _| {
        assert!(
            window.try_find("lens-comment").is_some(),
            "the narrowed changed line should keep Comment available"
        );
    });
}

#[gpui_kit::test]
fn api_lens_claims_library_sources_beyond_lib_rs(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    ui_update(visual, &workbench, |app, _, _| {
        app.registry = Arc::new(Registry::builtin());
        let opened = opened_patch("api-claim", &hunk_patch("src/foo.rs", 1, &["-old", "+new"]));
        let requests = app.registry.file_requests(&opened.snapshot);
        assert!(
            requests.iter().any(|request| {
                request.lens == "api"
                    && request.files.iter().any(|id| {
                        opened
                            .snapshot
                            .file(id)
                            .is_some_and(|file| file.display_path() == "src/foo.rs")
                    })
            }),
            "{requests:?}"
        );
        let excluded = opened_patch(
            "api-claim-excluded",
            &hunk_patch("tests/api.rs", 1, &["-old", "+new"]),
        );
        assert!(
            app.registry
                .file_requests(&excluded.snapshot)
                .iter()
                .all(|request| request.lens != "api")
        );
        let limits = app
            .lens_catalog()
            .into_iter()
            .find(|(key, _, _)| *key == "api")
            .expect("the API lens has a catalog entry")
            .2;
        assert!(limits.contains("Top-level public functions"), "{limits}");
        assert!(limits.contains("src/**/*.rs"), "{limits}");
        assert!(limits.contains("build.rs"), "{limits}");
        assert!(limits.contains("src/bin"), "{limits}");
        assert!(limits.contains("tests.rs"), "{limits}");
        assert!(limits.contains("Impl methods"), "{limits}");
        assert!(limits.contains("macros"), "{limits}");
    });
}

#[gpui_kit::test]
fn workflow_links_target_removed_left_and_added_right_and_switch_files(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let ci = concat!(
        "diff --git a/.github/workflows/ci.yml b/.github/workflows/ci.yml\n",
        "--- a/.github/workflows/ci.yml\n+++ b/.github/workflows/ci.yml\n",
        "@@ -1,5 +1,5 @@\n",
        " jobs:\n",
        "   deploy:\n",
        "     needs:\n",
        "-      build\n",
        "+      lint\n",
        "     runs-on: ubuntu-latest\n"
    );
    let release = concat!(
        "diff --git a/.github/workflows/release.yml b/.github/workflows/release.yml\n",
        "--- a/.github/workflows/release.yml\n+++ b/.github/workflows/release.yml\n",
        "@@ -1,3 +1,3 @@\n",
        " jobs:\n",
        "   publish:\n",
        "-    needs: build\n",
        "+    needs: deploy\n"
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("workflow-links", &format!("{ci}{release}"));
        let ci_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|file| file.display_path() == ".github/workflows/ci.yml")
            .unwrap()
            .id
            .clone();
        let release_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|file| file.display_path() == ".github/workflows/release.yml")
            .unwrap()
            .id
            .clone();
        app.install(opened, vec![], cx);
        let mut old = lens_item("deploy", "job", "ci-job", 2, 5);
        old.links.insert("build".into(), "build".into());
        old.links.insert("setup".into(), "setup".into());
        old.evidence.insert("build".into(), 4);
        old.evidence.insert("setup".into(), 3);
        let mut new = lens_item("deploy", "job", "ci-job", 2, 5);
        new.links.insert("lint".into(), "lint".into());
        new.links.insert("setup".into(), "setup".into());
        new.evidence.insert("lint".into(), 4);
        new.evidence.insert("setup".into(), 3);
        app.lenses.comparisons.push(Comparison {
            lens: "workflow".into(),
            file: ci_file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 4,
                end: 4,
            }]),
        });
        let mut old = lens_item("publish", "job", "publish", 2, 3);
        old.links.insert("build".into(), "build".into());
        old.evidence.insert("build".into(), 3);
        let mut new = lens_item("publish", "job", "publish", 2, 3);
        new.links.insert("deploy".into(), "deploy".into());
        new.evidence.insert("deploy".into(), 3);
        app.lenses.comparisons.push(Comparison {
            lens: "workflow".into(),
            file: release_file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 3,
                end: 3,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("workflow", cx);
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains(".github/workflows/release.yml"), "{texts}");
    assert!(texts.contains("setup deploy Unchanged"), "{texts}");
    // The removed link selected on the old side, even though the same job adds a new link.
    visual.update(|window, cx| window.click(("workflow-link", 0usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses
                .workflow_target
                .as_ref()
                .map(|(side, line, end, _)| (*side, *line, *end)),
            Some((Side::Left, 4, 4))
        );
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .expect("removed link selects a line");
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Left, 4)
        );
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Old 4"), "{texts}");
    // Enter opens the file like Open File and keeps the picked workflow link.
    visual.update(|window, cx| window.press("enter", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert!(!app.lenses.open);
        assert_eq!(
            app.lenses
                .workflow_target
                .as_ref()
                .map(|(side, line, end, _)| (*side, *line, *end)),
            Some((Side::Left, 4, 4))
        );
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .expect("Enter keeps the removed link target");
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Left, 4)
        );
    });
    ui_update(visual, &workbench, |app, window, cx| {
        app.show_lenses(window, cx);
        app.navigate_lens("workflow", cx);
    });
    visual.update(|window, cx| window.click(("workflow-link", 0usize), cx));
    visual.update(|window, cx| window.click("lens-open", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert!(!app.lenses.open);
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .expect("Open File keeps the removed link target");
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Left, 4)
        );
    });
    ui_update(visual, &workbench, |app, window, cx| {
        app.show_lenses(window, cx);
        app.navigate_lens("workflow", cx);
    });
    // The added link targets the new side.
    visual.update(|window, cx| window.click(("workflow-link", 1usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses
                .workflow_target
                .as_ref()
                .map(|(side, line, end, _)| (*side, *line, *end)),
            Some((Side::Right, 4, 4))
        );
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .expect("added link selects a line");
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Right, 4)
        );
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("New 4"), "{texts}");
    // Comment also targets the removed old-side link.
    visual.update(|window, cx| window.click(("workflow-link", 0usize), cx));
    visual.update(|window, cx| window.click("lens-comment", cx));
    ui_update(visual, &workbench, |app, window, cx| {
        assert_eq!(app.panel, super::Panel::Line);
        let context = app.line_context.as_ref().expect("comment line context");
        assert_eq!((context.start.side, context.start.line), (Side::Left, 4));
        assert_eq!(context.end.line, 4);
        app.command(crate::commands::Command::Cancel, window, cx);
        assert_eq!(app.panel, super::Panel::None);
    });
    // Switching to the second changed workflow narrows the map to that workflow.
    visual.update(|window, cx| window.click(("workflow-file", 1usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.workflow_file, 1);
        assert_eq!(app.lenses.selected, 1);
    });
    visual.update(|window, _| {
        assert!(
            window.try_find(("workflow-job", 0usize)).is_some(),
            "the active workflow graph renders"
        );
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("publish"), "{texts}");
    assert!(!texts.contains("setup"), "{texts}");
}

#[gpui_kit::test]
fn schema_partial_recovery_shows_valid_model_and_warning_together(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = concat!(
        "diff --git a/schema.prisma b/schema.prisma\n",
        "--- a/schema.prisma\n+++ b/schema.prisma\n",
        "@@ -1,3 +1,3 @@\n",
        " model Release {\n",
        "-  version String\n",
        "+  version Int\n",
        " }\n"
    );
    let warning = "schema.prisma: after (right): model Artifact: missing target Outside for relation field release";
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("schema-partial", patch);
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        let mut old = lens_item("Release", "model", "Release", 1, 3);
        old.fields.insert("version".into(), "String".into());
        old.evidence.insert("version".into(), 2);
        let mut new = lens_item("Release", "model", "Release", 1, 3);
        new.fields.insert("version".into(), "Int".into());
        new.evidence.insert("version".into(), 2);
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file: file.clone(),
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }]),
        });
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file,
            result: Err(warning.into()),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
    });
    let rows = ui_update_return(visual, &workbench, |app, _, _| app.results());
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].error);
    assert!(rows[0].title.contains("Release"), "{}", rows[0].title);
    assert!(rows[1].error);
    assert!(rows[1].detail.contains("missing target Outside"));
    let summary = ui_update_return(visual, &workbench, |app, _, _| app.summary("schema"));
    assert_eq!(
        summary.as_deref(),
        Some("0 added, 1 changed, 0 removed · partial")
    );
    visual.update(|window, _| {
        assert!(window.try_find("lens-map").is_some(), "schema map renders");
        assert!(
            window.try_find("schema-warnings").is_some(),
            "warning banner renders"
        );
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Release"), "{texts}");
    assert!(texts.contains(warning), "{texts}");
}

#[gpui_kit::test]
fn schema_field_and_relation_click_select_exact_side_and_line(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = concat!(
        "diff --git a/schema.prisma b/schema.prisma\n",
        "--- a/schema.prisma\n+++ b/schema.prisma\n",
        "@@ -1,5 +1,6 @@\n",
        " model Release {\n",
        "   id Int @id\n",
        "-  legacy String\n",
        "+  title String\n",
        "+  slug String\n",
        "   version String\n",
        " }\n"
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("schema-fields", patch);
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        let mut old = lens_item("Release", "model", "Release", 1, 5);
        old.fields.insert("id".into(), "Int @id".into());
        old.fields.insert("legacy".into(), "String".into());
        old.fields.insert("version".into(), "String".into());
        old.evidence.insert("id".into(), 2);
        old.evidence.insert("legacy".into(), 3);
        old.evidence.insert("version".into(), 4);
        old.links.insert("owner".into(), "User".into());
        old.evidence.insert("owner".into(), 4);
        let mut new = lens_item("Release", "model", "Release", 1, 6);
        new.fields.insert("id".into(), "Int @id".into());
        new.fields.insert("title".into(), "String".into());
        new.fields.insert("slug".into(), "String".into());
        new.fields.insert("version".into(), "String".into());
        new.evidence.insert("id".into(), 2);
        new.evidence.insert("title".into(), 3);
        new.evidence.insert("slug".into(), 4);
        new.evidence.insert("version".into(), 5);
        new.links.insert("owner".into(), "User".into());
        new.evidence.insert("owner".into(), 4);
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 3,
                end: 4,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
    });
    // Added field slug targets its exact new-side line.
    visual.update(|window, cx| window.click(("schema-field", 1usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses.schema_target,
            Some((Side::Right, 4, 4, "slug".into()))
        );
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .expect("field selection");
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Right, 4)
        );
    });
    // Removed field legacy targets the old side and keeps Comment available.
    visual.update(|window, cx| window.click(("schema-field", 0usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses.schema_target,
            Some((Side::Left, 3, 3, "legacy".into()))
        );
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .expect("removed field selection");
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Left, 3)
        );
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Old 3"), "{texts}");
    // Enter keeps the picked schema field line instead of clearing the target.
    visual.update(|window, cx| window.press("enter", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert!(!app.lenses.open);
        assert_eq!(
            app.lenses.schema_target,
            Some((Side::Left, 3, 3, "legacy".into()))
        );
        let selection = app
            .viewport
            .as_ref()
            .unwrap()
            .borrow()
            .selection
            .clone()
            .expect("Enter keeps the removed field selection");
        assert_eq!(
            (selection.start.side, selection.start.line),
            (Side::Left, 3)
        );
    });
    ui_update(visual, &workbench, |app, window, cx| {
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
    });
    // Relation entries are selectable too.
    visual.update(|window, cx| window.click(("schema-relation", 0usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses
                .schema_target
                .as_ref()
                .map(|(side, line, end, name)| { (*side, *line, *end, name.contains("owner")) }),
            Some((Side::Right, 4, 4, true))
        );
    });
}

#[gpui_kit::test]
fn narrow_schema_falls_back_to_the_selectable_list(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = concat!(
        "diff --git a/schema.prisma b/schema.prisma\n",
        "--- a/schema.prisma\n+++ b/schema.prisma\n",
        "@@ -1,3 +1,3 @@\n",
        " model Release {\n",
        "-  version String\n",
        "+  version Int\n",
        " }\n"
    );
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("schema-narrow", patch);
        let file = opened.snapshot.patch.files[0].id.clone();
        app.install(opened, vec![], cx);
        let mut old = lens_item("Release", "model", "Release", 1, 3);
        old.fields.insert("version".into(), "String".into());
        old.evidence.insert("version".into(), 2);
        old.links.insert("owner".into(), "User".into());
        old.evidence.insert("owner".into(), 2);
        let mut new = lens_item("Release", "model", "Release", 1, 3);
        new.fields.insert("version".into(), "Int".into());
        new.evidence.insert("version".into(), 2);
        new.links.insert("owner".into(), "User".into());
        new.evidence.insert("owner".into(), 2);
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }]),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Release"), "{texts}");
    visual.update(|window, _| {
        assert!(
            window.try_find("lens-map").is_some(),
            "wide schema map renders"
        );
    });
    visual.simulate_resize(size(px(380.), px(700.)));
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(texts.contains("Release"), "{texts}");
    visual.update(|window, _| {
        assert!(
            window.try_find("lens-map").is_none(),
            "narrow schema should fall back to the list"
        );
        assert!(
            window.try_find(("lens-result", 1usize)).is_none(),
            "only a single result row exists"
        );
        assert!(
            window.try_find(("schema-field", 0usize)).is_some(),
            "narrow schema keeps clickable field rows"
        );
        assert!(
            window.try_find(("schema-relation", 0usize)).is_some(),
            "narrow schema keeps clickable relation rows"
        );
    });
    // Scroll the narrow content pane to each detail row and click it.
    scroll_lens_content_to(visual, ("schema-relation", 0usize).into());
    visual.update(|window, cx| {
        window.click_at(
            ("schema-relation", 0usize),
            gpui_kit::point(px(4.), px(2.)),
            cx,
        );
    });
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses
                .schema_target
                .as_ref()
                .map(|(side, line, end, name)| (*side, *line, *end, name.as_str())),
            Some((Side::Right, 2, 2, "owner User"))
        );
    });
    scroll_lens_content_to(visual, ("schema-field", 0usize).into());
    visual.update(|window, cx| {
        window.click_at(
            ("schema-field", 0usize),
            gpui_kit::point(px(4.), px(2.)),
            cx,
        );
    });
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(
            app.lenses.schema_target,
            Some((Side::Right, 2, 2, "version".into()))
        );
    });
}

#[gpui_kit::test]
fn workflow_failed_file_stays_visible_and_syncs_with_selection(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch(".github/workflows/ci.yml", 1, &["-old", "+new"])
        + &hunk_patch(".github/workflows/release.yml", 1, &["-old", "+new"]);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("workflow-failed-file", &patch);
        let ci_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == ".github/workflows/ci.yml")
            .unwrap()
            .id
            .clone();
        let release_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == ".github/workflows/release.yml")
            .unwrap()
            .id
            .clone();
        app.install(opened, vec![], cx);
        let mut old = lens_item("deploy", "job", "ci-job", 1, 2);
        old.links.insert("build".into(), "build".into());
        old.evidence.insert("build".into(), 1);
        let mut new = lens_item("deploy", "job", "ci-job", 1, 2);
        new.links.insert("build".into(), "build".into());
        new.evidence.insert("build".into(), 1);
        app.lenses.comparisons.push(Comparison {
            lens: "workflow".into(),
            file: ci_file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 1,
                end: 1,
            }]),
        });
        app.lenses.comparisons.push(Comparison {
            lens: "workflow".into(),
            file: release_file,
            result: Err("Could not read .github/workflows/release.yml".into()),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("workflow", cx);
        assert_eq!(app.lenses.workflow_file, 0);
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(
        texts.contains(".github/workflows/release.yml (error)"),
        "failed workflow file missing from switcher: {texts}"
    );
    assert!(texts.contains("Could not read"), "{texts}");
    visual.update(|window, _| {
        assert!(window.try_find("workflow-warnings").is_some());
        assert!(window.try_find(("workflow-job", 0usize)).is_some());
    });
    visual.update(|window, cx| window.click(("workflow-file", 1usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.workflow_file, 1);
        assert_eq!(app.lenses.selected, 1);
        let rows = app.results();
        assert!(rows[1].error);
    });
    visual.update(|window, _| {
        assert!(
            window.try_find(("workflow-job", 0usize)).is_none(),
            "failed workflow file should fall back to the list"
        );
        assert!(window.try_find("lens-map").is_none());
    });
    visual.update(|window, cx| window.press("up", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 0);
        assert_eq!(app.lenses.workflow_file, 0);
    });
    visual.update(|window, _| {
        assert!(window.try_find(("workflow-job", 0usize)).is_some());
    });
}

#[gpui_kit::test]
fn schema_failed_file_stays_visible_and_syncs_with_selection(cx: &mut TestAppContext) {
    let (workbench, visual) = rooted_ui(cx);
    let patch = hunk_patch("schema.prisma", 1, &[" model Release {", "-old", "+new"])
        + &hunk_patch("legacy.prisma", 1, &[" model Legacy {", "-old", "+new"]);
    ui_update(visual, &workbench, |app, window, cx| {
        app.registry = Arc::new(Registry::default());
        let opened = opened_patch("schema-failed-file", &patch);
        let schema_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "schema.prisma")
            .unwrap()
            .id
            .clone();
        let legacy_file = opened
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == "legacy.prisma")
            .unwrap()
            .id
            .clone();
        app.install(opened, vec![], cx);
        let mut old = lens_item("Release", "model", "Release", 1, 3);
        old.fields.insert("version".into(), "String".into());
        old.evidence.insert("version".into(), 2);
        let mut new = lens_item("Release", "model", "Release", 1, 3);
        new.fields.insert("version".into(), "Int".into());
        new.evidence.insert("version".into(), 2);
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file: schema_file,
            result: Ok(vec![Change {
                old: Some(old),
                new: Some(new),
                side: Side::Right,
                line: 2,
                end: 2,
            }]),
        });
        app.lenses.comparisons.push(Comparison {
            lens: "schema".into(),
            file: legacy_file,
            result: Err("legacy.prisma: missing target User for relation field owner".into()),
        });
        app.show_lenses(window, cx);
        app.navigate_lens("schema", cx);
        assert_eq!(app.lenses.schema_file, 0);
    });
    let texts = ui_texts(visual, &workbench).join(" | ");
    assert!(
        texts.contains("legacy.prisma (error)"),
        "failed schema file missing from switcher: {texts}"
    );
    assert!(texts.contains("missing target User"), "{texts}");
    visual.update(|window, _| {
        assert!(window.try_find("schema-warnings").is_some());
        assert!(window.try_find("lens-map").is_some());
    });
    visual.update(|window, cx| window.click(("schema-file", 1usize), cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.schema_file, 1);
        assert_eq!(app.lenses.selected, 1);
        let rows = app.results();
        assert!(rows[1].error);
    });
    visual.update(|window, _| {
        assert!(
            window.try_find("lens-map").is_none(),
            "failed schema file should fall back to the list"
        );
    });
    visual.update(|window, cx| window.press("up", cx));
    ui_update(visual, &workbench, |app, _, _| {
        assert_eq!(app.lenses.selected, 0);
        assert_eq!(app.lenses.schema_file, 0);
    });
}
