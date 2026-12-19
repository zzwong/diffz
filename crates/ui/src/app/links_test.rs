use super::{
    links::LinkOpenProbe,
    rich_ownership_test::{offline_workbench, opened},
};
use gpui_kit::{AppContext, ClipboardItem, TestAppContext};

const LINK: &str = "https://github.com/owner/repo/pull/42";

fn clipboard(cx: &mut TestAppContext) -> Option<String> {
    cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui_kit::test]
fn opening_a_link_preserves_status_and_clipboard_when_handled(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update(|cx| {
        cx.set_global(LinkOpenProbe::default());
        cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
    });
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.status = "Still here".into();
            app.open_external_url(LINK, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, _| assert_eq!(app.status, "Still here"));
    })
    .unwrap();
    assert_eq!(clipboard(cx).as_deref(), Some("unchanged"));
}

#[gpui_kit::test]
fn a_link_without_a_handler_is_named_and_copied_for_manual_opening(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update(|cx| {
        cx.set_global(LinkOpenProbe(std::cell::Cell::new(false)));
        cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
    });
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.open_external_url(LINK, cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, _| {
            assert_eq!(
                app.status,
                format!(
                    "Could not open {LINK} in a browser. Copied the link to the clipboard so you can open it manually."
                )
            );
        });
    })
    .unwrap();
    assert_eq!(clipboard(cx).as_deref(), Some(LINK));
}
