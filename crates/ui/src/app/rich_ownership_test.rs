//! Headless Workbench lifecycle observation. No native renderer or service access.
use super::Workbench;
use diffz_core::{domain::*, export::ContextExport, provider::*, registry::Registry, review::*};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, WindowOptions};
use std::{path::PathBuf, rc::Rc, sync::Arc};

#[derive(Default)]
pub(super) struct Offline {
    pub next: Option<Opened>,
    pub discussions: Option<diffz_core::discussion::DiscussionList>,
}
impl WorkbenchServices for Offline {
    fn findings(
        &self,
        _: &RemoteTarget,
        _: Cancellation,
    ) -> Result<diffz_core::discussion::FindingList, ServiceError> {
        if self.discussions.is_none() {
            return Err("This provider cannot read findings".into());
        }
        Ok(diffz_core::discussion::FindingList {
            items: vec![],
            has_more: false,
            event_cursors: vec![],
            versions: vec![],
        })
    }
    fn discussions(
        &self,
        _: &RemoteTarget,
        _: Cancellation,
    ) -> Result<diffz_core::discussion::DiscussionList, ServiceError> {
        self.discussions
            .clone()
            .ok_or_else(|| "This provider cannot read discussions".into())
    }
    fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        panic!("unexpected open")
    }
    fn preview(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        Ok(self.next.clone().expect("unexpected preview"))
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
        "offline".into()
    }
    fn source_lines(
        &self,
        _: &RemoteTarget,
        _: &str,
        _: &str,
        start: u32,
        count: u32,
        cancel: Cancellation,
    ) -> Result<Vec<String>, ServiceError> {
        if cancel.cancelled() {
            return Err("process cancelled".into());
        }
        Ok((start..start + count)
            .map(|n| format!("line {n}"))
            .collect())
    }
}
pub(super) fn opened(path: &str, body: &str) -> Opened {
    let patch = format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-old\n+{body}\n"
    );
    let report = diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap();
    Opened {
        snapshot: Snapshot::new(path.into(), report, None, vec![]),
        drafts: vec![],
        view: SavedView::default(),
    }
}
pub(super) fn offline_workbench(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Workbench>) {
    cx.update(gpui_kit::init);
    cx.update(|cx| {
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| {
                Workbench::new(
                    Arc::new(Offline::default()),
                    Arc::new(Registry::default()),
                    None,
                    None,
                    window,
                    cx,
                )
            })
        })
        .unwrap()
    })
}

/// The workbench inside the window root the app uses, which binds Tab and keeps it inside a
/// dialog.
pub(super) fn rooted_workbench(
    cx: &mut TestAppContext,
) -> (Entity<Workbench>, &mut gpui_kit::VisualTestContext) {
    cx.update(gpui_kit::init);
    let slot = Rc::new(std::cell::RefCell::new(None));
    let out = slot.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let app = cx.new(|cx| {
            Workbench::new(
                Arc::new(Offline::default()),
                Arc::new(Registry::default()),
                None,
                None,
                window,
                cx,
            )
        });
        *out.borrow_mut() = Some(app.clone());
        gpui_kit::base::Root::new(app, window, cx)
    });
    let app = slot
        .borrow_mut()
        .take()
        .expect("the root built the workbench");
    (app, cx)
}

#[gpui_kit::test]
fn workbench_install_releases_prior_rich_payload_after_frame_retirement(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.settings.rich = true;
            app.install(opened("large.md", &"paragraph ".repeat(4096)), vec![], cx);
            assert!(app.rich_active());
        });
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let payload = cx
        .update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                let payload = Rc::downgrade(
                    &app.rich_cache
                        .as_ref()
                        .expect("rich render populated cache")
                        .items,
                );
                app.install(opened("small.rs", "fn main() {}"), vec![], cx);
                assert!(!app.rich_active());
                assert!(
                    app.rich_cache.is_none(),
                    "install invalidates copied rich text"
                );
                payload
            })
        })
        .unwrap();
    // Two replacement frames retire the previously painted rich element.
    for _ in 0..2 {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    assert!(
        payload.upgrade().is_none(),
        "replacement frames release retired rich payload"
    );
}

#[gpui_kit::test]
fn file_transition_releases_rich_payload_but_same_file_keeps_cache(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);

    let (rich, code) = cx
        .update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                app.settings.rich = true;
                let mut review = opened("large.md", &"paragraph ".repeat(4096));
                let mut code_review = opened("small.rs", "fn main() {}");
                let code = code_review.snapshot.patch.files.remove(0);
                let code_id = code.id.clone();
                let rich_id = review.snapshot.patch.files[0].id.clone();
                review.snapshot.patch.files.push(code);
                app.install(review, vec![], cx);
                (rich_id, code_id)
            })
        })
        .unwrap();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let payload = cx
        .update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| {
                let items = Rc::downgrade(&app.rich_cache.as_ref().unwrap().items);
                app.select_file(rich, cx);
                assert!(
                    Rc::ptr_eq(
                        &items.upgrade().unwrap(),
                        &app.rich_cache.as_ref().unwrap().items
                    ),
                    "same-file selection preserves cache and list state"
                );
                app.select_file(code, cx);
                assert!(!app.rich_active());
                assert!(app.rich_cache.is_none());
                items
            })
        })
        .unwrap();
    for _ in 0..2 {
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    assert!(
        payload.upgrade().is_none(),
        "file transition releases retired rich payload"
    );
}
