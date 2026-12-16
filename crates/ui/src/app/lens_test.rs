//! Lens reports through every way a snapshot is installed, and their flags in the one
//! annotation list.
use super::Workbench;
use diffz_core::{
    annotation::{Anchor, Annotation, DiffCheck, Severity},
    domain::*,
    export::ContextExport,
    lens::{Found, Lens, Mark, Spec},
    provider::*,
    registry::Registry,
    review::*,
};
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
use std::{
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
}
impl WorkbenchServices for Queued {
    fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        Ok(self.next.lock().unwrap().clone().expect("a queued review"))
    }
    fn preview(&self, r: OpenRequest, c: Cancellation) -> Result<Opened, ServiceError> {
        self.open(r, c)
    }
    fn accept_revision(
        &self,
        opened: &mut Opened,
        initial: Preferences,
    ) -> Result<(), ServiceError> {
        opened.view.preferences = initial;
        Ok(())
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
    let (window, workbench) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Workbench::new(services, registry, None, None, window, cx))
        })
        .unwrap()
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
    let (window, workbench) = cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Workbench::new(services, registry, None, None, window, cx))
        })
        .unwrap()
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
