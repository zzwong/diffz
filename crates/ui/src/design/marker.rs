//! A conversation, the strongest report and a short count fit beside one number.
use super::{RADIUS_SM, Role, SPACE_2, SPACE_4};
use crate::{
    native_text::paint_label,
    theme::{Ground, Ink, Skin, Tone, code_font, to_rgb},
};
use diffz_core::annotation::Severity;
use gpui_kit::*;

// Two 10 px glyphs, two caption characters and room for the focus ring.
pub(crate) const MARKER_WIDTH: f32 = 46.;

pub(crate) fn severity_label(level: Severity) -> &'static str {
    match level {
        Severity::Note => "Note",
        Severity::Info => "Information",
        Severity::Warning => "Warning",
        Severity::Error => "Error",
    }
}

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

struct MarkerColors {
    fill: Hsla,
    ring: Hsla,
    bubble: Hsla,
    report: Hsla,
    count: Hsla,
}

impl Marker {
    fn colors(self, skin: Skin, ground: Hsla, state: MarkerState) -> MarkerColors {
        let mut fill = ground;
        if state.hovered {
            let hover = skin.control_hover(Ground::Base);
            // The outer edge of a focused ring still touches the line.
            if !state.focused
                || to_rgb(skin.focus_ring_on(hover)).contrast_ratio(to_rgb(ground)) >= 3.
            {
                fill = hover;
            }
        }
        let bubble = skin.ink(Ink::Muted, fill);
        MarkerColors {
            fill,
            ring: skin.focus_ring_on(fill),
            bubble,
            report: match self.severity {
                Some(Severity::Warning) => skin.tone_ink(Tone::Warn, fill),
                Some(Severity::Error) => skin.tone_ink(Tone::Danger, fill),
                _ => bubble,
            },
            count: skin.ink(Ink::Text, fill),
        }
    }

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
        let colors = self.colors(skin, ground, state);
        let bg = colors.fill;
        // Use the same opaque backing for the inside and outside of each glyph.
        window.paint_quad(quad(
            bounds,
            RADIUS_SM,
            bg,
            if state.focused { SPACE_2 } else { px(0.) },
            colors.ring,
            BorderStyle::Solid,
        ));
        let mid = bounds.center().y.round();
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
                colors.bubble,
                BorderStyle::Solid,
            ));
            window.paint_quad(fill(rect(x + SPACE_2, 3., 2., 3.), colors.bubble));
            x += px(12.);
        }
        if let Some(severity) = self.severity {
            let ink = colors.report;
            match severity {
                Severity::Note => window
                    .paint_quad(fill(rect(x + SPACE_2, -3., 6., 6.), ink).corner_radii(SPACE_4)),
                Severity::Info => window.paint_quad(quad(
                    rect(x, -5., 10., 10.),
                    RADIUS_SM,
                    bg,
                    SPACE_2,
                    ink,
                    BorderStyle::Solid,
                )),
                Severity::Warning | Severity::Error => {
                    let warning = severity == Severity::Warning;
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
                colors.count,
                Role::Caption.size(),
                code_font(),
                window,
                cx,
            );
        }
    }
}

#[cfg(test)]
impl Marker {
    pub(crate) fn assert_contrast(self, skin: Skin, ground: Hsla, state: MarkerState) {
        let colors = self.colors(skin, ground, state);
        let fill = to_rgb(colors.fill);
        assert_eq!(colors.fill.a, 1.);
        for ink in [colors.bubble, colors.report, colors.count] {
            let ratio = to_rgb(ink).contrast_ratio(fill);
            assert!(ratio >= 4.5, "{ink:?} on {fill:?}: {ratio}");
        }
        if state.focused {
            for adjacent in [fill, to_rgb(ground)] {
                assert!(to_rgb(colors.ring).contrast_ratio(adjacent) >= 3.);
            }
        }
    }
}
