use super::*;
use core::prelude::v1::test;
use diffz_adapters::{
    entire::{EntireProvider, EntireReader, EntireRules},
    service::Services,
};
use gpui_kit::test::TestWindowExt;

fn setup(
    cx: &mut TestAppContext,
    enabled: bool,
    mirror: bool,
) -> (tempfile::TempDir, Entity<Workbench>, &mut VisualTestContext) {
    let dir = tempfile::tempdir().unwrap();
    let (cli, curl) = super::super::entire_fixture::install(dir.path(), "write-ok");
    let mut services = Services::new(&dir.path().join("state"), false).unwrap();
    services.register(
        Arc::new(EntireProvider::new(Some(Arc::new(
            EntireReader::with_curl(cli, curl),
        )))),
        enabled,
    );
    let mut review = services
        .open(
            OpenRequest::Remote {
                provider: ProviderId::ENTIRE,
                address: "https://entire.com/et/acme/-/trails/42/changes/widget/7".into(),
            },
            Cancellation::default(),
        )
        .unwrap();
    if mirror {
        let mut target = review.snapshot.remote.take().unwrap();
        target.entire.as_mut().unwrap().forge = "gh".into();
        review.snapshot =
            Snapshot::new("Mirror".into(), review.snapshot.patch, Some(target), vec![]);
    }
    for (name, file, side, start, line) in [
        ("range", 0, Side::Right, 1, 2),
        ("file", 0, Side::Right, 0, 0),
        ("old", 0, Side::Left, 1, 1),
        ("gone", 1, Side::Right, 0, 0),
    ] {
        review.drafts.push(Draft {
            id: DraftId(name.into()),
            snapshot: review.snapshot.id.clone(),
            file: review.snapshot.patch.files[file].id.clone(),
            side,
            start_line: start,
            line,
            file_level: line == 0,
            body: format!("Note on {name}"),
            version: 1,
            saved_version: 1,
            published: false,
        });
    }
    let (app, visual) = super::super::rich_ownership_test::rooted_workbench(cx);
    visual.simulate_resize(size(px(1400.), px(1100.)));
    visual.update(|_, cx| {
        app.update(cx, |a, cx| {
            a.services = Arc::new(services);
            a.install(review, vec![], cx);
            a.showing_home = false;
            a.set_panel(Panel::Preview);
        })
    });
    visual.run_until_parked();
    (dir, app, visual)
}
fn draw(w: &mut Window, cx: &mut App) {
    w.render_frame(cx);
    w.render_frame(cx);
}
fn preview(a: &Workbench, v: Verdict) -> PreparedReview {
    let active = a.active.as_ref().unwrap();
    PreparedReview::prepare(
        &EntireRules,
        OperationId("op".into()),
        &active.snapshot,
        active.drafts.clone(),
        v,
        "Review summary text".into(),
    )
    .unwrap()
}

#[gpui_kit::test]
fn entire_preview_lists_sent_and_local_drafts_and_requires_confirmation(cx: &mut TestAppContext) {
    let (dir, app, visual) = setup(cx, true, true);
    visual.update(|w, cx| {
        app.update(cx, |a, _| {
            a.verdict = Verdict::RequestChanges;
            assert_eq!(
                a.offered_verdicts(),
                [
                    (Verdict::Comment, "Publish findings"),
                    (Verdict::Approve, "Approve")
                ]
            );
            assert_eq!(a.verdict_in_force(), Verdict::Comment);
            a.review_preview = Some(ReviewPreview::Ready(Box::new(preview(a, Verdict::Comment))));
        });
        draw(w, cx);
        assert_eq!(w.find("prepared-account").description(), Some("account_1"));
        assert_eq!(
            w.find("prepared-repository").description(),
            Some("acme/widget · Change #7")
        );
        assert_eq!(
            w.find("prepared-base").description(),
            Some("c".repeat(40).as_str())
        );
        assert_eq!(
            w.find("prepared-commit").description(),
            Some("b".repeat(40).as_str())
        );
        assert_eq!(
            w.find("prepared-summary").description(),
            Some("Review summary text")
        );
        let range = w.find(("prepared-comment", 0usize));
        let label = range.label().unwrap();
        assert!(label.contains("data.json") && label.contains("1–2") && label.contains("low"));
        assert_eq!(range.description(), Some("Note on range"));
        assert!(
            w.find(("prepared-comment", 1usize))
                .label()
                .unwrap()
                .contains("file · low")
        );
        assert!(
            w.find(("skipped-draft", 0usize))
                .label()
                .unwrap()
                .contains("removed line")
        );
        assert!(
            w.find(("skipped-draft", 1usize))
                .label()
                .unwrap()
                .contains("absent")
        );
        assert!(
            w.find("findings-gate")
                .label()
                .unwrap()
                .contains("Findings gate")
        );
        assert!(
            w.find("findings-mirror")
                .label()
                .unwrap()
                .contains("GitHub pull request")
        );
        assert!(w.find("publish-exact").label().unwrap().contains("Confirm"));
        app.update(cx, |a, _| {
            a.verdict = Verdict::Approve;
            a.review_preview = Some(ReviewPreview::Ready(Box::new(preview(a, Verdict::Approve))));
        });
        draw(w, cx);
        assert!(w.try_find(("prepared-comment", 0usize)).is_none());
        assert!(w.try_find("findings-gate").is_none());
        assert_eq!(
            w.find("publish-exact").label(),
            Some("Confirm approval on Entire")
        );
        assert_eq!(
            w.find("prepared-commit").description(),
            Some("b".repeat(40).as_str())
        );
    });
    assert!(!dir.path().join("posts").exists());
}

#[gpui_kit::test]
fn entire_disabled_preview_names_the_flag_and_outbox_checks_remain_available(
    cx: &mut TestAppContext,
) {
    let (_dir, app, visual) = setup(cx, false, false);
    visual.update(|w, cx| {
        draw(w, cx);
        assert!(
            w.find("preview-read-only")
                .label()
                .unwrap()
                .contains("--allow-entire-writes")
        );
        assert!(w.try_find("publish-exact").is_none() && w.try_find("freeze").is_none());
        app.update(cx, |a, _| {
            a.set_panel(Panel::Outbox);
            for state in [OutboxState::Rejected, OutboxState::UnknownOutcome] {
                a.outbox.push(OutboxEntry {
                    prepared: preview(a, Verdict::Approve),
                    state,
                    baseline_review_ids: vec![],
                    remote_id: None,
                    phase: None,
                    diagnostic: Some(
                        if state == OutboxState::Rejected {
                            "The head moved. Refresh the Change."
                        } else {
                            "Result unknown."
                        }
                        .into(),
                    ),
                });
            }
        });
        draw(w, cx);
        assert_eq!(w.find(("refresh-change", 0usize)).label(), Some("Refresh"));
        assert!(
            w.find(("outbox-diagnostic", 0usize))
                .label()
                .unwrap()
                .contains("head moved")
        );
        assert_eq!(w.find(("reconcile", 1usize)).label(), Some("Reconcile"));
        assert!(
            w.find("outbox-note")
                .label()
                .unwrap()
                .contains("without resending")
        );
    });
}

#[gpui_kit::test]
fn outbox_follows_focus_through_a_long_list_of_operations(cx: &mut TestAppContext) {
    let (_dir, app, visual) = setup(cx, false, false);
    visual.simulate_resize(size(px(640.), px(560.)));
    visual.update(|w, cx| {
        app.update(cx, |a, c| {
            a.set_panel(Panel::Outbox);
            a.panel_focus.focus(w, c);
            let mut prepared = preview(a, Verdict::Approve);
            prepared.id = OperationId("operation-".repeat(5));
            a.outbox = vec![
                OutboxEntry {
                    prepared,
                    state: OutboxState::UnknownOutcome,
                    baseline_review_ids: vec![],
                    remote_id: None,
                    phase: None,
                    diagnostic: Some("Unknown outcome.".into()),
                };
                12
            ];
        });
        draw(w, cx);
        assert!(
            w.find(("outbox", 0usize)).bounds().size.height > crate::design::ROW_HEIGHT_TWO_LINE
        );
        w.press("shift-tab", cx);
        draw(w, cx);
        assert!(w.find(("reconcile", 11usize)).visible());
    });
}

#[gpui_kit::test]
fn approval_waits_for_confirmation_and_offers_refresh_on_conflict(cx: &mut TestAppContext) {
    approval_head_moved(cx, "write-approve-409", 1);
}

#[gpui_kit::test]
fn approval_preflight_offers_refresh_without_posting_when_head_moved(cx: &mut TestAppContext) {
    approval_head_moved(cx, "write-head", 0);
}

fn approval_head_moved(cx: &mut TestAppContext, scenario: &str, posts: usize) {
    let (dir, app, visual) = setup(cx, true, false);
    std::fs::write(dir.path().join("scenario"), scenario).unwrap();
    visual.update(|w, cx| {
        app.update(cx, |a, _| a.verdict = Verdict::Approve);
        draw(w, cx);
        assert!(w.try_find("publish-exact").is_none());
        w.click("freeze", cx);
    });
    visual.run_until_parked();
    assert!(!dir.path().join("posts").exists());
    visual.update(|w, cx| {
        draw(w, cx);
        let a = app.read(cx);
        assert!(
            matches!(&a.review_preview, Some(ReviewPreview::Ready(p))
                if p.verdict == Verdict::Approve && p.comments.is_empty()),
            "{}",
            a.status
        );
        w.click("publish-exact", cx);
    });
    visual.run_until_parked();
    visual.update(|w, cx| {
        draw(w, cx);
        let a = app.read(cx);
        assert!(a.panel == Panel::Outbox, "{}", a.status);
        let diagnostic = w.find(("outbox-diagnostic", 0usize));
        let message = diagnostic.label().unwrap();
        assert!(
            message.contains("head") && message.contains("moved"),
            "{message}"
        );
        assert_eq!(w.find(("refresh-change", 0usize)).label(), Some("Refresh"));
        assert!(
            a.active
                .as_ref()
                .unwrap()
                .drafts
                .iter()
                .all(|d| !d.published)
        );
    });
    assert_eq!(
        std::fs::read_to_string(dir.path().join("posts"))
            .unwrap_or_default()
            .lines()
            .count(),
        posts
    );
}

#[gpui_kit::test]
fn draft_navigation_preserves_the_review_and_does_not_prepare_a_send(cx: &mut TestAppContext) {
    let (dir, app, visual) = setup(cx, true, false);
    visual.update(|w, cx| {
        draw(w, cx);
        assert!(app.read(cx).review_dock(w).is_some());
        assert!(!app.read(cx).review_revealed_lines);
        w.click(("preview-draft", 0usize), cx);
        assert!(app.read(cx).review_revealed_lines);
        draw(w, cx);
        let a = app.read(cx);
        let view = a.viewport.as_ref().unwrap().borrow();
        let range = view.selection.as_ref().unwrap();
        assert_eq!(
            (range.start.line, range.end.line, range.start.side),
            (1, 2, Side::Right)
        );
        assert!(a.panel == Panel::Preview && a.review_preview.is_none());
    });
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|w, cx| {
        draw(w, cx);
        assert!(app.read(cx).review_dock(w).is_none());
        assert!(w.find("freeze").visible());
        w.click(("preview-draft", 0usize), cx);
        draw(w, cx);
        assert_eq!(app.read(cx).panel, Panel::None);
        assert!(app.read(cx).diff_focus.is_focused(w));
        assert!(app.read(cx).review_preview.is_none());
    });
    assert!(!dir.path().join("posts").exists());
}

#[gpui_kit::test]
fn skipped_only_preview_explains_each_draft_without_creating_an_operation(cx: &mut TestAppContext) {
    let (dir, app, visual) = setup(cx, true, false);
    visual.update(|w, cx| {
        app.update(cx, |a, _| {
            a.verdict = Verdict::Comment;
            a.active.as_mut().unwrap().drafts.drain(..2);
        });
        draw(w, cx);
        w.click("freeze", cx);
    });
    visual.run_until_parked();
    visual.update(|w, cx| {
        draw(w, cx);
        assert!(
            w.find("nothing-to-publish")
                .label()
                .unwrap()
                .contains("Add a summary or a finding")
        );
        for (index, body, reason) in [
            (0usize, "Note on old", "removed line"),
            (1, "Note on gone", "file absent at the reviewed head"),
        ] {
            let row = w.find(("skipped-draft", index));
            assert_eq!(row.description(), Some(body));
            assert!(row.label().unwrap().contains(reason));
        }
        assert!(w.try_find("publish-exact").is_none());
        app.update(cx, |a, cx| {
            a.publish(cx);
            assert!(!a.busy);
            assert!(a.services.outbox().unwrap().is_empty());
        });
    });
    assert!(!dir.path().join("posts").exists());
}

#[gpui_kit::test]
fn back_to_drafts_discards_confirmation_without_sending(cx: &mut TestAppContext) {
    let (dir, app, visual) = setup(cx, true, false);
    visual.update(|w, cx| {
        app.update(cx, |a, _| a.verdict = Verdict::Approve);
        draw(w, cx);
        w.click("freeze", cx);
    });
    visual.run_until_parked();
    visual.update(|w, cx| {
        draw(w, cx);
        assert!(w.try_find("publish-exact").is_some());
        w.click("back-to-drafts", cx);
        draw(w, cx);
        assert!(app.read(cx).review_preview.is_none());
        assert!(w.try_find("publish-exact").is_none());
        assert!(w.try_find(("preview-draft", 0usize)).is_some());
    });
    assert!(!dir.path().join("posts").exists());
}
