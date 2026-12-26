//! One entry of the Comments view: a draft, a review thread, a conversation comment or an
//! Entire finding or discussion. They share a card so the author, the time, the place and
//! the body sit in the same spots whatever they came from. A list row holds one title line and
//! one detail line, which is too little for an author, a rendered body and two actions, so
//! these stay cards while every other kind of list is a card of rows.
use crate::design::{
    ClickHandler, RADIUS_LG, Role, SPACE_2, SPACE_4, SPACE_8, SPACE_12, Shown, TypeStyle as _,
    chip,
    controls::{focus_ring, tab_stop, with_ring},
    markdown,
};
use crate::theme::{Ground, Ink, Skin, Tone};
use gpui_kit::{Role as A11yRole, prelude::*, *};

/// How far the code font advances per character at the caption size, rounded up from the
/// widest face in use (Menlo and DejaVu Sans Mono advance about 6.6 px) so a path is cut
/// early rather than clipped.
const MONO_ADVANCE: f32 = 6.8;
/// The vertical scroll bar's lane, which the panel keeps clear whether or not it shows.
const SCROLLBAR_LANE: f32 = 6.;
/// The card's 1 px border on each side.
const CARD_BORDER: f32 = 2.;

/// What text never reaches into: the panel's padding and the card's, each on both sides, the
/// card's border and the scroll bar's lane.
fn panel_inset() -> f32 {
    f32::from(SPACE_12) * 4. + CARD_BORDER + SCROLLBAR_LANE
}

/// How many characters of a path one line of the panel holds.
pub(super) fn path_budget(panel_width: f32) -> usize {
    (((panel_width - panel_inset()) / MONO_ADVANCE).floor() as usize).max(12)
}

/// `path` followed by `suffix`, in at most `budget` characters when the file name allows.
/// Leading directories go first, so the file name is always whole: `…/review_panels/item.rs`.
pub(super) fn path_tail(path: &str, suffix: &str, budget: usize) -> String {
    let fits = |text: &str| text.chars().count() + suffix.chars().count() <= budget;
    if fits(path) {
        return format!("{path}{suffix}");
    }
    let Some(at) = path.rfind('/') else {
        return format!("{path}{suffix}");
    };
    let (dirs, name) = path.split_at(at + 1);
    let components: Vec<&str> = dirs.split('/').filter(|c| !c.is_empty()).collect();
    let mut kept = String::new();
    for component in components.iter().rev() {
        let candidate = format!("{component}/{kept}");
        if !fits(&format!("…/{candidate}{name}")) {
            break;
        }
        kept = candidate;
    }
    format!("…/{kept}{name}{suffix}")
}

/// The first `max` characters of `text` with whitespace collapsed to single spaces, ending
/// in an ellipsis when something was cut.
pub(crate) fn preview(text: &str, max: usize) -> String {
    let mut flat = text
        .split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1);
    let mut out: String = flat.by_ref().take(max).collect();
    if flat.next().is_some() {
        out.push('…');
    }
    out
}

/// What a card's text is.
pub(super) enum Body {
    Markdown {
        id: ElementId,
        source: String,
        selectable: bool,
    },
    /// A plain sentence in the body role.
    Plain(String),
}

pub(super) struct Item {
    pub id: ElementId,
    /// What assistive technology calls the pressable part.
    pub label: SharedString,
    pub author: SharedString,
    pub time: Option<String>,
    /// Chips after the author: where it came from, then what state it is in.
    pub chips: Vec<(SharedString, Option<Tone>)>,
    /// A path with the text that follows it, such as the line.
    pub place: Option<(String, String)>,
    pub excerpt: Option<crate::design::CodeExcerpt>,
    pub body: Option<Body>,
    /// Grey lines under the body.
    pub notes: Vec<String>,
    /// The item the panel is showing: the accent tint.
    pub selected: bool,
    pub focus_key: Option<ElementId>,
    pub press: Option<ClickHandler>,
    pub navigation: bool,
    pub footer: Vec<(crate::design::Button, ClickHandler)>,
}

impl Item {
    pub(super) fn new(id: impl Into<ElementId>, author: impl Into<SharedString>) -> Self {
        let author = author.into();
        Self {
            id: id.into(),
            label: author.clone(),
            author,
            time: None,
            chips: Vec::new(),
            place: None,
            excerpt: None,
            body: None,
            notes: Vec::new(),
            selected: false,
            focus_key: None,
            press: None,
            navigation: false,
            footer: Vec::new(),
        }
    }
}

pub(super) fn item(item: Item, skin: Skin, budget: usize, list: &super::PanelList) -> AnyElement {
    let on = Ground::Raised;
    let resting = if item.selected {
        skin.tint(Tone::Accent, on)
    } else {
        skin.ground(on)
    };
    let hover = if item.selected {
        skin.tint_hover(Tone::Accent, on)
    } else {
        skin.control_hover(on)
    };
    let text = skin.ink(Ink::Text, hover);
    let muted = skin.ink(Ink::Muted, hover);
    let pressable = item.press.is_some();
    let id = item.id.clone();
    let chip_id = |i: usize| {
        ElementId::NamedChild(std::sync::Arc::new(id.clone()), format!("chip-{i}").into())
    };

    let mut head = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(SPACE_8)
        .gap_y(SPACE_2)
        .child(
            div()
                .min_w_0()
                .ty(Role::Heading)
                .text_color(text)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(item.author.clone()),
        )
        .children(
            item.chips
                .iter()
                .enumerate()
                .map(|(i, (label, tone))| chip(chip_id(i), label.clone(), *tone, skin, on)),
        );
    if let Some(time) = item.time.clone() {
        head = head.child(
            div()
                .ml_auto()
                .flex_shrink_0()
                .ty(Role::Caption)
                .text_color(muted)
                .child(time),
        );
    }

    let mut main = div()
        .id(ElementId::NamedChild(
            std::sync::Arc::new(id.clone()),
            "content".into(),
        ))
        .role(if pressable {
            A11yRole::Button
        } else {
            A11yRole::Group
        })
        .aria_label(item.label.clone())
        .flex()
        .flex_col()
        .gap(SPACE_4)
        .px(SPACE_12)
        .py(SPACE_8)
        .rounded(RADIUS_LG)
        .bg(resting)
        .child(head);
    if let Some((path, suffix)) = &item.place {
        main = main.child(
            div()
                .ty(Role::Caption)
                .mono()
                .text_color(muted)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(path_tail(path, suffix, budget)),
        );
    }
    main = main.children(item.excerpt);
    match item.body {
        Some(Body::Markdown {
            id,
            source,
            selectable,
        }) => {
            main = main.child(markdown(id, source, skin, on).selectable(selectable && !pressable));
        }
        Some(Body::Plain(text_body)) => {
            main = main.child(
                div()
                    .ty(Role::Body)
                    .text_color(text)
                    .whitespace_normal()
                    .child(text_body),
            );
        }
        None => {}
    }
    for note in item.notes {
        main = main.child(
            div()
                .ty(Role::Caption)
                .text_color(muted)
                .whitespace_normal()
                .child(note),
        );
    }
    let main = if let Some(press) = item.press {
        main = main.cursor_pointer().hover(move |s| s.bg(hover));
        // With a footer under it, the ring follows only the top corners so it does not read as
        // a second card inside this one.
        if !item.footer.is_empty() {
            main = main.rounded_b_none();
        }
        main = with_ring(main, focus_ring(skin, on), Shown::Live);
        let row = list
            .page_item(item.id, item.focus_key, move |handle| {
                let opener = handle.clone();
                tab_stop(main, Some(handle))
                    .on_click(move |event, window, cx| {
                        opener.focus(window, cx);
                        press(event, window, cx);
                    })
                    .test_support()
                    .into_any_element()
            })
            .expanded(item.selected);
        if item.navigation {
            row.navigation()
        } else {
            row
        }
        .into_any_element()
    } else {
        main.into_any_element()
    };
    let frame = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .rounded(RADIUS_LG)
        .border_1()
        .border_color(if item.selected {
            skin.tint_border(Tone::Accent, on)
        } else {
            skin.border
        })
        .bg(resting)
        .child(main);
    if item.footer.is_empty() {
        return frame.into_any_element();
    }
    frame
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap(SPACE_4)
                .px(SPACE_8)
                .pb(SPACE_8)
                .children(
                    item.footer
                        .into_iter()
                        .enumerate()
                        .map(|(i, (button, press))| {
                            let action = ElementId::NamedChild(
                                std::sync::Arc::new(id.clone()),
                                format!("action-{i}").into(),
                            );
                            list.action(action, button, press)
                        }),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_path_that_fits_is_left_alone() {
        assert_eq!(path_tail("src/a.rs", ":12", 40), "src/a.rs:12");
    }

    #[test]
    fn a_long_path_loses_leading_directories_and_keeps_the_file_name_and_line() {
        let path = "crates/ui/src/review_panels/conversation/thread_summary.rs";
        let tail = path_tail(path, ":42", 36);
        assert!(tail.starts_with("…/"), "{tail}");
        assert!(tail.ends_with("thread_summary.rs:42"), "{tail}");
        assert!(tail.chars().count() <= 36, "{tail}");
        assert!(tail.contains("conversation/"), "{tail}");
    }

    #[test]
    fn the_file_name_stays_whole_even_when_it_alone_is_longer_than_the_row() {
        let tail = path_tail("a/b/an_extremely_long_file_name_for_a_row.rs", "", 12);
        assert_eq!(tail, "…/an_extremely_long_file_name_for_a_row.rs");
    }

    #[test]
    fn a_path_with_no_directory_is_not_cut() {
        assert_eq!(path_tail("Makefile", "", 3), "Makefile");
    }

    #[test]
    fn the_budget_follows_the_panel_width() {
        assert!(path_budget(400.) > path_budget(280.));
        assert!(path_budget(0.) >= 12);
    }

    #[test]
    fn a_preview_is_one_line_and_says_when_it_cut() {
        assert_eq!(preview("a  b\n\nc", 10), "a b c");
        assert_eq!(preview("abcdef", 3), "abc…");
        assert_eq!(preview("abc", 3), "abc");
    }
}
