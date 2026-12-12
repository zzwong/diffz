use super::*;
use diffz_adapters::{service::Services, store::Store};
use diffz_core::provider::{Cancellation, OpenRequest, WorkbenchServices};
use gpui_kit::AppContext;
use std::{sync::Arc, time::Duration};

#[gpui_kit::test]
fn composer_handoff_keeps_the_pending_edit_until_sqlite_acknowledges_it(cx: &mut TestAppContext) {
    edit_during_open(cx, false);
}

#[gpui_kit::test]
fn composer_handoff_keeps_a_failed_edit_visible_for_retry(cx: &mut TestAppContext) {
    edit_during_open(cx, true);
}

#[gpui_kit::test]
fn composer_offered_revision_waits_for_discard_and_keeps_the_offer(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    let state = tempfile::tempdir().unwrap();
    attach_store(cx, &app, state.path());
    let next = opened("next.rs", "next");
    let expected = next.snapshot.id.clone();
    cx.simulate_keystrokes("x");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            let active = a.active.as_mut().unwrap();
            active.view_ack = active.view.revision;
            a.offered = Some(crate::app::RevisionOffer {
                opened: next,
                reports: vec![],
                progress: None,
            });
            a.accept_offer(c);
            assert!(a.offered.is_some());
            let d = draft(a).clone();
            let generation = a.draft_saves[&d.id].generation;
            a.finish_draft_save(&d.snapshot, &d.id, d.version, generation, Ok(d.version));
            assert!(a.begin_discard(c).is_none());
            let discarded = a.begin_discard(c).unwrap();
            a.command(commands::Command::Cancel, w, c);
            a.accept_offer(c);
            assert!(a.offered.is_some() && a.discarding(draft(a)) && a.busy);
            a.finish_discard(&discarded, Ok(()));
            assert!(!a.busy);
            a.accept_offer(c);
            assert!(a.offered.is_none());
            assert_eq!(a.active.as_ref().unwrap().snapshot.id, d.snapshot);
        })
    });
    cx.run_until_parked();
    cx.update(|_, c| {
        let a = app.read(c);
        assert!(!a.busy);
        assert_eq!(a.active.as_ref().unwrap().snapshot.id, expected);
    });
}

fn edit_during_open(cx: &mut TestAppContext, fail: bool) {
    let state = tempfile::tempdir().unwrap();
    let missing = tempfile::tempdir().unwrap();
    let (app, cx) = compose(cx, 280.);
    let snapshot = cx.update(|_, c| app.read(c).active.as_ref().unwrap().snapshot.clone());
    let db = attach_store(cx, &app, state.path());
    let current = OpenRequest::Resume(snapshot.id.clone());
    let stored = || {
        db.open(current.clone(), Cancellation::default())
            .unwrap()
            .drafts
            .remove(0)
    };
    cx.simulate_keystrokes("k e e p");
    flush(cx);
    let before = stored();
    assert_eq!(before.body, "keep");
    let (send, receive) = smol::channel::bounded(1);
    let next = OpenRequest::Fixture("F01".into());
    cx.update(|_, c| {
        app.update(c, |a, c| {
            let task = c.background_spawn(async move { Ok(receive.recv().await.unwrap()) });
            a.open_pending(
                next.clone(),
                false,
                Some((Cancellation::default(), task)),
                c,
            );
            assert!(a.is_opening(&next));
            if fail {
                // A store without this snapshot rejects the write before acknowledging it.
                a.services = Arc::new(Services::new(missing.path(), false).unwrap());
            }
        })
    });
    cx.simulate_keystrokes("x");
    send.try_send(opened("other.rs", "other")).unwrap();
    cx.run_until_parked();
    let retained = |cx: &mut VisualTestContext| {
        cx.update(|w, c| {
            w.render_frame(c);
            let a = app.read(c);
            assert!(!a.loading && a.loading_request.is_none() && !a.busy);
            assert_eq!(a.last_request.as_ref(), Some(&current));
            assert_eq!(a.active.as_ref().unwrap().snapshot.id, snapshot.id);
            assert!(a.panel == Panel::Line);
            assert_eq!(a.selected_draft.as_ref(), Some(&before.id));
            let input = a.composer.draft_input.read(c);
            assert!(input.focus_handle(c).is_focused(w));
            assert_eq!(input.value().as_ref(), "keepx");
        })
    };
    retained(cx);
    cx.update(|_, c| assert!(app.read(c).draft_pending(draft(app.read(c)))));
    assert_eq!(stored().body, "keep");
    flush(cx);
    if fail {
        retained(cx);
        assert_eq!(stored().body, "keep");
        cx.update(|_, c| {
            app.update(c, |a, _| {
                assert!(a.draft_error(draft(a)).is_some());
                a.services = db.clone();
            })
        });
        let form = cx.debug_bounds("line-comment").unwrap();
        inside(cx, form, &["retry-line-save"]);
        let retry = cx.debug_bounds("retry-line-save").unwrap();
        cx.simulate_click(retry.center(), Default::default());
        flush(cx);
    }
    let saved = stored();
    assert_eq!(saved.id, before.id);
    assert_eq!(saved.body, "keepx");
    assert!(saved.is_saved());
    retained(cx);
    switch_review(cx, &app, next);
    let original = stored();
    assert_eq!(original.id, saved.id);
    assert_eq!(original.body, saved.body);
    assert_eq!(original.version, saved.version);
    assert!(original.is_saved());
}

fn attach_store(
    cx: &mut VisualTestContext,
    app: &Entity<Workbench>,
    path: &std::path::Path,
) -> Arc<Services> {
    cx.update(|_, c| {
        app.update(c, |a, _| {
            let snapshot = &a.active.as_ref().unwrap().snapshot;
            Store::open(path).unwrap().put_snapshot(snapshot).unwrap();
            let db = Arc::new(Services::new(path, false).unwrap());
            a.services = db.clone();
            a.last_request = Some(OpenRequest::Resume(snapshot.id.clone()));
            db
        })
    })
}

fn flush(cx: &VisualTestContext) {
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
}

#[gpui_kit::test]
fn composer_handoff_from_commands(cx: &mut TestAppContext) {
    switch_from_picker(cx, SlashMenu::Commands, "/");
}

#[gpui_kit::test]
fn composer_handoff_from_table_columns(cx: &mut TestAppContext) {
    switch_from_picker(cx, SlashMenu::Table, "/ enter tab");
}

#[gpui_kit::test]
fn composer_handoff_from_language_back(cx: &mut TestAppContext) {
    switch_from_picker(cx, SlashMenu::Language, "/ down enter tab");
}

#[gpui_kit::test]
fn composer_handoff_from_saved_replies(cx: &mut TestAppContext) {
    switch_from_picker(cx, SlashMenu::Replies, "/ down down enter tab");
}

fn switch_from_picker(cx: &mut TestAppContext, menu: SlashMenu, keys: &'static str) {
    let state = tempfile::tempdir().unwrap();
    let (app, cx) = compose(cx, 280.);
    let db = attach_store(cx, &app, state.path());
    cx.simulate_keystrokes("k e e p space");
    cx.simulate_keystrokes(keys);
    flush(cx);
    let saved = cx.update(|w, c| {
        let a = app.read(c);
        let editor = &a.composer;
        assert_eq!(editor.comment_slash, Some(menu));
        let focus = match menu {
            SlashMenu::Commands => editor.draft_input.read(c).focus_handle(c),
            SlashMenu::Table => editor.table_columns_input.read(c).focus_handle(c),
            SlashMenu::Language | SlashMenu::Replies => editor.menu_back.clone(),
        };
        assert!(focus.is_focused(w));
        draft(a).clone()
    });
    switch_review(cx, &app, OpenRequest::Fixture("F01".into()));
    let original = db
        .open(OpenRequest::Resume(saved.snapshot), Cancellation::default())
        .unwrap();
    assert_eq!(original.drafts.len(), 1);
    let d = &original.drafts[0];
    assert_eq!(d.id, saved.id);
    assert_eq!(d.body, "keep /");
    assert_eq!((d.version, d.saved_version), (6, 6));
}

fn switch_review(cx: &mut VisualTestContext, app: &Entity<Workbench>, next: OpenRequest) {
    let snapshot = cx.update(|_, c| app.read(c).active.as_ref().unwrap().snapshot.clone());
    cx.update(|_, c| {
        app.update(c, |a, c| {
            assert!(!a.unsaved());
            a.take_handoff(Some(next.clone()), c).unwrap();
        })
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        w.render_frame(c);
        let a = app.read(c);
        assert_eq!(a.last_request.as_ref(), Some(&next));
        assert_ne!(a.active.as_ref().unwrap().snapshot.id, snapshot.id);
        assert!(!a.loading && !a.busy);
        assert!(a.panel == Panel::None && a.line_context.is_none());
        assert_eq!(a.composer.comment_slash, None);
        assert!(a.composer.comment_slash_range.is_none());
        assert!(a.diff_focus.is_focused(w));
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-k"
    } else {
        "ctrl-k"
    });
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.panel == Panel::Palette);
        assert!(a.palette_input.read(c).focus_handle(c).is_focused(w));
    });
    cx.simulate_keystrokes("escape");
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.diff_focus.is_focused(w));
        a.filter_input.read(c).focus_handle(c).focus(w, c);
    });
    filter_arrows(cx, app);
}

fn filter_arrows(cx: &mut VisualTestContext, app: &Entity<Workbench>) {
    cx.simulate_keystrokes("a b c left left x");
    cx.update(|_, c| assert_eq!(app.read(c).filter_input.read(c).value().as_ref(), "axbc"));
}

#[gpui_kit::test]
fn composer_inactive_picker_cannot_consume_filter_arrows(cx: &mut TestAppContext) {
    let (app, cx) = compose(cx, 280.);
    cx.simulate_keystrokes("/ enter");
    cx.update(|w, c| {
        app.update(c, |a, c| {
            assert_eq!(a.composer.comment_slash, Some(SlashMenu::Table));
            a.set_panel(Panel::None);
            a.filter_input.read(c).focus_handle(c).focus(w, c);
        });
        w.render_frame(c);
    });
    filter_arrows(cx, &app);
}
