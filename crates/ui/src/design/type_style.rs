use super::Role;
use crate::theme::{code_font, ui_font};
use gpui_kit::{Styled, px};

/// Applies a text role to an element. `ty` sets size, line height, weight and the interface
/// family; `mono` then swaps the family for the code font and changes nothing else.
pub trait TypeStyle: Styled + Sized {
    fn ty(self, role: Role) -> Self {
        self.text_size(px(role.size()))
            .line_height(px(role.line_height()))
            .font_weight(role.weight())
            .font_family(ui_font())
    }

    fn mono(self) -> Self {
        self.font_family(code_font())
    }

    /// Sets the size of text that is content, not chrome: rendered prose that reads at the
    /// size the reader chose for code. The design-debt count treats it as a one-off size
    /// everywhere but the rich view.
    fn content_size(self, size: f32) -> Self {
        self.text_size(px(size))
    }
}

impl<T: Styled> TypeStyle for T {}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{AbsoluteLength, DefiniteLength, div};

    #[test]
    fn ty_sets_size_leading_weight_and_family() {
        let mut el = div().ty(Role::CaptionStrong);
        let text = &el.style().text;
        assert_eq!(text.font_size, Some(AbsoluteLength::Pixels(px(11.))));
        assert_eq!(
            text.line_height,
            Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(px(16.))))
        );
        assert_eq!(text.font_weight, Some(Role::CaptionStrong.weight()));
        assert_eq!(
            text.font_family.as_ref().map(|f| f.as_ref()),
            Some(ui_font())
        );
    }

    #[test]
    fn mono_changes_only_the_family() {
        let mut plain = div().ty(Role::Control);
        let mut mono = div().ty(Role::Control).mono();
        let (plain, mono) = (plain.style().text.clone(), mono.style().text.clone());
        assert_eq!(
            mono.font_family.as_ref().map(|f| f.as_ref()),
            Some(code_font())
        );
        assert_eq!(
            (mono.font_size, mono.line_height, mono.font_weight),
            (plain.font_size, plain.line_height, plain.font_weight)
        );
    }
}
