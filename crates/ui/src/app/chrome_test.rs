mod quick_menu;
mod widths;
use super::{
    Panel, Workbench,
    rich_ownership_test::{offline_workbench, opened, rooted_workbench},
};
use crate::commands::Command;
use diffz_core::domain::{LocalCapture, LocalRepository, ProviderId, Side, SourcePoint};
use gpui_kit::{
    AppContext, Element, Entity, Focusable, KeyDownEvent, KeyUpEvent, Keystroke, MouseButton, Role,
    TestAppContext, VisualTestContext, accesskit, px, size, test::TestWindowExt,
};

#[gpui_kit::test]
fn only_compare_snapshots_reserve_the_revision_pair(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    let ordinary = "a → new-localization-files-for-multiple-platforms";
    let root = "/mnt/Release notes → atlas:desktop";
    let range = format!("{root} · topic→old…HEAD · cd37c671e05b → 22ad80036470");
    let range = range.as_str();
    let base = "cd37c671e05bfe0440520539094c32be4bc0e7c1";
    let head = "22ad800364703356142a3c801fbafdfbe51de706";
    let origin = format!("git:{root:?}:{base}:{head}");
    let other_source = format!("git:{root:?}:{head}:{head}");
    let other_destination = format!("git:{root:?}:{base}:{base}");
    let malformed = format!("git:{root:?}:{base}:{}z", &head[..39]);
    let unrelated = format!("patch:{root:?}:{base}:{head}");
    let mut pair_width = None;
    for width in [900., 1360.] {
        cx.simulate_resize(size(px(width), px(620.)));
        for (title, origin, capture, reserve) in [
            (ordinary, "patch-bytes", None, false),
            (ordinary, &origin, Some(LocalCapture::WorkingTree), false),
            (range, "patch-bytes", None, false),
            (range, r#"git:"/mnt/atlas":worktree"#, None, false),
            (range, r#"git:"/mnt/atlas":staged"#, None, false),
            (
                range,
                r#"git:"/mnt/atlas":cd37c671e05b:22ad80036470"#,
                None,
                false,
            ),
            (range, &other_source, None, false),
            (range, &other_destination, None, false),
            (range, &malformed, None, false),
            (range, &unrelated, None, false),
            (range, &origin, Some(LocalCapture::Staged), false),
            (range, &origin, Some(LocalCapture::WorkingTree), false),
            (
                "repo · main…HEAD · cd37c671e05b → 22ad80036470",
                &origin,
                Some(LocalCapture::Compare),
                true,
            ),
            (range, &origin, None, true),
            (range, &origin, Some(LocalCapture::Compare), true),
        ] {
            cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    let mut review = opened("demo.rs", "new");
                    review.snapshot.title = title.into();
                    review.snapshot.origin = origin.into();
                    review.snapshot.local = capture.map(|capture| LocalRepository {
                        root: root.into(),
                        capture,
                        base: None,
                    });
                    app.install(review, vec![], cx);
                    app.showing_home = false;
                });
                window.render_frame(cx);
            });
            assert_eq!(
                cx.debug_bounds("review-scope").is_some(),
                capture == Some(LocalCapture::Compare)
            );
            let pair = cx.debug_bounds("review-revisions");
            if reserve {
                let pair = pair.expect("the comparison still has its revision pair");
                assert!(pair.left() > px(0.) && pair.right() <= px(width));
                assert_eq!(pair.size.width, *pair_width.get_or_insert(pair.size.width));
                if title == range {
                    let prefix = cx.debug_bounds("revision-prefix").unwrap();
                    assert!(prefix.size.width >= px(120.));
                    assert!(prefix.bottom() <= pair.top());
                }
            } else {
                assert!(pair.is_none(), "ordinary title: {title} ({origin})");
            }
        }
    }
}

#[gpui_kit::test]
fn a_long_author_keeps_header_actions_and_their_focus_rings_in_view(cx: &mut TestAppContext) {
    check_long_author(cx, ProviderId::GITLAB);
}

#[gpui_kit::test]
fn a_long_author_keeps_github_scope_and_the_heading_in_view(cx: &mut TestAppContext) {
    check_long_author(cx, ProviderId::GITHUB);
}

pub(super) const NARROW_HEADERS: &[(f32, f32)] = &[
    (780., 520.),
    // Kit reserves 80 px for the traffic lights instead of 12 px on Linux.
    #[cfg(target_os = "linux")]
    (780. - (80. - 12.), 520.),
];

fn check_long_author(cx: &mut TestAppContext, provider: ProviderId) {
    use diffz_core::review_details::ReviewDecision;

    let github = provider.is_github();

    let (view, cx) = rooted_workbench(cx);
    let author = "W".repeat(96);
    let label = format!("by {author}");
    for dark in [true, false] {
        for (decision, draft) in [
            (Some(ReviewDecision::Approved), false),
            (Some(ReviewDecision::ChangesRequested), false),
            (None, false),
            (Some(ReviewDecision::ChangesRequested), true),
        ] {
            cx.update(|_, cx| {
                view.update(cx, |app, cx| {
                    let mut review = super::conversation::workbench_tests::entire_review();
                    let remote = review.snapshot.remote.as_mut().unwrap();
                    remote.provider = provider.clone();
                    remote.draft = draft;
                    if draft {
                        let rows = review.snapshot.patch.files[0].hunks[0].rows.make_mut();
                        let change = rows.clone();
                        for _ in 1..100 {
                            rows.extend_from_slice(&change);
                        }
                    }
                    review.snapshot.overview.author = Some(author.clone());
                    review.snapshot.overview.decision = decision;
                    app.install(review, vec![], cx);
                    app.showing_home = false;
                    app.dark = dark;
                });
            });
            for &(width, height) in [(900., 620.), (1360., 900.)].iter().chain(NARROW_HEADERS) {
                cx.simulate_resize(size(px(width), px(height)));
                cx.update(|window, cx| {
                    window.render_frame(cx);
                    let title = window.find("review-title");
                    let byline = window.find("review-author");
                    assert_eq!(byline.label(), Some(label.as_str()));
                    assert_eq!(window.try_find("review-scope").is_some(), github);
                    // Keep a usable hover target even when the title also truncates.
                    assert!(byline.bounds().size.width >= crate::design::CONTROL_HEIGHT);
                    assert!(
                        title.visible() && title.bounds().size.width >= px(120.),
                        "{width} with {decision:?}: {:?}",
                        title.bounds()
                    );
                    let mut placed = Vec::new();
                    for id in [
                        Some("reader-home"),
                        Some("files"),
                        github.then_some("review-scope"),
                        Some("source-chip"),
                        draft.then_some("state-chip"),
                        Some("review-title"),
                        Some("review-author"),
                        decision.map(|_| "decision-chip"),
                        Some("review-counts"),
                        Some("open"),
                        Some("preview"),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let item = window.find(id);
                        let bounds = match id {
                            "reader-home" | "files" | "review-scope" | "open" | "preview" => {
                                item.bounds().dilate(px(3.))
                            }
                            _ => item.bounds(),
                        };
                        assert!(
                            item.visible()
                                && bounds.left() >= px(0.)
                                && bounds.right() <= px(width)
                                && bounds.bottom() <= px(height),
                            "{id} at {width} with {decision:?}: {bounds:?}"
                        );
                        for (other, prior) in &placed {
                            let overlap = bounds.intersect(prior);
                            assert!(
                                overlap.size.width <= px(0.) || overlap.size.height <= px(0.),
                                "{id} {bounds:?} overlaps {other} {prior:?}"
                            );
                        }
                        placed.push((id, bounds));
                    }
                });
            }
        }
    }
}

#[gpui_kit::test]
fn a_short_byline_keeps_its_width_and_no_byline_leaves_no_gap(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    let mut natural = None;
    for (width, height) in [(1360., 900.), (900., 620.), (780., 520.)] {
        cx.simulate_resize(size(px(width), px(height)));
        let mut with_author = None;
        for author in [Some("Ada"), None] {
            cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    let mut review = opened("demo.rs", "new");
                    review.snapshot.title = "A long review title ".repeat(12);
                    review.snapshot.overview.author = author.map(str::to_owned);
                    app.install(review, vec![], cx);
                    app.showing_home = false;
                });
                window.render_frame(cx);
                let title = window.find("review-title").bounds();

                if author.is_some() {
                    let byline = window.find("review-author");
                    assert_eq!(byline.label(), Some("by Ada"));
                    assert_eq!(
                        byline.bounds().size.width,
                        *natural.get_or_insert(byline.bounds().size.width)
                    );
                    assert!(title.bottom() < byline.bounds().top());
                    with_author = Some(title);
                } else {
                    assert!(window.try_find("review-author").is_none());
                    assert_eq!(Some(title), with_author);
                }
            });
        }
    }
}

#[gpui_kit::test]
fn the_author_tooltip_wraps_the_complete_name_until_deactivation(cx: &mut TestAppContext) {
    let (_view, cx) = byline_review(cx);
    let author = "W".repeat(96);
    let pointer = cx.update(|w, _| w.find("review-author").bounds().center());
    cx.simulate_mouse_move(pointer, None, Default::default());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    let toolbar = cx.debug_bounds("toolbar").unwrap();
    for active in [true, false] {
        if !active {
            cx.deactivate_window();
        }
        cx.update(|window, cx| {
            window.render_frame(cx);
            let painted = gpui_kit::base::test_support::texts(window);
            let text = painted.iter().find(|t| t.visible() && t.text() == author);
            assert_eq!(text.is_some(), active);
            if let Some(text) = text {
                let bounds = text.bounds();
                assert!(bounds.top() > toolbar.bottom() && bounds.bottom() <= px(520.));
                assert!(bounds.left() >= px(0.) && bounds.right() <= px(780.));
                assert!(bounds.size.height > px(crate::design::Role::Caption.line_height()));
            }
        });
    }
}

fn byline_review(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(780.), px(520.)));
    cx.update(|window, cx| {
        window.activate_window();
        view.update(cx, |app, cx| {
            let mut review = super::conversation::workbench_tests::entire_review();
            review.snapshot.remote.as_mut().unwrap().provider =
                diffz_core::domain::ProviderId::GITLAB;
            review.snapshot.overview.decision =
                Some(diffz_core::review_details::ReviewDecision::ChangesRequested);
            review.snapshot.overview.author = Some("W".repeat(96));
            app.install(review, vec![], cx);
            app.showing_home = false;
            app.inspector_visible = true;
            app.preferred_widths.overview = 280.;
            app.diff_focus.focus(window, cx);
        });
        window.render_frame(cx);
    });
    cx.run_until_parked();
    (view, cx)
}

fn byline_tip(cx: &mut VisualTestContext) -> bool {
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        let author = "W".repeat(96);
        gpui_kit::base::test_support::texts(window)
            .iter()
            .any(|t| t.visible() && t.text() == author)
    })
}

#[gpui_kit::test]
fn the_byline_tip_does_not_pass_a_press_through_to_the_file_filter(cx: &mut TestAppContext) {
    let (view, cx) = byline_review(cx);
    let pointer = cx.update(|w, _| w.find("review-author").bounds().center());
    cx.simulate_mouse_move(pointer, None, Default::default());
    assert!(byline_tip(cx));
    let target = cx.update(|w, _| {
        let target = w.find("filter-reviewed").bounds().center();
        let author = "W".repeat(96);
        let text = gpui_kit::base::test_support::texts(w);
        let card = text.iter().find(|t| t.text() == author).unwrap().bounds();
        assert!(card.contains(&target), "{card:?} vs {target:?}");
        target
    });
    for hidden in [false, true] {
        cx.simulate_mouse_down(target, MouseButton::Left, Default::default());
        cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
        cx.update(|_, cx| assert_eq!(view.read(cx).browser.hide_reviewed, hidden));
    }
}

fn hold_key(cx: &mut VisualTestContext, key: &'static str) -> Keystroke {
    let keystroke = Keystroke::parse(key).unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    keystroke
}

#[gpui_kit::test]
fn the_byline_never_covers_a_focused_or_pressed_close_button(cx: &mut TestAppContext) {
    let (view, cx) = byline_review(cx);
    let pointer = cx.update(|w, _| w.find("review-author").bounds().center());
    for key in ["enter", "space"] {
        for hover_first in [false, true] {
            cx.update(|w, cx| {
                view.update(cx, |app, cx| {
                    app.inspector_visible = true;
                    app.context_selector.focus(w, cx);
                });
                w.render_frame(cx);
            });
            cx.simulate_keystrokes("tab");
            cx.update(|w, _| assert!(w.find("close").visible()));
            if hover_first {
                cx.simulate_mouse_move(pointer, None, Default::default());
                assert!(!byline_tip(cx));
            }
            let keystroke = hold_key(cx, key);
            cx.simulate_mouse_move(pointer, None, Default::default());
            assert!(!byline_tip(cx), "held {key}");
            cx.update(|_, cx| assert!(view.read(cx).inspector_visible));
            cx.simulate_event(KeyUpEvent { keystroke });
            cx.update(|_, cx| assert!(!view.read(cx).inspector_visible));
        }
    }
}

#[gpui_kit::test]
fn the_byline_dismisses_on_focus_change_and_does_not_open_during_a_drag(cx: &mut TestAppContext) {
    let (view, cx) = byline_review(cx);
    let pointer = cx.update(|w, _| w.find("review-author").bounds().center());
    cx.simulate_mouse_move(pointer, None, Default::default());
    assert!(byline_tip(cx));
    cx.update(|w, cx| view.read(cx).context_selector.clone().focus(w, cx));
    assert!(!byline_tip(cx));
    cx.update(|w, cx| view.read(cx).diff_focus.clone().focus(w, cx));
    let button = MouseButton::Left;
    let close = cx.update(|w, _| w.find("close").bounds().center());
    cx.simulate_mouse_move(close, None, Default::default());
    cx.simulate_mouse_down(close, button, Default::default());
    cx.simulate_mouse_move(pointer, button, Default::default());
    assert!(!byline_tip(cx));
    cx.simulate_mouse_up(pointer, button, Default::default());
    cx.update(|_, cx| assert!(view.read(cx).inspector_visible));
    cx.simulate_mouse_move(pointer, None, Default::default());
    assert!(byline_tip(cx));
}

#[gpui_kit::test]
fn the_byline_waits_for_key_release_after_focus_returns_to_the_diff(cx: &mut TestAppContext) {
    let (view, cx) = byline_review(cx);
    let pointer = cx.update(|w, _| w.find("review-author").bounds().center());
    for key in ["enter", "space"] {
        cx.update(|w, cx| view.read(cx).context_selector.clone().focus(w, cx));
        cx.simulate_keystrokes("tab");
        let keystroke = hold_key(cx, key);
        cx.update(|w, cx| view.read(cx).diff_focus.clone().focus(w, cx));
        cx.simulate_mouse_move(pointer, None, Default::default());
        assert!(!byline_tip(cx));
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.update(|_, cx| assert!(view.read(cx).inspector_visible));
        cx.simulate_mouse_move(pointer, None, Default::default());
        assert!(byline_tip(cx));
    }
}

#[gpui_kit::test]
fn the_byline_retires_visible_and_pending_tips_when_the_toolbar_reflows(cx: &mut TestAppContext) {
    let (view, cx) = byline_review(cx);
    cx.simulate_resize(size(px(900.), px(620.)));
    // Resize the file tree: a simulated window resize resets the test pointer to (0, 0).
    for visible in [true, false] {
        for width in [402., 282.] {
            let pointer = cx.update(|w, cx| {
                w.render_frame(cx);
                w.find("review-author").bounds().center()
            });
            cx.simulate_mouse_move(pointer, None, Default::default());
            if visible {
                assert!(byline_tip(cx));
            } else {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(100));
            }
            let before = cx.debug_bounds("toolbar").unwrap();
            cx.update(|w, cx| {
                view.update(cx, |app, _| app.preferred_widths.files = width);
                w.render_frame(cx);
                assert_eq!(w.mouse_position(), pointer);
            });
            assert_ne!(
                cx.debug_bounds("toolbar").unwrap().size.height,
                before.size.height
            );
            assert!(!byline_tip(cx), "files: {width}, visible: {visible}");
        }
    }
}

#[gpui_kit::test]
fn the_reader_keeps_file_actions_in_the_toolbar_and_progress_in_the_tree(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    for (width, tree, panel) in [
        (900., 405., 280.),
        (1099., 282., 400.),
        (1100., 282., 400.),
        (1100., 405., 405.),
        (1160., 282., 400.),
        (1200., 282., 400.),
        (1360., 612., 400.),
    ] {
        cx.simulate_resize(size(px(width), px(620.)));
        for path in [
            "limits.rs",
            "src/long/directory/name/with/an/exceptionally_long_document_name.md",
        ] {
            cx.update(|window, cx| {
                view.update(cx, |app, cx| {
                    app.install(opened(path, "text"), vec![], cx);
                    app.files_visible = true;
                    app.inspector_visible = true;
                    app.preferred_widths.files = tree;
                    app.preferred_widths.overview = panel;
                    app.settings.rich = true;
                });
                window.render_frame(cx);
            });
            let toolbar = cx.debug_bounds("toolbar").unwrap();
            let name = cx.debug_bounds("toolbar-path").unwrap();
            let progress = cx.debug_bounds("review-progress").unwrap();
            let (overview, mark, review) = cx.update(|w, _| {
                (
                    w.find("notes").bounds(),
                    w.find("mark-reviewed").bounds(),
                    w.find("preview").bounds(),
                )
            });
            let filename = cx.debug_bounds("toolbar-name").unwrap();
            assert!(
                filename.size.width >= px(50.) && filename.right() <= name.right(),
                "{width} {path}: {filename:?}"
            );
            assert!(
                name.size.width >= px(if path.contains('/') { 76. } else { 50. })
                    && name.left() >= toolbar.left(),
                "{width} {path}: {name:?}"
            );
            assert!(name.right() < mark.left() && mark.right() <= toolbar.right());
            assert!(review.left() >= toolbar.left() && review.right() <= toolbar.right());
            assert!(review.bottom() <= toolbar.bottom());
            assert!(progress.size.width > px(40.) && progress.right() < toolbar.left());
            assert!(overview.right() <= toolbar.left() && overview.bottom() <= progress.top());
            if width < 1100. {
                let overlay = cx.debug_bounds("inspector-overlay").unwrap();
                assert!(overlay.top() >= toolbar.bottom());
                assert_eq!(overlay.size.width, px(panel));
            } else {
                assert!(cx.debug_bounds("inspector-overlay").is_none());
                assert!(toolbar.right() <= px(width));
            }
        }
    }
}

#[gpui_kit::test]
fn filter_keys_use_live_files_and_right_never_steps_to_a_sibling(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    let second = cx.update(|w, c| {
        let mut source = opened("src/first.rs", "first");
        let other = opened("src/second.rs", "second");
        let second = other.snapshot.patch.files[0].id.clone();
        source
            .snapshot
            .patch
            .files
            .extend(other.snapshot.patch.files);
        app.update(c, |a, c| {
            a.install(source, vec![], c);
            a.browser.focus.focus(w, c);
        });
        w.render_frame(c);
        second
    });
    cx.simulate_keystrokes("home right right");
    cx.update(|w, c| {
        assert_eq!(app.read(c).browser.cursor, 1);
        w.click("search-files", c);
    });
    cx.simulate_input("src");
    for (key, cursor) in [("up", 2), ("down", 1)] {
        cx.simulate_keystrokes(key);
        cx.update(|w, c| {
            let a = app.read(c);
            assert!(a.browser.focus.is_focused(w));
            assert_eq!(a.browser.cursor, cursor);
            a.filter_input.read(c).focus_handle(c).focus(w, c);
        });
    }
    cx.simulate_input("/second.rsx");
    cx.simulate_keystrokes("enter");
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.browser.rows.is_empty());
        assert!(a.filter_input.read(c).focus_handle(c).is_focused(w));
    });
    cx.simulate_keystrokes("backspace enter");
    cx.update(|w, c| {
        let a = app.read(c);
        assert!(a.diff_focus.is_focused(w));
        assert_eq!(a.viewport.as_ref().unwrap().borrow().file, second);
    });
}

#[gpui_kit::test]
fn narrow_files_leave_room_for_source_and_keep_one_palette_opener(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(640.), px(560.)));
    cx.update(|w, c| {
        view.update(c, |a, c| {
            a.install(opened("example.rs", "value"), vec![], c);
            a.files_visible = true;
        });
        w.render_frame(c);
        assert_eq!(view.read(c).files_width, 213.);
        assert_eq!(super::scope::files_width(w), 213.);
        assert!(view.read(c).diff_pane_width(w) > px(400.));
        assert!(w.try_find("more").is_none());
        assert!(w.find("commands").bounds().left() > px(213.));
        assert!(w.find("theme").bounds().right() < px(213.));
        // The macOS window controls leave no room for Recent reviews at this width.
        assert_eq!(
            w.try_find("switch-review").is_some(),
            !cfg!(target_os = "macos")
        );
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        w.render_frame(c);
        assert_eq!(view.read(c).files_width, 282.);
        view.update(c, |a, c| a.command(Command::Files, w, c));
        w.render_frame(c);
        assert!(w.find("commands").bounds().left() > px(282.));
        w.click("commands", c);
        assert!(view.read(c).panel == Panel::Palette);
    });
}

#[gpui_kit::test]
fn find_keeps_typing_in_the_query_and_never_leaves_a_no_match_toast(cx: &mut TestAppContext) {
    cx.update(crate::commands::bind);
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(640.), px(560.)));
    cx.update(|w, c| {
        view.update(c, |a, c| {
            a.install(opened("example.rs", "value value"), vec![], c);
            a.command(Command::Find, w, c);
        });
        w.render_frame(c);
    });
    for id in ["prev-match", "next-match"] {
        assert_eq!(
            cx.debug_bounds(id).unwrap().size.width,
            crate::design::CONTROL_HEIGHT
        );
    }
    cx.simulate_input("val");
    cx.simulate_keystrokes("enter");
    cx.update(|w, c| {
        assert_eq!(view.read(c).search_index, 0);
        assert!(
            view.read(c)
                .find_input
                .read(c)
                .focus_handle(c)
                .is_focused(w)
        );
        w.click("prev-match", c);
        assert_eq!(view.read(c).search_index, 1);
        w.click("next-match", c);
        assert_eq!(view.read(c).search_index, 0);
    });
    cx.simulate_input("xyz");
    cx.simulate_keystrokes("enter");
    cx.update(|w, c| {
        let a = view.read(c);
        assert_eq!(a.find_input.read(c).value().as_ref(), "valxyz");
        assert!(a.search_hits.is_empty());
        assert!(!a.status.contains("no matches"));
        assert!(a.find_input.read(c).focus_handle(c).is_focused(w));
    });
}

#[gpui_kit::test]
fn docking_the_inspector_preserves_the_reader_frame(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1344.), px(840.)));
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.install(opened("file.rs", "text"), vec![], cx);
            app.showing_home = false;
        });
        for pinned in [true, false] {
            for inspector in [false, true] {
                view.update(cx, |app, cx| {
                    app.files_visible = pinned;
                    app.inspector_visible = inspector;
                    cx.notify();
                });
                window.render_frame(cx);
                let app = view.read(cx);
                let viewport = app.viewport.as_ref().unwrap().borrow();
                let pane = viewport.last.as_ref().unwrap().bounds;
                let edge = if pinned {
                    px(app.files_width)
                } else {
                    crate::design::SPACE_8
                };
                assert_eq!(pane.left(), edge + px(1.));
                assert_eq!(pane.size.width, app.diff_pane_width(window));
            }
        }
    });
}

#[gpui_kit::test]
fn both_reader_dividers_name_the_panel_and_explain_the_keys(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|_, cx| {
        view.update(cx, |app, cx| {
            for (left, label) in [(true, "File tree width"), (false, "Context panel width")] {
                let divider = app.panel_divider(left, cx);
                assert_eq!(divider.a11y_role(), Some(Role::Splitter));
                let mut node = accesskit::Node::new(Role::Splitter);
                divider.write_a11y_info(&mut node);
                assert_eq!(node.label(), Some(label));
                assert_eq!(
                    node.description(),
                    Some("Use Left and Right to resize the panel.")
                );
            }
        });
    });
}

fn selected_review(app: &mut Workbench, cx: &mut gpui_kit::Context<Workbench>) {
    let mut review = opened("src/demo.rs", "new");
    review
        .snapshot
        .patch
        .files
        .extend(opened("src/other.rs", "other").snapshot.patch.files);
    app.install(review, vec![], cx);
    app.showing_home = false;
    app.files_visible = true;
    app.inspector_visible = true;
    let mut viewport = app.viewport.as_ref().unwrap().borrow_mut();
    let point = SourcePoint {
        snapshot: viewport.snapshot.id.clone(),
        file: viewport.file.clone(),
        side: Side::Right,
        line: 1,
        byte_column: 0,
    };
    viewport.select_source_line(point);
    let selection = viewport.selection.as_ref().unwrap();
    assert_ne!(selection.start, selection.end);
}

// With no source gutter, both floating dividers can reach their independent limits.
fn rich_review(app: &mut Workbench, cx: &mut gpui_kit::Context<Workbench>) {
    app.install(opened("demo.md", "new"), vec![], cx);
    app.files_visible = true;
    app.inspector_visible = true;
    assert!(app.rich_active());
}

#[gpui_kit::test]
fn focused_dividers_follow_the_window_across_the_docking_boundary(cx: &mut TestAppContext) {
    check_dividers(cx, false);
}

#[gpui_kit::test]
fn focused_dividers_do_not_reserve_a_marker_lane_for_rich_text(cx: &mut TestAppContext) {
    check_dividers(cx, true);
}

fn check_dividers(cx: &mut TestAppContext, rich: bool) {
    let (view, cx) = rooted_workbench(cx);
    let reserve = |app: &Workbench, window: &mut gpui_kit::Window| {
        if rich {
            return 0.;
        }
        let v = app.viewport.as_ref().unwrap().borrow();
        let lane = v.minimum_lane_width(true, window);
        assert!(v.last.as_ref().unwrap().bounds.size.width >= px(lane));
        lane
    };
    for files in [true, false] {
        cx.simulate_resize(size(px(1360.), px(900.)));
        let focus = cx.update(|window, cx| {
            let focus = view.update(cx, |app, cx| {
                if rich {
                    rich_review(app, cx);
                } else {
                    selected_review(app, cx);
                }
                app.preferred_widths.files = 180.;
                app.preferred_widths.overview = 280.;
                let focus = if files {
                    &app.files_resize_focus
                } else {
                    &app.overview_resize_focus
                };
                focus.focus(window, cx);
                focus.clone()
            });
            window.render_frame(cx);
            focus
        });
        let grow = if files { "right" } else { "left" };
        for (width, height, limit) in [(1360., 900., 612.), (900., 620., 405.)] {
            cx.simulate_resize(size(px(width), px(height)));
            cx.update(|window, cx| {
                window.render_frame(cx);
                let lane = reserve(view.read(cx), window);
                let check = |app: &Workbench| {
                    let expected = if files {
                        (f32::min(limit, width - lane - 280.), 280.)
                    } else {
                        (180., f32::min(limit, width - lane - 180.))
                    };
                    assert_eq!((app.files_width, app.overview_width), expected);
                };
                if width == 900. {
                    check(view.read(cx));
                } else {
                    for _ in 0..28 {
                        window.press(grow, cx);
                    }
                }
                window.press(grow, cx);
                window.render_frame(cx);
                check(view.read(cx));
                assert!(focus.is_focused(window));
            });
            assert_eq!(
                cx.debug_bounds("inspector-overlay").is_some(),
                width == 900.
            );
        }
    }
    // The floating panels can both reach their individual limits only when
    // there is no source gutter between them.
    let files = cx.update(|window, cx| {
        view.update(cx, |app, cx| app.files_resize_focus.focus(window, cx));
        for _ in 0..16 {
            window.press("right", cx);
        }
        let app = view.read(cx);
        let lane = reserve(app, window);
        assert_eq!(
            (app.files_width, app.overview_width),
            (405_f32.min(900. - 405. - lane), 405.)
        );
        assert_eq!(app.preferred_widths.files, app.files_width);
        assert_eq!(app.preferred_widths.overview, 612.);
        app.files_width
    });
    cx.simulate_resize(size(px(1100.), px(620.)));
    cx.update(|window, cx| {
        window.render_frame(cx);
        let app = view.read(cx);
        assert_eq!(app.files_width, files);
        assert_eq!(app.files_width + app.overview_width, 1100. - 332.);
        assert!(app.files_resize_focus.is_focused(window));
    });
    assert!(cx.debug_bounds("inspector-overlay").is_none());
}

#[gpui_kit::test]
fn tab_reaches_both_dividers_and_arrows_only_resize_the_focused_panel(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    for (width, height) in [(1360., 900.), (900., 620.)] {
        cx.simulate_resize(size(px(width), px(height)));
        cx.update(|window, cx| {
            view.update(cx, |app, cx| {
                selected_review(app, cx);
                app.preferred_widths.files = 180.;
                app.preferred_widths.overview = 280.;
                app.diff_focus.focus(window, cx);
            });
            window.render_frame(cx);
            let navigation = |app: &Workbench| {
                let viewport = app.viewport.as_ref().unwrap().borrow();
                (
                    app.shown_kind(),
                    app.browser.cursor,
                    viewport.file.clone(),
                    viewport
                        .selection
                        .as_ref()
                        .map(|s| (s.start.clone(), s.end.clone())),
                )
            };
            let original = navigation(view.read(cx));
            for left in [true, false] {
                let app = view.read(cx);
                let focus = if left {
                    &app.files_resize_focus
                } else {
                    &app.overview_resize_focus
                }
                .clone();
                for _ in 0..32 {
                    window.press("tab", cx);
                    window.render_frame(cx);
                    if focus.is_focused(window) {
                        break;
                    }
                }
                assert!(
                    focus.is_focused(window),
                    "Tab missed divider: left={left}, width={width}"
                );
                let (grow, shrink) = if left {
                    ("right", "left")
                } else {
                    ("left", "right")
                };
                for key in [grow, shrink, shrink] {
                    window.press(key, cx);
                    window.render_frame(cx);
                    let app = view.read(cx);
                    let expected = match (left, key == grow) {
                        (true, true) => (196., 280.),
                        (false, true) => (180., 296.),
                        _ => (180., 280.),
                    };
                    assert_eq!((app.files_width, app.overview_width), expected);
                    assert!(focus.is_focused(window));
                    assert_eq!(navigation(app), original);
                }
            }
        });
    }
}

#[gpui_kit::test]
fn home_shows_no_message_from_the_review_it_left(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.status = "Loaded a.rs".into();
            app.command(Command::Home, window, cx);
            assert!(app.showing_home);
            assert_eq!(app.status, "");
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_welcome_message_stays_when_no_review_was_ever_open(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            let welcome = app.status.clone();
            assert!(!welcome.is_empty());
            app.command(Command::Home, window, cx);
            assert_eq!(app.status, welcome);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_command_that_cannot_run_stays_listed_and_says_why(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.command(Command::Palette, window, cx);
            let hits = app.palette_matches(cx);
            let enabled = app.palette_enabled(&hits);
            let commands = crate::commands::COMMANDS;
            let listed = hits.iter().map(|hit| commands[hit.index].0);
            let expected = commands
                .iter()
                .map(|entry| entry.0)
                .filter(|command| *command != Command::ShowArtifacts);
            assert!(listed.eq(expected));
            assert_eq!(enabled.len(), hits.len());
            let blocked = |app: &Workbench, command| app.command_blocked(command);
            assert_eq!(
                blocked(app, Command::NextFile),
                Some("Open a review first.")
            );
            assert_eq!(blocked(app, Command::Comment), Some("Open a review first."));
            assert_eq!(
                blocked(app, Command::OpenInEntire),
                Some("This review is not an Entire Change.")
            );
            assert_eq!(
                blocked(app, Command::OpenFindings),
                Some("Open a local Git comparison first.")
            );
            assert_eq!(blocked(app, Command::Home), None);
            assert_eq!(blocked(app, Command::Themes), None);
            assert!(
                enabled.iter().any(|on| !on),
                "some commands are listed but cannot run yet"
            );

            app.install(opened("a.rs", "new"), vec![], cx);
            assert_eq!(blocked(app, Command::NextFile), None);
            assert_eq!(blocked(app, Command::Comment), None);
            assert_eq!(
                blocked(app, Command::Export),
                Some("Select source text first.")
            );
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_palette_opens_empty_every_time(cx: &mut TestAppContext) {
    let (window, workbench) = offline_workbench(cx);
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.command(Command::Palette, window, cx);
            assert!(app.panel == Panel::Palette);
            let initial = app.palette_matches(cx);
            app.palette_input
                .update(cx, |input, cx| input.set_value("theme", window, cx));
            app.palette_index = 2;
            assert!(!app.palette_matches(cx).is_empty());
            app.set_panel(Panel::None);

            app.command(Command::Palette, window, cx);
            assert!(app.panel == Panel::Palette);
            assert_eq!(app.palette_input.read(cx).value().as_ref(), "");
            assert_eq!(app.palette_index, 0);
            assert_eq!(app.palette_matches(cx), initial);
        });
    })
    .unwrap();
}

#[gpui_kit::test]
fn local_review_keeps_its_summary_without_offering_to_send(cx: &mut TestAppContext) {
    let (app, visual) = rooted_workbench(cx);
    visual.simulate_resize(size(px(1344.), px(840.)));
    visual.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.install(opened("a.rs", "new"), vec![], cx);
            a.showing_home = false;
            a.command(Command::Preview, w, cx);
        });
        w.render_frame(cx);
    });
    visual.simulate_keystrokes("a b c");
    visual.update(|w, cx| {
        w.render_frame(cx);
        assert!(w.try_find("freeze").is_none());
        w.click("local-review-done", cx);
        let a = app.read(cx);
        assert!(a.panel == Panel::None);
        assert_eq!(a.active.as_ref().unwrap().view.review_summary, "abc");
    });
}

#[gpui_kit::test]
fn tab_leaves_the_review_summary_instead_of_indenting_it(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.install(opened("a.rs", "new"), vec![], cx);
            app.command(Command::Preview, window, cx);
        });
        window.draw(cx).clear(cx);
    });
    cx.simulate_keystrokes("a tab b shift-tab c");
    cx.update(|window, cx| {
        let app = app.read(cx);
        let summary = app.summary_input.read(cx);
        assert_eq!(summary.value().as_ref(), "ac");
        assert!(summary.focus_handle(cx).is_focused(window));
    });
}

#[gpui_kit::test]
fn signed_out_empty_inbox_ignores_briefing_shortcut(cx: &mut TestAppContext) {
    let (app, visual) = rooted_workbench(cx);
    for width in [900., 1344.] {
        visual.simulate_resize(size(px(width), px(840.)));
        visual.update(|w, cx| {
            app.update(cx, |a, cx| {
                a.showing_home = true;
                a.home.nav = crate::home::state::HomeNav::Inbox;
                a.home.health = vec![diffz_core::home::ProviderHealth {
                    tool: "gh".into(),
                    status: diffz_core::home::ToolStatus::Unauthenticated,
                    detail: String::new(),
                    fix_command: None,
                }];
                let pref = a.settings.home.show_briefing;
                a.toggle_home_briefing(w, cx);
                assert_eq!(pref, a.settings.home.show_briefing);
                assert!(!a.home.briefing_overlay_open);
            })
        });
    }
}

#[gpui_kit::test]
fn source_scrolls_beside_review_but_not_behind_sheet(cx: &mut TestAppContext) {
    let (app, visual) = rooted_workbench(cx);
    for width in [900., 1344.] {
        visual.simulate_resize(size(px(width), px(840.)));
        visual.update(|w, cx| {
            app.update(cx, |a, cx| {
                let mut review = opened("a.rs", "new");
                let patch = format!(
                    "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1,120 @@\n-old\n{}",
                    "+more\n".repeat(120)
                );
                review.snapshot = diffz_core::domain::Snapshot::new(
                    "a.rs".into(),
                    diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap(),
                    None,
                    vec![],
                );
                a.install(review, vec![], cx);
                a.showing_home = false;
                a.command(Command::Preview, w, cx);
            });
            w.render_frame(cx);
            w.render_frame(cx);
        });
        let line = |a: &Workbench| {
            a.viewport
                .as_ref()
                .unwrap()
                .borrow()
                .anchor
                .as_ref()
                .unwrap()
                .point
                .line
        };
        let before = visual.update(|_, cx| line(app.read(cx)));
        let position = gpui_kit::point(px(530.), px(350.));
        visual.simulate_mouse_move(position, None, Default::default());
        visual.simulate_event(gpui_kit::ScrollEvent {
            position,
            delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-280.))),
            ..Default::default()
        });
        visual.update(|w, cx| {
            w.render_frame(cx);
            let a = app.read(cx);
            assert!(a.panel == Panel::Preview);
            assert_eq!(line(a) > before, width > 1000.);
        });
    }
}

#[gpui_kit::test]
fn the_lens_overview_keeps_prose_rendered_until_a_lens_opens(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            rich_review(app, cx);
            app.show_lenses(window, cx);
            assert!(app.lenses.open && app.lenses.page.is_empty());
            assert!(app.rich_active());
            app.lenses.page = "moves";
            assert!(!app.rich_active());
            app.inspector_visible = false;
            assert!(app.rich_active());
        });
    });
}

#[gpui_kit::test]
fn a_panel_opens_without_an_older_message(cx: &mut TestAppContext) {
    let (view, cx) = rooted_workbench(cx);
    cx.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.status = "This file has no earlier hunk.".into();
            app.track_status(cx);
            app.command(Command::Palette, window, cx);
            app.track_status(cx);
            assert!(app.status.is_empty());
            app.status = "Enter a file path.".into();
            app.track_status(cx);
            assert_eq!(app.status, "Enter a file path.");
        });
    });
}

#[gpui_kit::test]
fn home_content_has_even_gaps_and_its_actions_sit_over_the_sidebar(cx: &mut TestAppContext) {
    let (app, cx) = rooted_workbench(cx);
    cx.simulate_resize(size(px(1200.), px(800.)));
    cx.update(|w, cx| {
        app.update(cx, |a, cx| {
            a.install(opened("a.rs", "new"), vec![], cx);
            a.showing_home = true;
            cx.notify();
        });
        w.render_frame(cx);
        let rail = crate::home::rail::RAIL_WIDTH;
        for id in ["home-rail-toggle", "open", "outbox", "themes", "theme"] {
            assert!(w.find(id).bounds().right() <= rail, "{id}");
        }
        assert!(w.find("home-return-reader").bounds().right() <= rail);
        assert!(w.find("home-refresh").bounds().left() > rail);
    });
    let content = cx.debug_bounds("home-workspace").unwrap();
    assert_eq!(content.top(), px(800.) - content.bottom());
    assert_eq!(content.top(), px(1200.) - content.right());

    // The sidebar can still come back once its bar is gone.
    cx.update(|w, cx| {
        w.click("home-rail-toggle", cx);
        w.render_frame(cx);
        assert!(!app.read(cx).home.rail_visible);
        assert!(w.try_find("home-return-reader").is_some() || cfg!(target_os = "macos"));
        w.click("home-rail-toggle", cx);
        w.render_frame(cx);
        assert!(app.read(cx).home.rail_visible);
    });
}
