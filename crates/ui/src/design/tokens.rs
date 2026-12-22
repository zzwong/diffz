use gpui_kit::{BoxShadow, FontWeight, Pixels, Rems, hsla, point, px, rems};

/// A step on the text ramp. Each role fixes size, line height and weight together, so a
/// surface cannot ask for a size without the weight and leading that belong to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Title,
    Heading,
    Body,
    BodyMedium,
    Control,
    Caption,
    CaptionStrong,
    Keycap,
}

impl Role {
    pub const ALL: [Role; 8] = [
        Role::Title,
        Role::Heading,
        Role::Body,
        Role::BodyMedium,
        Role::Control,
        Role::Caption,
        Role::CaptionStrong,
        Role::Keycap,
    ];

    pub const fn size(self) -> f32 {
        match self {
            Role::Title => 14.0,
            Role::Heading | Role::Body | Role::BodyMedium => 13.0,
            Role::Control => 12.0,
            Role::Caption | Role::CaptionStrong => 11.0,
            Role::Keycap => 10.0,
        }
    }

    pub const fn line_height(self) -> f32 {
        match self {
            Role::Title | Role::Heading | Role::Body | Role::BodyMedium => 20.0,
            Role::Control | Role::Caption | Role::CaptionStrong => 16.0,
            Role::Keycap => 12.0,
        }
    }

    pub fn weight(self) -> FontWeight {
        match self {
            Role::Title | Role::Heading | Role::CaptionStrong => FontWeight::SEMIBOLD,
            Role::BodyMedium | Role::Control | Role::Keycap => FontWeight::MEDIUM,
            Role::Body | Role::Caption => FontWeight::NORMAL,
        }
    }
}

pub const SPACE_2: Pixels = px(2.);
pub const SPACE_4: Pixels = px(4.);
pub const SPACE_6: Pixels = px(6.);
pub const SPACE_8: Pixels = px(8.);
pub const SPACE_12: Pixels = px(12.);
pub const SPACE_16: Pixels = px(16.);
pub const SPACE_20: Pixels = px(20.);

/// Where text that sits outside a frame starts in a panel whose lists are framed: a section
/// heading, a note, a sub-label and a sentence that stands in for a list. It is a little inside
/// the frames' outer edge, so the glyphs line up with the frame's visible corner instead of
/// stepping out past it.
pub const TEXT_EDGE: Pixels = SPACE_2;

/// The space between Markdown paragraphs.
pub const PARAGRAPH_GAP: Rems = rems(0.6);

pub const RADIUS_SM: Pixels = px(5.);
pub const RADIUS_MD: Pixels = px(7.);
pub const RADIUS_LG: Pixels = px(10.);
pub const RADIUS_XL: Pixels = px(12.);
/// Large enough to round any element to a pill or a circle.
pub const RADIUS_FULL: Pixels = px(9999.);

/// Minimum heights. An element may grow with its content, never shrink below these.
pub const ROW_HEIGHT: Pixels = px(28.);
pub const ROW_HEIGHT_TWO_LINE: Pixels = px(44.);
pub const CONTROL_HEIGHT: Pixels = px(26.);
pub const FIELD_HEIGHT: Pixels = px(28.);
/// A text area shows about four lines of Body text; its rendered preview starts at the same
/// height so switching between them does not move what is below.
pub const TEXT_AREA_HEIGHT: Pixels = px(112.);
/// The tallest a rendered preview grows before it scrolls.
pub const TEXT_PANE_MAX_HEIGHT: Pixels = px(320.);
pub const SEGMENT_HEIGHT: Pixels = px(22.);
pub const SEGMENT_TRACK_HEIGHT: Pixels = px(28.);
pub const KEYCAP_HEIGHT: Pixels = px(18.);
/// Outer gap and both hairlines between the panel splitters and the source.
pub(crate) fn reader_inset(pinned: bool) -> Pixels {
    SPACE_8 * if pinned { 1. } else { 2. } + px(2.)
}

pub const BAR_HEIGHT: Pixels = px(36.);
pub const TOGGLE_WIDTH: Pixels = px(36.);
pub const TOGGLE_HEIGHT: Pixels = px(20.);
pub const TOGGLE_KNOB: Pixels = px(14.);

pub const ICON_SIZE: Pixels = px(16.);
pub const ICON_SIZE_SMALL: Pixels = px(13.);
/// Arrow and Enter glyphs in a keycap, drawn as icons since interface fonts often lack them.
pub const KEYCAP_ICON_SIZE: Pixels = px(12.);

/// Painted labels in the diff follow the code font, so they stay in proportion when the
/// reader changes its size. These are the offsets from the code font size.
pub const DIFF_LABEL_OFFSET: f32 = -1.0;
pub const DIFF_GLYPH_OFFSET: f32 = -2.0;

/// The size of a label painted in the diff, such as a collapsed-region heading.
pub fn diff_label_size(code_font_size: f32) -> f32 {
    code_font_size + DIFF_LABEL_OFFSET
}

/// The size of a glyph painted in the diff gutter, such as the wrap marker.
pub fn diff_glyph_size(code_font_size: f32) -> f32 {
    code_font_size + DIFF_GLYPH_OFFSET
}

/// Shadows of a card that floats over the content: menus, popovers and the command palette.
pub fn floating_card_shadow() -> Vec<BoxShadow> {
    vec![shadow(12., 32., 0.40), shadow(1., 3., 0.25)]
}

/// What a modal overlay dims the window with. It is black at 45% whatever the skin, so the
/// raised card reads as above the page in light skins too.
pub fn backdrop() -> gpui_kit::Hsla {
    hsla(0., 0., 0., 0.45)
}

/// Widths of a modal overlay, and the range an anchored one takes by its content.
pub const PICKER_WIDTH: Pixels = px(560.);
pub const SHEET_WIDTH: Pixels = px(680.);
/// The least pane width that keeps the schema relation map beside the selectable
/// field and relation detail rows. Narrower panes show the list and detail rows.
pub const SCHEMA_MAP_MIN_WIDTH: Pixels = px(420.);
/// Room for a size grid, two steppers and the menu and form insets.
pub const FLOATING_MIN_WIDTH: Pixels = px(320.);
pub const ANCHORED_MIN_WIDTH: Pixels = px(240.);
pub const ANCHORED_MAX_WIDTH: Pixels = px(360.);
/// Space kept between an anchored overlay and the window's edges, and between it and its
/// anchor.
pub const ANCHORED_MARGIN: Pixels = px(8.);
pub const ANCHORED_GAP: Pixels = px(4.);
pub const ANCHORED_MAX_HEIGHT: Pixels = px(420.);
/// How tall the list inside a picker grows before it scrolls.
pub const PICKER_LIST_HEIGHT: Pixels = px(320.);
/// The tallest an anchored form grows on a large window; past this it scrolls.
pub const ANCHORED_FORM_MAX_HEIGHT: Pixels = px(720.);
/// How far below the window's top a modal card starts, leaving the toolbar in view.
pub const MODAL_TOP: Pixels = px(72.);
/// The least height of a sheet while a menu hangs from its toolbar, so that the menu opens
/// inside the sheet's frame and not over the page below it.
pub const SHEET_WITH_MENU_HEIGHT: Pixels = px(360.);
/// The least room a menu keeps inside such a sheet, however far down its anchor sits.
pub const MENU_MIN_ROOM: Pixels = px(120.);
/// The window's edge kept around an overlay that fills the window. It is wider than the
/// 20 px step of the spacing scale so the dimmed page still reads as a frame around it.
pub const FILL_MARGIN: Pixels = px(24.);

/// The shadow of a sheet that covers part of the window.
pub fn sheet_shadow() -> Vec<BoxShadow> {
    vec![shadow(16., 40., 0.48)]
}

fn shadow(y: f32, blur: f32, alpha: f32) -> BoxShadow {
    BoxShadow {
        color: hsla(0., 0., 0., alpha),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_carry_the_documented_size_leading_and_weight() {
        let table = [
            (Role::Title, 14., 20., FontWeight::SEMIBOLD),
            (Role::Heading, 13., 20., FontWeight::SEMIBOLD),
            (Role::Body, 13., 20., FontWeight::NORMAL),
            (Role::BodyMedium, 13., 20., FontWeight::MEDIUM),
            (Role::Control, 12., 16., FontWeight::MEDIUM),
            (Role::Caption, 11., 16., FontWeight::NORMAL),
            (Role::CaptionStrong, 11., 16., FontWeight::SEMIBOLD),
            (Role::Keycap, 10., 12., FontWeight::MEDIUM),
        ];
        assert_eq!(table.len(), Role::ALL.len());
        for (role, size, leading, weight) in table {
            assert_eq!(role.size(), size, "{role:?} size");
            assert_eq!(role.line_height(), leading, "{role:?} line height");
            assert_eq!(role.weight(), weight, "{role:?} weight");
        }
    }

    #[test]
    fn leading_is_never_tighter_than_the_text() {
        for role in Role::ALL {
            assert!(role.line_height() > role.size(), "{role:?}");
        }
    }

    #[test]
    fn diff_labels_keep_their_offset_from_the_code_font() {
        assert_eq!(diff_label_size(14.), 13.);
        assert_eq!(diff_glyph_size(14.), 12.);
    }

    #[test]
    fn shadows_have_the_documented_geometry() {
        let card = floating_card_shadow();
        assert_eq!(card.len(), 2);
        assert_eq!(
            (card[0].offset.y, card[0].blur_radius, card[0].color.a),
            (px(12.), px(32.), 0.40)
        );
        assert_eq!(
            (card[1].offset.y, card[1].blur_radius, card[1].color.a),
            (px(1.), px(3.), 0.25)
        );
        let sheet = sheet_shadow();
        assert_eq!(sheet.len(), 1);
        assert_eq!(
            (sheet[0].offset.y, sheet[0].blur_radius, sheet[0].color.a),
            (px(16.), px(40.), 0.48)
        );
        assert!(
            card.iter()
                .chain(&sheet)
                .all(|s| s.offset.x == px(0.) && !s.inset)
        );
    }
}
