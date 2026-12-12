//! Glyphs the interface font does not have. Noto Sans and the other interface families draw
//! no arrows, and the face fontconfig falls back to draws them too small to read, so an arrow
//! in text is drawn as the icon a keycap uses.
use super::controls::icon_el;
use super::tokens::{ICON_SIZE_SMALL, SPACE_4};
use crate::icons::AppIcon;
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

/// `from` and `to` with the arrow icon between them, for two names a caller holds apart.
pub fn arrow_between(from: &str, to: &str, ink: Hsla) -> Div {
    arrow_row(vec![from, to], ink)
}

fn arrow_row(pieces: Vec<&str>, ink: Hsla) -> Div {
    let mut row = div().flex().items_center().gap(SPACE_4).min_w_0();
    for (ix, piece) in pieces.into_iter().enumerate() {
        if ix > 0 {
            row = row.child(arrow(ink).flex_shrink_0());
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
    use super::pieces;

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
