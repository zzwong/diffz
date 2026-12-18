//! Glyphs the interface font does not have. Noto Sans and the other interface families draw
//! no arrows, and the face fontconfig falls back to draws them too small to read, so an arrow
//! in text is drawn as the icon a keycap uses.
use super::controls::icon_el;
use super::tokens::{ICON_SIZE_SMALL, Role as Ty, SPACE_4};
use super::type_style::TypeStyle;
use crate::icons::AppIcon;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::Icon;
use gpui_kit::{prelude::*, *};

/// The character that stands for "to" in names and titles that other code builds as text.
pub const ARROW: char = '→';

/// The arrow icon at the size that sits beside 11 and 13 px text.
pub fn arrow(ink: Hsla) -> Icon {
    icon_el(Icon::from(AppIcon::ArrowRight), ICON_SIZE_SMALL, ink)
}

/// The pieces of `text` between its arrows, without the spaces that set the arrow apart. Text
/// with no arrow is one piece, as it is.
fn pieces(text: &str) -> Vec<&str> {
    if !text.contains(ARROW) {
        return vec![text];
    }
    text.split(ARROW)
        .map(|piece| piece.trim_matches(' '))
        .collect()
}

/// `text` with each "→" drawn as the arrow icon in `ink`. The pieces beside an arrow stay on
/// one line and shrink with an ellipsis, so a long path never pushes the arrow out of view.
pub fn with_arrows(text: &str, ink: Hsla) -> Div {
    let pieces = pieces(text);
    if pieces.len() == 1 {
        return div().child(text.to_owned());
    }
    arrow_row(pieces, ink)
}

pub enum ReviewTitle<'a> {
    Text(&'a str),
    Range {
        prefix: &'a str,
        from: &'a str,
        to: &'a str,
    },
}

pub fn review_title(id: &'static str, content: ReviewTitle<'_>, ink: Hsla) -> Stateful<Div> {
    let title = div()
        .id(id)
        .role(Role::Heading)
        .aria_level(1)
        .min_w_0()
        .overflow_hidden()
        .ty(Ty::Title)
        .text_color(ink);
    match content {
        ReviewTitle::Text(text) => title
            .aria_label(text.to_owned())
            .text_ellipsis()
            .child(with_arrows(text, ink)),
        ReviewTitle::Range { prefix, from, to } => title
            .aria_label(format!("{prefix}{from} → {to}"))
            .child(range_row(
                // Arrow fragments trim their spaces. Keep the gap inside the
                // prefix clip so it disappears when only the pair fits.
                div()
                    .when(prefix.contains(ARROW), |d| d.pr(SPACE_4))
                    .child(with_arrows(prefix, ink).debug_selector(|| "revision-prefix".into())),
                from.to_owned(),
                to.to_owned(),
                ink,
            )),
    }
}

fn range_row(
    prefix: impl IntoElement,
    from: impl IntoElement,
    to: impl IntoElement,
    ink: Hsla,
) -> Div {
    let end = || {
        div()
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis_start()
            .whitespace_nowrap()
    };
    // The pair takes its natural width before the prefix gets any room. Only when
    // the pair itself overflows do the two ends share the loss around the icon.
    let pair = div()
        .debug_selector(|| "review-revisions".into())
        .flex()
        .items_center()
        .gap(SPACE_4)
        .min_w_0()
        .flex_shrink_0()
        .max_w_full()
        .child(end().child(from))
        .child(arrow(ink).flex_shrink_0())
        .child(end().child(to));
    div()
        .flex()
        .items_center()
        .min_w_0()
        .child(end().child(prefix))
        .child(pair)
}

/// Prose can break on either side of the icon or between words on the same side.
pub(super) fn wrapping_arrows(text: &str, ink: Hsla) -> Div {
    if !text.contains(ARROW) {
        return div().child(text.to_owned());
    }
    let mut row = div().flex().flex_wrap().gap_x(SPACE_4).items_center();
    for (index, piece) in text.split(ARROW).enumerate() {
        if index > 0 {
            row = row.child(arrow(ink).flex_shrink_0().test_alt_text("→"));
        }
        for word in piece.split_whitespace() {
            let word = SharedString::from(word.to_owned());
            // A bare flex item keeps its intrinsic width. Give a long path the
            // width of a line so the text shaper can wrap inside it.
            row = row.child(
                div()
                    .min_w_0()
                    .max_w_full()
                    .child(word.clone().test_text(word)),
            );
        }
    }
    row
}

/// `from` and `to` with the arrow icon between them, for two names a caller holds apart.
pub fn arrow_between(from: &str, to: &str, ink: Hsla) -> Div {
    arrow_row(vec![from, to], ink)
}

fn arrow_row(pieces: Vec<&str>, ink: Hsla) -> Div {
    let mut row = div().flex().items_center().gap(SPACE_4).min_w_0();
    for (ix, piece) in pieces.into_iter().enumerate() {
        if ix > 0 {
            row = row.child(arrow(ink).flex_shrink_0().test_alt_text("→"));
        }
        if !piece.is_empty() {
            row = row.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(piece.to_owned()),
            );
        }
    }
    row
}

#[cfg(test)]
mod tests {
    use super::{Ty, TypeStyle, pieces, range_row};
    use gpui_kit::{Styled, StyledText, TestAppContext, black, point, px, size};

    #[gpui_kit::test]
    fn range_truncation_keeps_the_revision_tails_and_the_arrow_gap(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let cx = cx.add_empty_window();
        let mut draw = |width: f32, prefix: &'static str, from: &'static str, to: &'static str| {
            let prefix = StyledText::new(prefix);
            let path = prefix.layout().clone();
            let from = StyledText::new(from);
            let to = StyledText::new(to);
            let (a, b) = (from.layout().clone(), to.layout().clone());
            cx.draw(point(px(0.), px(0.)), size(px(width), px(30.)), |_, _| {
                range_row(prefix, from, to, black())
                    .w(px(width))
                    .ty(Ty::Title)
            });
            assert!(b.bounds().left() - a.bounds().right() >= super::ICON_SIZE_SMALL);
            assert!(a.bounds().left() >= px(0.) && b.bounds().right() <= px(width));
            (path.text(), a.text(), b.text(), a.bounds().left())
        };
        let prefix = "projects/example/reader · base…HEAD · ";
        let source = "e64a54f128fa";
        let dest = "e720152854cb";
        let (path, a, b, _) = draw(800., prefix, source, dest);
        assert_eq!(
            (path.as_str(), a.as_str(), b.as_str()),
            (prefix, source, dest)
        );
        let (path, a, b, _) = draw(300., prefix, source, dest);
        assert!(path.starts_with('…'), "{path}");
        assert_eq!((a.as_str(), b.as_str()), (source, dest));
        let long = "new-localization-files-for-multiple-platforms";
        let (_, a, b, _) = draw(440., "", "a", long);
        assert_eq!((a.as_str(), b.as_str()), ("a", long));
        let (_, a, b, _) = draw(140., "", "releases/stable/old", "releases/stable/new");
        assert!(a.starts_with('…') && a.ends_with("old"), "{a}");
        assert!(b.starts_with('…') && b.ends_with("new"), "{b}");
        let (_, a, b, left) = draw(40., prefix, source, dest);
        // GPUI still shapes text inside a zero-width clip. The start of the
        // pair, not the prefix's text buffer, tells us the prefix is gone.
        assert_eq!(left, px(0.));
        assert_eq!((a.as_str(), b.as_str()), ("…", "…"));
    }

    #[test]
    fn text_without_an_arrow_is_one_untouched_piece() {
        assert_eq!(pieces("src/main.rs"), ["src/main.rs"]);
        assert_eq!(pieces(" padded "), [" padded "]);
    }

    #[test]
    fn an_arrow_splits_the_text_and_takes_its_spaces_with_it() {
        assert_eq!(pieces("old.rs → new.rs"), ["old.rs", "new.rs"]);
        assert_eq!(pieces("a → b → c"), ["a", "b", "c"]);
        assert_eq!(pieces("src/{a → b}/x"), ["src/{a", "b}/x"]);
    }

    #[test]
    fn a_trailing_arrow_leaves_an_empty_piece_for_the_caller_to_fill() {
        assert_eq!(pieces("old →"), ["old", ""]);
    }
}
