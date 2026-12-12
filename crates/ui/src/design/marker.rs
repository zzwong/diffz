//! A conversation, the strongest report and a short count fit beside one number.
use super::{RADIUS_SM, Role, SPACE_2, SPACE_4};
use crate::{
    native_text::paint_label,
    theme::{Ground, Ink, Skin, Tone, code_font},
};
use diffz_core::annotation::Severity;
use gpui_kit::*;

// Two 10 px glyphs, two caption characters and room for the focus ring.
pub(crate) const MARKER_WIDTH: f32 = 46.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Marker {
    pub conversation: bool,
    pub severity: Option<Severity>,
    pub count: usize,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct MarkerState {
    pub focused: bool,
    pub hovered: bool,
}

impl Marker {
    fn digits(self) -> String {
        match self.count {
            0 | 1 => String::new(),
            2..=9 => self.count.to_string(),
            _ => "9+".into(),
        }
    }

    pub(crate) fn paint(
        self,
        bounds: Bounds<Pixels>,
        skin: Skin,
        ground: Hsla,
        state: MarkerState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let MarkerState { focused, hovered } = state;
        let bg = if hovered {
            skin.control_hover(Ground::Base)
        } else {
            ground
        };
        if focused || hovered {
            window.paint_quad(quad(
                bounds,
                RADIUS_SM,
                bg,
                if focused { SPACE_2 } else { px(0.) },
                skin.focus_ring_on(bg),
                BorderStyle::Solid,
            ));
        }
        let mid = bounds.center().y.round();
        let muted = skin.ink(Ink::Muted, bg);
        let digits = self.digits();
        let width = 12. * (self.conversation as u8 + self.severity.is_some() as u8) as f32
            + 7. * digits.len() as f32;
        let mut x = bounds.center().x - px(width / 2.).floor();
        let rect = |x, y, w, h| Bounds::new(point(x, mid + px(y)), size(px(w), px(h)));
        if self.conversation {
            window.paint_quad(quad(
                rect(x, -4., 10., 8.),
                SPACE_2,
                bg,
                px(1.5),
                muted,
                BorderStyle::Solid,
            ));
            window.paint_quad(fill(rect(x + SPACE_2, 3., 2., 3.), muted));
            x += px(12.);
        }
        if let Some(severity) = self.severity {
            match severity {
                Severity::Note => window
                    .paint_quad(fill(rect(x + SPACE_2, -3., 6., 6.), muted).corner_radii(SPACE_4)),
                Severity::Info => window.paint_quad(quad(
                    rect(x, -5., 10., 10.),
                    RADIUS_SM,
                    bg,
                    SPACE_2,
                    muted,
                    BorderStyle::Solid,
                )),
                Severity::Warning | Severity::Error => {
                    let warning = severity == Severity::Warning;
                    let ink = skin.tone_ink(if warning { Tone::Warn } else { Tone::Danger }, bg);
                    let radius = if warning { RADIUS_SM } else { px(1.) };
                    window.paint_quad(fill(rect(x, -5., 10., 10.), ink).corner_radii(radius));
                    window.paint_quad(fill(rect(x + SPACE_4, -3.5, 2., 4.), bg));
                    window.paint_quad(fill(rect(x + SPACE_4, 1.5, 2., 2.), bg));
                }
            }
            x += px(12.);
        }
        if !digits.is_empty() {
            paint_label(
                &digits,
                point(x, mid - px(Role::Caption.line_height() / 2.)),
                skin.ink(Ink::Text, bg),
                Role::Caption.size(),
                code_font(),
                window,
                cx,
            );
        }
    }
}
