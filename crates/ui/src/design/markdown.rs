//! The one style for rendered Markdown: descriptions, comments and previews.
use super::tokens::{PARAGRAPH_GAP, Role as Ty, SPACE_8};
use crate::theme::{Ground, Ink, Skin, Tone};
use gpui_kit::base::text::{TextView, TextViewStyle};
use gpui_kit::{ElementId, FontWeight, HighlightStyle, SharedString, StyleRefinement, Styled, px};

/// Rendered Markdown at the body size in the shared style, selectable. Where a click on the
/// text must reach a row around it, chain `.selectable(false)`.
pub fn markdown(
    id: impl Into<ElementId>,
    source: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> TextView {
    styled_markdown(TextView::markdown(id, source), skin, ground)
}

fn styled_markdown(view: TextView, skin: Skin, ground: Ground) -> TextView {
    view.style(markdown_style(skin, ground))
        .text_size(px(Ty::Body.size()))
        .selectable(true)
}

/// The projection contains only selectable prose. Guard measurement as well as
/// paint against markup that Kit might interpret differently from the parser.
pub(crate) fn description_text(index: usize, text: SharedString, skin: Skin) -> TextView {
    prose(
        TextView::markdown(("description-prose", index), text),
        skin,
        Ground::Surface,
    )
}

pub(crate) fn prose(view: TextView, skin: Skin, ground: Ground) -> TextView {
    styled_markdown(view, skin, ground)
        .image_source(|_| gpui_kit::ImageSource::Custom(std::sync::Arc::new(|_, _| None)))
}

/// Body 13, h1 16, h2 14, h3 and below 13, headings Semibold.
pub fn markdown_style(skin: Skin, ground: Ground) -> TextViewStyle {
    markdown_style_sized(skin, ground, Ty::Body.size())
}

/// Heading sizes for a body of `body` px: h1 is three px larger, h2 one, the rest the same.
pub fn heading_size(level: u8, body: f32) -> f32 {
    match level {
        1 => body + 3.,
        2 => body + 1.,
        _ => body,
    }
}

/// The Markdown style for a body text of `body` px, as in the Rich prose view, which reads
/// at the code size the reader chose. Headings keep their steps above the body.
pub fn markdown_style_sized(skin: Skin, ground: Ground, body: f32) -> TextViewStyle {
    let fill = skin.ground(ground);
    let code = skin.control(ground);
    TextViewStyle::default()
        .with_foreground(skin.ink(Ink::Text, fill))
        .with_muted_foreground(skin.ink(Ink::Muted, fill))
        .with_link(skin.tone_ink(Tone::Accent, fill))
        .with_selection(skin.selection)
        .with_code_background(code)
        .with_border(skin.border)
        .with_paragraph_gap(PARAGRAPH_GAP)
        .with_heading(move |level| {
            StyleRefinement::default()
                .text_size(px(heading_size(level, body)))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .with_code_block(
            StyleRefinement::default()
                .bg(code)
                .p(SPACE_8)
                .border_1()
                .border_color(skin.border),
        )
        .with_table(
            StyleRefinement::default()
                .border_1()
                .border_color(skin.border),
        )
        .with_table_head(
            StyleRefinement::default()
                .bg(code)
                .font_weight(FontWeight::SEMIBOLD),
        )
        .with_inline_code(HighlightStyle {
            background_color: Some(code),
            ..Default::default()
        })
        .with_dark(skin.is_dark())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn headings_step_up_from_the_body() {
        assert_eq!(
            (1..=4).map(|l| heading_size(l, 13.)).collect::<Vec<_>>(),
            [16., 14., 13., 13.]
        );
        assert_eq!(heading_size(1, 15.), 18.);
    }
}
