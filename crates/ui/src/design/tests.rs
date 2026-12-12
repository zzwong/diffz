//! Behaviour of the shared blocks that needs a window: what assistive technology is told,
//! where Tab goes, what keys do and where an overlay opens.
use super::*;
use crate::theme::{Ground, Skin, Tone};
use core::prelude::v1::test;
use gpui_kit::component::IconName;
use gpui_kit::{Role, prelude::*, *};
use std::{cell::Cell, rc::Rc};

fn node_of(el: &impl Element) -> (Option<Role>, accesskit::Node) {
    let role = el.a11y_role();
    let mut node = accesskit::Node::new(role.unwrap_or(Role::Unknown));
    el.write_a11y_info(&mut node);
    (role, node)
}

fn assert_named(name: &str, el: &impl Element, role: Role) -> accesskit::Node {
    let (found, node) = node_of(el);
    assert_eq!(found, Some(role), "{name} role");
    assert!(
        node.label().is_some_and(|label| !label.is_empty()),
        "{name} has no label"
    );
    node
}

#[gpui_kit::test]
fn the_tooltip_card_is_a_tooltip_to_assistive_technology(_: &mut TestAppContext) {
    let card = tooltip_card("tip", "Toggle file tree · Ctrl+B", Skin::new(true));
    assert_eq!(node_of(&card).0, Some(Role::Tooltip));
}

#[gpui_kit::test]
fn review_titles_keep_the_full_name_and_dividers_explain_their_keys(cx: &mut TestAppContext) {
    let skin = Skin::new(true);
    cx.update(gpui_kit::init);
    let visual = cx.add_empty_window();
    for (text, content) in [
        ("review", ReviewTitle::Text("review")),
        ("old →", ReviewTitle::Text("old →")),
        ("a → b → c", ReviewTitle::Text("a → b → c")),
        (
            "projects/example · base…HEAD · a → b",
            ReviewTitle::Range {
                prefix: "projects/example · base…HEAD · ",
                from: "a",
                to: "b",
            },
        ),
        (
            "release · cd37c671e05b → 22ad80036470",
            ReviewTitle::Range {
                prefix: "release · ",
                from: "cd37c671e05b",
                to: "22ad80036470",
            },
        ),
    ] {
        let ink = skin.ink(crate::theme::Ink::Text, skin.ground(Ground::Surface));
        let title = review_title("title", content, ink).w(px(40.));
        assert_eq!(
            assert_named("title", &title, Role::Heading).label(),
            Some(text)
        );
        visual.draw(point(px(0.), px(0.)), size(px(40.), BAR_HEIGHT), |_, _| {
            title
        });
    }
    cx.update(|cx| {
        let splitter = panel_splitter("files", "File tree width", &cx.focus_handle(), skin, true);
        let node = assert_named("divider", &splitter, Role::Splitter);
        assert_eq!(node.label(), Some("File tree width"));
        assert_eq!(
            node.description(),
            Some("Use Left and Right to resize the panel.")
        );
    });
}

#[gpui_kit::test]
fn every_block_tells_assistive_technology_its_role_and_name(_: &mut TestAppContext) {
    let skin = Skin::new(true);
    let on = Ground::Raised;
    let title = "greeting · main…shorter · f07109fd1b3c → 1d968710fb72";
    let heading = description_title(
        "greeting · main…shorter",
        Some("f07109fd1b3c → 1d968710fb72"),
        skin,
        on,
    );
    assert_eq!(
        assert_named("review title", &heading, Role::Heading).label(),
        Some(title)
    );
    let cell = summary_cell("summary", "Comments", 12, skin, on, |_, _, _| {});
    assert_eq!(
        assert_named("summary cell", &cell, Role::Button).label(),
        Some("Comments: 12")
    );
    let button = button("b", "Publish", skin).disabled("Sign in first.");
    let node = assert_named("button", &button.control(false), Role::Button);
    assert!(node.is_disabled(), "a disabled button says so");
    assert_eq!(node.description(), Some("Sign in first."));
    let icon = icon_button("i", IconName::Search, "Find in diff", skin);
    assert_eq!(
        assert_named("icon button", &icon.control(false), Role::Button).label(),
        Some("Find in diff")
    );
    assert_eq!(
        assert_named("copied", &button.control(true), Role::Button).label(),
        Some("Copied")
    );
    let set = segmented("s", "Filter", skin)
        .segments([Segment::new("All"), Segment::new("Open").count(3)])
        .chosen(1);
    assert_named("segmented", &set.track(), Role::RadioGroup);
    let chosen = assert_named("segment", &set.segment_element(1, false), Role::RadioButton);
    assert_eq!(chosen.label(), Some("Open, 3"));
    assert_eq!(chosen.toggled(), Some(accesskit::Toggled::True));
    let switch = toggle("t", "Soft wrap", true, skin);
    assert_eq!(
        assert_named("toggle", &switch.control(), Role::Switch).toggled(),
        Some(accesskit::Toggled::True)
    );
    assert_named(
        "key hints",
        &key_hints("k", &[("Esc", "Close")], "Open", skin, on),
        Role::Group,
    );
    let pressable = key_hint("kh", "Esc", "Close", skin)
        .on(on)
        .on_click(|_, _, _| {});
    let node = assert_named("key hint button", &pressable.control(), Role::Button);
    assert_eq!(node.label(), Some("Close (Esc)"));
    assert_named(
        "key hint label",
        &key_hint("kl", "n", "Next hunk", skin).on(on).control(),
        Role::Label,
    );
    assert_named(
        "chip",
        &chip("c", "Entire", Some(Tone::Accent), skin, on),
        Role::Label,
    );
    for status in Status::ALL {
        assert_named(
            "status mark",
            &status_mark("m", status, skin, on),
            Role::Image,
        );
    }
    let selector = title_selector("ts", "Comments", skin).open(true);
    let node = assert_named("title selector", &selector.control(), Role::Button);
    assert_eq!(node.label(), Some("Comments"));
    assert_eq!(node.is_expanded(), Some(true), "it says its menu is open");
    let open = disclosure("d", "Checks", true, skin);
    assert_eq!(
        assert_named("disclosure", &open.header(), Role::Button).is_expanded(),
        Some(true)
    );
    for expanded in [false, true] {
        let thread = disclosure("discussion", "Resolved · Limits", expanded, skin)
            .panel_item()
            .count(2);
        let node = assert_named("resolved discussion", &thread.header(), Role::Button);
        assert_eq!(node.label(), Some("Resolved · Limits, 2"));
        assert_eq!(node.is_expanded(), Some(expanded));
    }
    let mut row = list_row("r", "Open source", skin).disabled("Sign in first.");
    let node = assert_named("list row", &row.main(), Role::ListItem);
    assert_eq!(node.description(), Some("Sign in first."));
    let mut in_use = list_row("k", "Built-in dark", skin).checked(true);
    assert_eq!(
        assert_named("checked row", &in_use.main(), Role::ListItem).label(),
        Some("Built-in dark, in use")
    );
    assert_named(
        "section label",
        &section_label("l", "Recent", skin, on),
        Role::Heading,
    );
    assert_named(
        "section heading",
        &section_heading("h", "Comments", skin).heading(),
        Role::Heading,
    );
    assert_named("card", &card("c", "Launch", skin).frame(), Role::Group);
    assert_named("text pane", &text_pane("tp", "Preview", skin), Role::Group);
    assert_named(
        "row",
        &super::row("w", "Version", skin).frame(),
        Role::Group,
    );
    assert_named(
        "panel header",
        &panel_header("p", "Review", skin).heading(),
        Role::Heading,
    );
    assert_named(
        "modal",
        &modal("o", "Commands", Modal::Picker, skin).card(),
        Role::Dialog,
    );
    let anchor = AnchorSlot::new();
    assert_named("menu", &menu("u", "More", &anchor, skin).card(), Role::Menu);
    for tone in NoticeTone::ALL {
        let role = match tone {
            NoticeTone::Warning | NoticeTone::Danger => Role::Alert,
            _ => Role::Status,
        };
        assert_named("notice", &notice("n", tone, "Saved.", skin).frame(), role);
    }
    assert_named(
        "empty",
        &empty("e", "No comments yet.", skin, on),
        Role::Status,
    );
    assert_named(
        "loading",
        &loading("l", "Syncing inbox…", skin, on),
        Role::Status,
    );
}

/// Opens the view `build` makes inside the window root the app uses, which binds Tab and
/// keeps it inside a focus trap.
fn rooted<V: Render>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Context<V>) -> V + 'static,
) -> (Entity<V>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let view = Rc::new(std::cell::RefCell::new(None));
    let slot = view.clone();
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let content = cx.new(build);
        *slot.borrow_mut() = Some(content.clone());
        gpui_kit::base::Root::new(content, window, cx)
    });
    let view = view.borrow_mut().take().expect("the root built the view");
    (view, cx)
}

#[derive(Default)]
struct DescriptionProse {
    control: bool,
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Render for DescriptionProse {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        use diffz_core::review_details::description::{Block, Passage, blocks};
        let mut snapshot = crate::media::tests::hosted(&["demo.png"]);
        snapshot.overview.description = Some("Before\n\n<img width='320' height='200' src='https://example.org/demo'>\n\nBetween\n\n![alt](https://example.org/b)\n\nAfter\n\n|A|\n|---|\n|![cell](https://example.org/img)|\n\n`![code](x)` and ![inline](https://example.org/a)\n\n<!-- ![hidden](x) -->\n\n```\n![fence](y)\n```".into());
        snapshot.overview.description.as_mut().unwrap().push_str("\n\nhttps://user-images.githubusercontent.com/42/demo.mp4\n\nSee ![inline](test://example).\n\nhttps://github.com/user-attachments/assets/opaque");
        let body = snapshot.overview.description.as_mut().unwrap();
        body.push_str("\n\nIntro\nhttps://user-images.githubusercontent.com/42/a.mp4\n[Ticket]: https://example.org/issue/55\nRead ![Slide][Ticket].\n\nFinal **notes**.\n\n");
        body.push_str(
            &"https://github.com/user-attachments/assets/a.mp4\nA **note**.\n\n".repeat(1000),
        );
        let mut parts = blocks(&std::sync::Arc::new(snapshot));
        assert_eq!(parts.len(), 5);
        let Some(Block::WithVideos(sections)) = parts.last() else {
            panic!()
        };
        assert!(sections.iter().any(|s| matches!(s, Passage::Text(t) if t.contains("![Slide][Ticket]") && t.contains("Final **notes**."))));
        assert!(
            matches!(sections.last(), Some(Passage::Text(t)) if t.matches("Video unavailable").count() == 970)
        );
        if self.control {
            parts.push(Block::Text("![control](test://example)".into()));
        }
        let mut view = div().flex().flex_col().w_full();
        let passages = parts.into_iter().flat_map(|part| match part {
            Block::Text(t) => vec![Passage::Text(t)],
            Block::WithVideos(parts) => parts,
            Block::Image(_) => vec![],
        });
        for (i, part) in passages.enumerate() {
            if let Passage::Text(text) = part {
                let hits = self.calls.clone();
                view = view.child(
                    description_text(i, text.into(), Skin::new(true)).image_source(move |_| {
                        hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        ImageSource::Custom(std::sync::Arc::new(|_, _| None))
                    }),
                );
            }
        }
        view
    }
}

#[gpui_kit::test]
fn description_prose_bypasses_kit_resolution_with_raw_positive_control(cx: &mut TestAppContext) {
    let (view, cx) = rooted(cx, |_| DescriptionProse::default());
    for control in [false, true] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.control = control;
                cx.notify();
            });
            w.draw(cx).clear(cx);
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            w.draw(cx).clear(cx);
            let calls = view
                .read(cx)
                .calls
                .load(std::sync::atomic::Ordering::SeqCst);
            eprintln!("Raw positive control: {control}; resolver calls: {calls}");
            assert_eq!(calls > 0, control);
        });
    }
}

/// Renders a few controls with known focus handles.
struct TabHarness {
    root: FocusHandle,
    handles: Vec<FocusHandle>,
    picked: Rc<Cell<usize>>,
}

impl Render for TabHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let skin = Skin::new(true);
        let h = &self.handles;
        let picked = self.picked.clone();
        div()
            .track_focus(&self.root)
            .flex()
            .flex_col()
            .child(button("a", "First", skin).focus_handle(&h[0]))
            .child(
                button("b", "Off", skin)
                    .disabled("Not now.")
                    .focus_handle(&h[1]),
            )
            .child(
                list_row("r", "Row", skin)
                    .on_click(|_, _, _| {})
                    .focus_handle(&h[2])
                    .accessory(button("c", "Copy", skin).focus_handle(&h[3])),
            )
            .child(
                list_row("arrow", "Driven by arrows", skin)
                    .on_click(|_, _, _| {})
                    .arrow_driven()
                    .focus_handle(&h[6]),
            )
            .child(
                toggle("t", "Wrap", true, skin)
                    .on_toggle(|_, _, _| {})
                    .focus_handle(&h[4]),
            )
            .child(toggle("u", "Shown only", false, skin))
            .child(
                segmented("s", "Filter", skin)
                    .segments([
                        Segment::new("All"),
                        Segment::new("Open"),
                        Segment::new("Done"),
                    ])
                    .chosen(picked.get())
                    .focus_handle(&h[5])
                    .on_pick(move |ix, _, _| picked.set(ix)),
            )
    }
}

fn tab_harness(cx: &mut TestAppContext) -> (Entity<TabHarness>, &mut VisualTestContext) {
    rooted(cx, |cx| TabHarness {
        root: cx.focus_handle(),
        handles: (0..7).map(|_| cx.focus_handle()).collect(),
        picked: Rc::new(Cell::new(0)),
    })
}

fn focused_index(view: &Entity<TabHarness>, cx: &mut VisualTestContext) -> Option<usize> {
    cx.update(|window, cx| {
        view.read(cx)
            .handles
            .iter()
            .position(|handle| handle.is_focused(window))
    })
}

#[gpui_kit::test]
fn tab_reaches_live_controls_and_the_accessory_and_skips_the_rest(cx: &mut TestAppContext) {
    let (view, cx) = tab_harness(cx);
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        view.read(cx).root.clone().focus(window, cx);
    });
    let mut order = Vec::new();
    for _ in 0..5 {
        cx.simulate_keystrokes("tab");
        order.push(focused_index(&view, cx));
    }
    // The disabled button, the row the arrow keys drive and the switch with no handler are
    // skipped.
    assert_eq!(order, [Some(0), Some(2), Some(3), Some(4), Some(5)]);
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(focused_index(&view, cx), Some(4));
}

#[gpui_kit::test]
fn arrow_keys_change_a_segmented_choice(cx: &mut TestAppContext) {
    let (view, cx) = tab_harness(cx);
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        view.read(cx).handles[5].clone().focus(window, cx);
    });
    let picked = cx.update(|_, cx| view.read(cx).picked.clone());
    cx.simulate_keystrokes("right");
    assert_eq!(picked.get(), 1);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("right");
    assert_eq!(picked.get(), 2);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("right");
    assert_eq!(picked.get(), 0, "the choice wraps");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("left");
    assert_eq!(picked.get(), 2);
}

struct SwitchHarness {
    handle: FocusHandle,
    flipped: Rc<Cell<Option<bool>>>,
}

impl Render for SwitchHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let flipped = self.flipped.clone();
        row("saved", "Saved repos", Skin::new(true)).control(
            toggle("saved-switch", "Saved repos", true, Skin::new(true))
                .hide_label()
                .focus_handle(&self.handle)
                .on_toggle(move |on, _, _| flipped.set(Some(on))),
        )
    }
}

#[gpui_kit::test]
fn space_flips_a_focused_switch_and_enter_does_too(cx: &mut TestAppContext) {
    let (view, cx) = rooted(cx, |cx| SwitchHarness {
        handle: cx.focus_handle(),
        flipped: Rc::new(Cell::new(None)),
    });
    let flipped = cx.update(|_, cx| view.read(cx).flipped.clone());
    // GPUI turns Enter and Space into a click only for an element that was painted focused.
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        view.read(cx).handle.clone().focus(window, cx);
        window.draw(cx).clear(cx);
    });
    // A click comes on the key's release, so the harness sends both halves.
    let press = |cx: &mut VisualTestContext, key: &'static str| {
        cx.simulate_keystrokes(key);
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse(key).expect("a key"),
        });
    };
    press(cx, "space");
    assert_eq!(flipped.get(), Some(false), "an on switch turns off");
    flipped.set(None);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    press(cx, "enter");
    assert_eq!(flipped.get(), Some(false));
}

struct ModalHarness {
    opener: FocusHandle,
    card: FocusHandle,
    inside: [FocusHandle; 2],
    outside: FocusHandle,
    open: Rc<Cell<bool>>,
}

impl Render for ModalHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let skin = Skin::new(false);
        let open = self.open.clone();
        div()
            .size_full()
            .relative()
            .child(button("opener", "Open", skin).focus_handle(&self.opener))
            .child(button("outside", "Elsewhere", skin).focus_handle(&self.outside))
            .when(self.open.get(), |d| {
                d.child(
                    modal("m", "Commands", Modal::Picker, skin)
                        .focus(&self.card)
                        .return_focus(Some(self.opener.clone()))
                        .on_dismiss(move |_, _| open.set(false))
                        .child(button("one", "One", skin).focus_handle(&self.inside[0]))
                        .child(button("two", "Two", skin).focus_handle(&self.inside[1])),
                )
            })
    }
}

#[gpui_kit::test]
fn a_modal_keeps_tab_inside_closes_on_escape_and_gives_focus_back(cx: &mut TestAppContext) {
    let (view, cx) = rooted(cx, |cx| ModalHarness {
        opener: cx.focus_handle(),
        card: cx.focus_handle(),
        inside: [cx.focus_handle(), cx.focus_handle()],
        outside: cx.focus_handle(),
        open: Rc::new(Cell::new(false)),
    });
    let at = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            let v = view.read(cx);
            [&v.inside[0], &v.inside[1], &v.outside, &v.opener]
                .iter()
                .position(|h| h.is_focused(window))
        })
    };
    cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        let (opener, card) = view.read_with(cx, |v, _| {
            v.open.set(true);
            (v.opener.clone(), v.card.clone())
        });
        opener.focus(window, cx);
        card.focus(window, cx);
        window.draw(cx).clear(cx);
    });
    let mut seen = Vec::new();
    for _ in 0..6 {
        cx.simulate_keystrokes("tab");
        seen.push(at(cx));
    }
    // The header's Close button is the first stop; it is not one of the harness's handles.
    assert_eq!(seen, [None, Some(0), Some(1), None, Some(0), Some(1)]);
    cx.simulate_keystrokes("shift-tab");
    assert_eq!(at(cx), Some(0));
    cx.simulate_keystrokes("shift-tab shift-tab");
    assert_eq!(at(cx), Some(1), "Shift-Tab wraps backwards too");
    cx.simulate_keystrokes("escape");
    assert!(!view.read_with(cx, |v, _| v.open.get()), "Esc closes it");
    assert_eq!(at(cx), Some(3), "focus goes back to the opener");
}

struct EdgeHarness {
    anchor: AnchorSlot,
    card: AnchorSlot,
    open: bool,
}

impl Render for EdgeHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let skin = Skin::new(true);
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .absolute()
                    .right(px(2.))
                    .bottom(px(2.))
                    .child(button("edge", "More", skin))
                    .child(self.anchor.probe()),
            )
            .when(self.open, |d| {
                d.child(
                    menu("menu", "More", &self.anchor, skin).child(
                        div()
                            .relative()
                            .w(px(300.))
                            .h(px(240.))
                            .child(self.card.probe()),
                    ),
                )
            })
    }
}

#[gpui_kit::test]
fn an_anchored_overlay_near_the_corner_stays_inside_the_window(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, _| EdgeHarness {
        anchor: AnchorSlot::new(),
        card: AnchorSlot::new(),
        open: false,
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    view.update(cx, |v, _| v.open = true);
    for _ in 0..3 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    let anchor = view
        .read_with(cx, |v, _| v.anchor.bounds())
        .expect("anchor drawn");
    let card = view
        .read_with(cx, |v, _| v.card.bounds())
        .expect("menu drawn");
    let window = Bounds::new(point(px(0.), px(0.)), size(px(900.), px(620.)));
    assert!(
        anchor.bottom_right().x > px(880.),
        "the anchor is at the corner: {anchor:?}"
    );
    assert!(
        window.contains(&card.origin)
            && window.contains(&(card.bottom_right() - point(px(1.), px(1.)))),
        "{card:?} leaves the window"
    );
    assert!(
        card.bottom() <= anchor.top(),
        "it opens above an anchor with no room below"
    );
}

struct MenuHarness {
    anchor: AnchorSlot,
    trigger: FocusHandle,
    card: FocusHandle,
    rows: [FocusHandle; 2],
    open: Rc<Cell<bool>>,
}

impl Render for MenuHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let skin = Skin::new(true);
        let open = self.open.clone();
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .relative()
                    .child(button("more", "More", skin).focus_handle(&self.trigger))
                    .child(self.anchor.probe()),
            )
            .when(self.open.get(), |d| {
                d.child(
                    menu("menu", "More", &self.anchor, skin)
                        .focus(&self.card)
                        .return_focus(Some(self.trigger.clone()))
                        .on_dismiss(move |_, _| open.set(false))
                        .child(
                            menu_row(list_row("copy", "Copy Path", skin))
                                .on_click(|_, _, _| {})
                                .focus_handle(&self.rows[0]),
                        )
                        .child(
                            menu_row(list_row("publish", "Publish Review", skin))
                                .disabled("Sign in first."),
                        )
                        .child(
                            menu_row(list_row("open", "Open in Browser", skin))
                                .on_click(|_, _, _| {})
                                .focus_handle(&self.rows[1]),
                        ),
                )
            })
    }
}

#[gpui_kit::test]
fn up_and_down_walk_a_menu_skipping_disabled_rows(cx: &mut TestAppContext) {
    let (view, cx) = rooted(cx, |cx| MenuHarness {
        anchor: AnchorSlot::new(),
        trigger: cx.focus_handle(),
        card: cx.focus_handle(),
        rows: [cx.focus_handle(), cx.focus_handle()],
        open: Rc::new(Cell::new(false)),
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, cx| {
        let card = view.read_with(cx, |v, _| {
            v.open.set(true);
            v.card.clone()
        });
        card.focus(window, cx);
    });
    for _ in 0..3 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    let at = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| view.read(cx).rows.iter().position(|h| h.is_focused(window)))
    };
    let mut seen = Vec::new();
    for key in ["down", "down", "down", "up", "tab"] {
        cx.simulate_keystrokes(key);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        seen.push(at(cx));
    }
    assert_eq!(seen, [Some(0), Some(1), Some(0), Some(1), Some(0)]);
    cx.simulate_keystrokes("escape");
    assert!(!view.read_with(cx, |v, _| v.open.get()), "Esc closes it");
    assert!(cx.update(|window, cx| view.read(cx).trigger.is_focused(window)));
}

struct SelectorHarness {
    anchor: AnchorSlot,
    card: AnchorSlot,
    selector: FocusHandle,
    left: f32,
    open: Rc<Cell<bool>>,
}

impl Render for SelectorHarness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let skin = Skin::new(false);
        let (open, toggle, dismiss) = (self.open.clone(), self.open.clone(), self.open.clone());
        div()
            .size_full()
            .relative()
            .child(
                div().absolute().left(px(self.left)).w(px(280.)).child(
                    panel_header("header", "Annotations", skin)
                        .selector(
                            title_selector("selector", "Annotations", skin)
                                .open(open.get())
                                .anchor(&self.anchor)
                                .focus_handle(&self.selector)
                                .on_click(move |_, _, _| toggle.set(!toggle.get())),
                        )
                        .on_close(|_, _| {}),
                ),
            )
            .when(open.get(), |d| {
                d.child(
                    menu("menu", "Show in this panel", &self.anchor, skin)
                        .return_focus(Some(self.selector.clone()))
                        .on_dismiss(move |_, _| dismiss.set(false))
                        .child(
                            div()
                                .relative()
                                .w(px(240.))
                                .h(px(160.))
                                .child(self.card.probe()),
                        ),
                )
            })
    }
}

fn selector_harness(
    cx: &mut TestAppContext,
    left: f32,
) -> (Entity<SelectorHarness>, &mut VisualTestContext) {
    let (view, cx) = rooted(cx, move |cx| SelectorHarness {
        anchor: AnchorSlot::new(),
        card: AnchorSlot::new(),
        selector: cx.focus_handle(),
        left,
        open: Rc::new(Cell::new(false)),
    });
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    (view, cx)
}

#[gpui_kit::test]
fn the_title_selector_opens_on_enter_and_on_space(cx: &mut TestAppContext) {
    let (view, cx) = selector_harness(cx, 0.);
    cx.update(|window, cx| {
        view.read(cx).selector.clone().focus(window, cx);
        window.draw(cx).clear(cx);
    });
    for key in ["enter", "space"] {
        // Keyboard activation clicks on the key's release, so both halves are sent.
        let keystroke = Keystroke::parse(key).unwrap();
        cx.update(|window, cx| {
            window.dispatch_event(
                KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                }
                .to_platform_input(),
                cx,
            );
            window.dispatch_event(KeyUpEvent { keystroke }.to_platform_input(), cx);
        });
        assert!(view.read_with(cx, |v, _| v.open.get()), "{key} opens it");
        view.read_with(cx, |v, _| v.open.set(false));
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

#[gpui_kit::test]
fn the_menu_of_a_selector_in_a_narrow_panel_at_the_window_edge_stays_inside(
    cx: &mut TestAppContext,
) {
    // A 280 px panel flush with the right edge of a 900 px window.
    let (view, cx) = selector_harness(cx, 620.);
    view.read_with(cx, |v, _| v.open.set(true));
    for _ in 0..3 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    let anchor = view
        .read_with(cx, |v, _| v.anchor.bounds())
        .expect("the selector reported where it is");
    let card = view
        .read_with(cx, |v, _| v.card.bounds())
        .expect("the menu drew");
    let window = Bounds::new(point(px(0.), px(0.)), size(px(900.), px(620.)));
    assert!(
        window.contains(&card.origin)
            && window.contains(&(card.bottom_right() - point(px(1.), px(1.)))),
        "{card:?} leaves the window"
    );
    assert!(card.top() >= anchor.bottom(), "it opens below the selector");
}

#[test]
fn a_menu_under_a_sheet_toolbar_fits_inside_the_sheet() {
    // A toolbar's bottom edge 152 px down leaves the sheet's height less its top and the
    // gaps around the menu.
    let room = menu_room_in_sheet(px(152.), None);
    assert_eq!(f32::from(room), 72. + 360. - 152. - 4. - 8.);
    assert!(
        MODAL_TOP + SHEET_WITH_MENU_HEIGHT >= px(152.) + ANCHORED_GAP + room,
        "the menu ends inside the sheet"
    );
    // An anchor near the sheet's bottom edge still gets a menu worth scrolling in.
    assert_eq!(menu_room_in_sheet(px(430.), None), MENU_MIN_ROOM);
    // A sheet taller than the least height, with notes above its composer, lends the menu the
    // extra room; a sheet last drawn shorter than the least does not shrink it.
    let tall = Bounds::new(point(px(100.), MODAL_TOP), size(px(680.), px(520.)));
    assert_eq!(
        f32::from(menu_room_in_sheet(px(225.), Some(tall))),
        72. + 520. - 225. - 4. - 8.
    );
    let short = Bounds::new(point(px(100.), MODAL_TOP), size(px(680.), px(232.)));
    assert_eq!(
        menu_room_in_sheet(px(152.), Some(short)),
        menu_room_in_sheet(px(152.), None)
    );
}
