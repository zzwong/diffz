use super::{narrow_comments, settle, suggestion_review};
use diffz_core::{
    domain::Side,
    provider::Opened,
    review_details::{ThreadLocation, ThreadPart},
};
use gpui_kit::{TestAppContext, point, px, test::TestWindowExt};
use serde_json::{Value, json};

fn discussion(mut position: Value, body: &str) -> Opened {
    let mut review = suggestion_review(Side::Right, true);
    let snapshot = &mut review.snapshot;
    let remote = snapshot.remote.as_ref().unwrap();
    position["position_type"] = json!("text");
    position["old_path"] = json!("a.rs");
    position["new_path"] = json!("a.rs");
    position["head_sha"] = json!(remote.head);
    position["base_sha"] = json!(remote.comparison_base);
    position["start_sha"] = json!(remote.target_tip);
    snapshot.comments = diffz_adapters::gitlab::discussion_comments(
        &[
            json!({"notes":[{"id":1,"type":"DiffNote","author":{"username":"Bo"},"body":body,"position":position}]}),
        ],
        &mut snapshot.overview,
    );
    review
}

fn shifted(new_line: Option<u32>) -> Opened {
    let hash = "0973b0b779533bb9fb584987e16ebcddbfe706f1";
    let mut review = discussion(
        json!({"old_line":4,"new_line":new_line,"line_range":{
            "start":{"type":"old","old_line":2,"new_line":null,"line_code":format!("{hash}_2_2")},
            "end":{"type":null,"old_line":4,"new_line":2,"line_code":format!("{hash}_4_2")}
        }}),
        "```suggestion:-1+0\ncombined\n```",
    );
    review.snapshot.patch = diffz_core::patch::parse_patch(
        b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,4 +1,2 @@\n a\n-b\n-c\n d\n",
        Default::default(),
    )
    .unwrap();
    review
}

#[gpui_kit::test]
fn shifted_context_keeps_the_left_thread_but_copies_new_lines(cx: &mut TestAppContext) {
    let review = shifted(Some(2));
    assert_eq!(review.snapshot.comments[0].start_line, Some(2));
    check_change(cx, review, Side::Left, 4, "a\nd");
}

#[gpui_kit::test]
fn short_offsets_include_the_anchor_and_only_the_requested_neighbours(cx: &mut TestAppContext) {
    for (suffix, original) in [("-1", "first\nnew"), ("+1", "new\nlast")] {
        let review = discussion(
            json!({"new_line":2,"old_line":null}),
            &format!("```suggestion:{suffix}\ncombined\n```"),
        );
        check_change(cx, review, Side::Right, 2, original);
    }
}

fn check_change(cx: &mut TestAppContext, review: Opened, side: Side, line: u32, original: &str) {
    let (app, visual) = narrow_comments(review, cx);
    visual.update(|w, cx| {
        let active = app.read(cx).active.as_ref().unwrap();
        let index = &active.threads;
        assert!(
            matches!(index.location(1), ThreadLocation::Line(p) if (p.side,p.line)==(side,line))
        );
        assert_eq!(
            index.suggestion_count(&active.snapshot, index.group(1).unwrap()),
            1
        );
        w.press("enter", cx);
        settle(w, cx);
        let block = w.within("thread-change-0-0");
        let old = block.find("removed").bounds();
        let new = block.find("added").bounds();
        let whole = format!("{original}\ncombined");
        for (first, last, expected) in [
            (old, old, original),
            (new, new, "combined"),
            (old, new, &whole),
        ] {
            w.drag(
                point(first.left() + px(10.), first.top() + px(10.)),
                point(last.right() - px(10.), last.bottom() - px(10.)),
                cx,
            );
            settle(w, cx);
            w.press(
                if cfg!(target_os = "macos") {
                    "cmd-c"
                } else {
                    "ctrl-c"
                },
                cx,
            );
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), expected);
        }
    });
}

#[gpui_kit::test]
fn a_removed_line_keeps_its_marker_and_plain_code(cx: &mut TestAppContext) {
    let body = "```suggestion\nnew\n```";
    let review = discussion(json!({"old_line":2,"new_line":null}), body);
    let (app, visual) = narrow_comments(review, cx);
    visual.update(|w, cx| {
        let active = app.read(cx).active.as_ref().unwrap();
        let index = &active.threads;
        assert!(matches!(index.location(1), ThreadLocation::Line(p) if (p.side, p.line) == (Side::Left, 2)));
        assert_eq!(index.suggestion_count(&active.snapshot, index.group(1).unwrap()), 0);
        let [ThreadPart::Markdown(text)] = index.message(&active.snapshot, 0) else {
            panic!("Expected a fenced code block");
        };
        assert_eq!(active.snapshot.comments[0].body, body);
        assert_eq!(text.source, "```\nnew\n```");
        assert!(w.find("thread-code-1").visible());
        w.press("enter", cx);
        settle(w, cx);
        assert_eq!(app.read(cx).thread_root, Some(1));
        assert!(w.try_find("thread-change-0-0").is_none());
        assert!(w.within("line-thread-scroll").find("thread-code-1").visible());
    });
}

#[test]
fn removed_line_hides_only_complete_suggestion_labels() {
    let examples = concat!(
        "```rust\nlet x = 1;\n```\n",
        "````md\n```suggestion\nexample\n```\n````\n",
        "> ```suggestion\n> example\n> ```\n\n",
        "```suggestion:-1+\ninvalid\n```\n",
        "```suggestion\n```rust\nexample\n```\n\n```",
    );
    let body = format!(
        "Before\n  ````suggestion:+1\r\n  x\r\n````\n```suggestion:-1+2\ny\n```\n{examples}"
    );
    let review = discussion(json!({"old_line":2,"new_line":null}), &body);
    let index = diffz_core::review_details::ThreadIndex::new(&review.snapshot);
    let [ThreadPart::Markdown(text)] = index.message(&review.snapshot, 0) else {
        panic!("Expected one Markdown message");
    };
    assert_eq!(review.snapshot.comments[0].body, body);
    assert_eq!(
        text.source,
        format!("Before\n  ````\r\n  x\r\n````\n```\ny\n```\n{examples}")
    );
}

#[gpui_kit::test]
fn removed_line_suggestions_copy_as_plain_code(cx: &mut TestAppContext) {
    for (suffix, statement) in [
        ("", "return calculate_total();"),
        (":-1", "return calculate_total();"),
        (
            "",
            "return calculate_total(subtotal, tax, shipping, bulk_discount, applied_credits);",
        ),
    ] {
        let body = format!("```suggestion{suffix}\n{statement}\n```");
        let review = discussion(json!({"old_line":2,"new_line":null}), &body);
        let (app, visual) = narrow_comments(review, cx);
        visual.update(|w, cx| {
            let active = app.read(cx).active.as_ref().unwrap();
            let index = &active.threads;
            assert_eq!(
                index.suggestion_count(&active.snapshot, index.group(1).unwrap()),
                0
            );
            let [ThreadPart::Markdown(text)] = index.message(&active.snapshot, 0) else {
                panic!("Expected ordinary code");
            };
            assert!(text.fenced_preview);
            assert_eq!(text.source, format!("```\n{statement}\n```"));
            w.press("enter", cx);
            settle(w, cx);
            let bounds = w.find(("line-thread-comment", 1usize)).bounds();
            w.drag(
                point(bounds.left() + px(2.), bounds.top() + px(26.)),
                point(bounds.right() - px(2.), bounds.bottom() - px(16.)),
                cx,
            );
            settle(w, cx);
            w.press(
                if cfg!(target_os = "macos") {
                    "cmd-c"
                } else {
                    "ctrl-c"
                },
                cx,
            );
            assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), statement);
        });
    }
}

#[gpui_kit::test]
fn missing_or_ambiguous_evidence_never_supplies_original_lines(cx: &mut TestAppContext) {
    for case in [
        "absent",
        "mismatch",
        "duplicate",
        "stale",
        "range only",
        "older save",
    ] {
        let mut review = shifted((case != "range only").then_some(2));
        let comments = &mut review.snapshot.comments;
        match case {
            "absent" => comments[0].gitlab_refs.as_mut().unwrap().other_line = None,
            "mismatch" => comments[0].gitlab_refs.as_mut().unwrap().other_line = Some(1),
            "duplicate" => comments.push(comments[0].clone()),
            "stale" => comments[0].commit_id = "f".repeat(40),
            "older save" => {
                // The other coordinate used to conflate the position and range end.
                let mut saved = json!(comments[0]);
                saved["gitlab_refs"]
                    .as_object_mut()
                    .unwrap()
                    .remove("position_has_new_line");
                comments[0] = serde_json::from_value(saved).unwrap();
            }
            _ => {}
        }
        let (app, visual) = narrow_comments(review, cx);
        visual.update(|w, cx| {
            let active = app.read(cx).active.as_ref().unwrap();
            let index = &active.threads;
            if matches!(case, "absent" | "range only" | "older save") {
                assert!(
                    matches!(index.location(1), ThreadLocation::Line(p) if p.side == Side::Left)
                );
            }
            assert_eq!(
                index.suggestion_count(&active.snapshot, index.group(1).unwrap()),
                active.snapshot.comments.len()
            );
            w.press("enter", cx);
            settle(w, cx);
            let block = w.within("thread-change-0-0");
            assert!(block.try_find("removed").is_none(), "{case}");
            assert!(block.try_find("added").is_some());
        });
    }
}
