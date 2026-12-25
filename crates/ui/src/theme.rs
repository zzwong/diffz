//! Shared semantic colors for the interface and diff.
use diffz_core::annotation::Severity;
use diffz_core::palette::{Mode, Rgb};
use diffz_core::syntax::Token;
use diffz_core::theme::{SkinSpec, Theme};
use gpui_kit::Hsla;

fn c(rgb: Rgb) -> Hsla {
    gpui_kit::rgb(((rgb.0 as u32) << 16) | ((rgb.1 as u32) << 8) | rgb.2 as u32).into()
}

#[derive(Debug, Clone, Copy)]
pub struct Skin {
    pub base: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub border: Hsla,
    pub accent: Hsla,
    pub added: Hsla,
    pub removed: Hsla,
    pub added_word: Hsla,
    pub removed_word: Hsla,
    pub selection: Hsla,
    pub warning: Hsla,
    pub positive: Hsla,
    pub negative: Hsla,
    /// Color used for functions and methods in highlighted code.
    pub function: Hsla,
    /// Color used for highlighted types, namespaces, labels, and attributes.
    pub symbol: Hsla,
    tokens: [Hsla; Token::ALL.len()],
    spec: SkinSpec,
    dark: bool,
}

/// The surface a piece of interface sits on. Derived colours are solved against one of
/// these, or against the exact fill the text is drawn on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    Base,
    Surface,
    Raised,
}

impl Ground {
    pub const ALL: [Ground; 3] = [Ground::Base, Ground::Surface, Ground::Raised];
}

/// A meaning a fill or an ink can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Ok,
    Warn,
    Danger,
}

impl Tone {
    pub const ALL: [Tone; 4] = [Tone::Accent, Tone::Ok, Tone::Warn, Tone::Danger];
}

/// How strongly text reads against its fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Text,
    Muted,
    Faint,
}

impl Ink {
    pub const ALL: [Ink; 3] = [Ink::Text, Ink::Muted, Ink::Faint];
}

/// Contrast every ink is solved to against the fill it is drawn on.
const READ_RATIO: f32 = 4.5;
/// Contrast of a focus ring against what it sits on.
const RING_RATIO: f32 = 3.0;
/// `Faint` dims `Muted` toward the fill in tenths, up to four of them. A smaller step would
/// not show as a different ink.
const FAINT_STEP: f32 = 0.1;
const FAINT_MAX_STEPS: u32 = 4;

impl Skin {
    /// Recess the navigation rail behind the dark reader. Recompute its
    /// control fills and text contrast against the same opaque surface.
    pub(crate) fn reader_rail(mut self) -> Self {
        if self.dark {
            self.spec.surface = Rgb::composite(self.spec.base, Rgb(0, 0, 0), 0.25);
            self.surface = c(self.spec.surface);
        }
        self
    }

    /// The line around the workspace. The dark rail is already darker than the
    /// workspace, so the line takes the rail's fill and disappears. The light
    /// rail shares the toolbar's surface and needs a visible one.
    pub(crate) fn workspace_edge(self) -> Hsla {
        if self.dark {
            self.reader_rail().surface
        } else {
            self.border
        }
    }

    /// A docked sheet shares its neighbour's surface, including the
    /// colour used to solve control and text contrast.
    pub(crate) fn docked(mut self) -> Self {
        self.raised = self.surface;
        self.spec.raised = self.spec.surface;
        self
    }

    fn ground_rgb(self, ground: Ground) -> Rgb {
        match ground {
            Ground::Base => self.spec.base,
            Ground::Surface => self.spec.surface,
            Ground::Raised => self.spec.raised,
        }
    }

    fn tone_rgb(self, tone: Tone) -> Rgb {
        match tone {
            Tone::Accent => self.spec.accent,
            Tone::Ok => self.spec.positive,
            Tone::Warn => self.spec.warning,
            Tone::Danger => self.spec.negative,
        }
    }

    fn on_rgb(self, fill: Rgb) -> Rgb {
        let (a, b) = (self.spec.base, self.spec.text);
        let (lightest, darkest) = if a.luminance() >= b.luminance() {
            (a, b)
        } else {
            (b, a)
        };
        if fill.contrast_ratio(darkest) >= fill.contrast_ratio(lightest) {
            darkest
        } else {
            lightest
        }
    }

    /// `colour` moved toward `on` of the fill until it reaches `ratio`. When the skin's own
    /// extreme is not enough, as with a mid-tone fill, the walk goes on to pure black or white
    /// so the ratio holds on every fill.
    fn solve(self, colour: Rgb, fill: Rgb, ratio: f32) -> Rgb {
        let extreme = self.on_rgb(fill);
        let solved = colour.step_until(extreme, fill, ratio);
        if solved.contrast_ratio(fill) >= ratio {
            return solved;
        }
        let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
        let end = if fill.contrast_ratio(white) >= fill.contrast_ratio(black) {
            white
        } else {
            black
        };
        colour.step_until(end, fill, ratio)
    }

    fn ink_rgb(self, ink: Ink, fill: Rgb) -> Rgb {
        let solved = |colour: Rgb| self.solve(colour, fill, READ_RATIO);
        match ink {
            Ink::Text => solved(self.spec.text),
            Ink::Muted => solved(self.spec.muted),
            Ink::Faint => {
                let muted = solved(self.spec.muted);
                (1..=FAINT_MAX_STEPS)
                    .rev()
                    .map(|steps| muted.mix(fill, steps as f32 * FAINT_STEP))
                    .find(|dimmed| dimmed.contrast_ratio(fill) >= READ_RATIO)
                    .unwrap_or(muted)
            }
        }
    }

    fn ink_over(self, ground: Ground, alpha_dark: f32, alpha_light: f32) -> Rgb {
        let alpha = if self.dark { alpha_dark } else { alpha_light };
        Rgb::composite(self.ground_rgb(ground), self.spec.text, alpha)
    }

    /// A ground as an opaque colour.
    pub fn ground(self, ground: Ground) -> Hsla {
        c(self.ground_rgb(ground))
    }

    /// The fill of a control resting on `ground`: the text colour at 8% (6% in a light skin),
    /// composited so that inks can be solved against it.
    pub fn control(self, ground: Ground) -> Hsla {
        c(self.ink_over(ground, 0.08, 0.06))
    }

    /// The fill of a control under the pointer: the text colour at 13% (11% in a light skin).
    pub fn control_hover(self, ground: Ground) -> Hsla {
        c(self.ink_over(ground, 0.13, 0.11))
    }

    /// A tone at 16% over `ground`: the resting fill of a badge, a chosen row or a notice.
    pub fn tint(self, tone: Tone, ground: Ground) -> Hsla {
        c(Rgb::composite(
            self.ground_rgb(ground),
            self.tone_rgb(tone),
            0.16,
        ))
    }

    /// A tone at 24% over `ground`.
    pub fn tint_hover(self, tone: Tone, ground: Ground) -> Hsla {
        c(Rgb::composite(
            self.ground_rgb(ground),
            self.tone_rgb(tone),
            0.24,
        ))
    }

    /// A tone at 35% over `ground`, for the outline of a tint.
    pub fn tint_border(self, tone: Tone, ground: Ground) -> Hsla {
        c(Rgb::composite(
            self.ground_rgb(ground),
            self.tone_rgb(tone),
            0.35,
        ))
    }

    /// The skin's darkest or lightest ink, whichever has more contrast on `fill`.
    pub fn on(self, fill: Hsla) -> Hsla {
        c(self.on_rgb(to_rgb(fill)))
    }

    /// Text drawn on a solid `accent` fill.
    pub fn on_accent(self) -> Hsla {
        c(self.on_rgb(self.spec.accent))
    }

    /// Keep the usual solid accent ink unless a custom fill needs more contrast.
    pub(crate) fn chosen_ink(self) -> Hsla {
        let fill = to_rgb(self.accent);
        c(self.solve(self.on_rgb(fill), fill, READ_RATIO))
    }

    /// A solid `accent` fill under the pointer. It moves away from `on_accent`, so the text
    /// on it gains contrast rather than losing it.
    pub fn accent_hover(self) -> Hsla {
        let on = self.on_rgb(self.spec.accent);
        let (a, b) = (self.spec.base, self.spec.text);
        let away = if on == a { b } else { a };
        c(self.spec.accent.mix(away, 0.12))
    }

    /// Whether the skin is dark, so a fill can lean the right way.
    pub fn is_dark(self) -> bool {
        self.dark
    }

    /// The theme's `text`, `muted` or a dimmer step of `muted`, solved to read at 4.5:1 on
    /// `fill`. A colour that already reads is returned as it is. `Faint` is `muted` dimmed
    /// toward the fill by up to 40% while it keeps 4.5:1, so it equals `Muted` where there is
    /// no room to dim.
    pub fn ink(self, ink: Ink, fill: Hsla) -> Hsla {
        c(self.ink_rgb(ink, to_rgb(fill)))
    }

    /// Prefer the existing interactive ink only if it also clears the reading
    /// threshold on the actual row fill. Otherwise start from the theme role.
    pub(crate) fn row_ink(self, preferred: Hsla, role: Ink, fill: Hsla) -> Hsla {
        if to_rgb(preferred).contrast_ratio(to_rgb(fill)) >= READ_RATIO {
            preferred
        } else {
            self.ink(role, fill)
        }
    }

    /// A tone colour as text on `fill`, solved to read at 4.5:1.
    pub fn tone_ink(self, tone: Tone, fill: Hsla) -> Hsla {
        let fill = to_rgb(fill);
        c(self.solve(self.tone_rgb(tone), fill, READ_RATIO))
    }

    /// A syntax colour on an excerpt's line or changed word.
    pub fn token_ink(self, token: Token, fill: Hsla) -> Hsla {
        c(self.solve(to_rgb(self.token(token)), to_rgb(fill), READ_RATIO))
    }

    /// The accent, solved to show at 3:1 on `ground`.
    pub fn focus_ring(self, ground: Ground) -> Hsla {
        self.focus_ring_on(self.ground(ground))
    }

    /// The accent, solved to show at 3:1 on an exact `fill`.
    pub fn focus_ring_on(self, fill: Hsla) -> Hsla {
        let fill = to_rgb(fill);
        c(self.solve(self.spec.accent, fill, RING_RATIO))
    }
}

pub(crate) fn to_rgb(color: Hsla) -> Rgb {
    let rgba = gpui_kit::Rgba::from(color);
    let channel = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(channel(rgba.r), channel(rgba.g), channel(rgba.b))
}

impl Skin {
    pub fn new(dark: bool) -> Self {
        let spec = SkinSpec::builtin(if dark { Mode::Dark } else { Mode::Light });
        Self::build(&spec, dark, |t| spec.token(t))
    }
    pub fn from_theme(theme: &Theme) -> Skin {
        Self::build(&theme.skin, theme.mode == Mode::Dark, |t| theme.token(t))
    }
    fn build(s: &SkinSpec, dark: bool, token: impl Fn(Token) -> Rgb) -> Skin {
        Skin {
            base: c(s.base),
            surface: c(s.surface),
            raised: c(s.raised),
            text: c(s.text),
            muted: c(s.muted),
            border: c(s.border),
            accent: c(s.accent),
            added: c(s.added),
            removed: c(s.removed),
            added_word: c(s.added_word),
            removed_word: c(s.removed_word),
            selection: c(s.selection),
            warning: c(s.warning),
            positive: c(s.positive),
            negative: c(s.negative),
            function: c(s.function),
            symbol: c(s.symbol),
            tokens: Token::ALL.map(|t| c(token(t))),
            spec: *s,
            dark,
        }
    }
    pub fn token(self, t: Token) -> Hsla {
        self.tokens[t as usize]
    }
    pub fn severity(self, s: Severity) -> Hsla {
        match s {
            Severity::Error => self.negative,
            Severity::Warning => self.warning,
            Severity::Info => self.accent,
            Severity::Note => self.muted,
        }
    }
    /// The gutter color of a compare's release `index`, cycling through the palette so that
    /// neighboring releases differ. The diff's own added and removed colors are left out, and
    /// so is `muted`, which marks a line whose release is unknown.
    pub fn release(self, index: usize) -> Hsla {
        let colors = [
            self.accent,
            self.function,
            self.warning,
            self.symbol,
            self.text,
        ];
        colors[index % colors.len()]
    }
}

/// Interface families tried on Linux, in order. GPUI's own name for the system font,
/// `.SystemUIFont`, means IBM Plex Sans there, which few systems install. A family GPUI
/// cannot find falls back to the first installed font of a fixed list at Regular weight
/// only, so every Medium, Semibold and Bold would draw as Regular. Noto Sans and Adwaita
/// Sans come first because they have real Medium and Semibold faces, or a weight axis that
/// the variable-font patch instances. DejaVu Sans has only Book and Bold, so Medium draws
/// as Regular and Semibold as Bold there. Ubuntu and Cantarell are last resorts that still
/// draw Bold. `docs/design.md` has the specimen this order rests on.
pub const LINUX_UI_FONTS: [&str; 5] = [
    "Noto Sans",
    "Adwaita Sans",
    "DejaVu Sans",
    "Ubuntu",
    "Cantarell",
];

/// What the interface asks for when none of `LINUX_UI_FONTS` is installed.
const LINUX_UI_FALLBACK: &str = "DejaVu Sans";

static UI_FONT: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// The interface family: the first of `LINUX_UI_FONTS` that the text system has, chosen
/// once by `configure_typography`.
pub fn ui_font() -> &'static str {
    if cfg!(target_os = "macos") {
        ".SystemUIFont"
    } else {
        UI_FONT.get().copied().unwrap_or(LINUX_UI_FALLBACK)
    }
}

/// The first preferred family that `installed` names. With none of them installed the
/// request misses, and GPUI draws the first font of its own fallback list at one weight.
pub fn pick_ui_font(installed: &[String]) -> &'static str {
    LINUX_UI_FONTS
        .into_iter()
        .find(|family| installed.iter().any(|name| name == family))
        .unwrap_or(LINUX_UI_FALLBACK)
}

/// Code families tried on Linux, in order, for chrome text that is code: file names, SHAs,
/// refs. GPUI does not use fontconfig's substitution, so a family that is not installed
/// draws as the first font of its own fallback list: proportional, with one face. Noto Sans
/// Mono comes first because it has a weight axis and no ligatures, so a current row can be
/// Semibold and "->" stays two characters. Adwaita Mono follows with Regular and Bold, then
/// the fonts that have only those two.
pub const LINUX_CODE_FONTS: [&str; 4] = [
    "Noto Sans Mono",
    "Adwaita Mono",
    "DejaVu Sans Mono",
    "Liberation Mono",
];

/// What chrome code asks for when none of `LINUX_CODE_FONTS` is installed and diff text has
/// no family of its own to lend.
const LINUX_CODE_FALLBACK: &str = "DejaVu Sans Mono";

static CODE_FONT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The first preferred code family that `installed` names. With none of them installed, the
/// family diff text resolved through fontconfig's `monospace`, which is installed by
/// construction, is a sturdier last resort than a fixed name.
pub fn pick_code_font(installed: &[String], diff_font: Option<&str>) -> String {
    LINUX_CODE_FONTS
        .into_iter()
        .find(|family| installed.iter().any(|name| name == family))
        .or(diff_font.filter(|family| !family.is_empty()))
        .unwrap_or(LINUX_CODE_FALLBACK)
        .to_string()
}

/// `diff_font` is the family diff text draws in, when the app has resolved one.
pub fn configure_typography(cx: &mut gpui_kit::App, diff_font: Option<&str>) {
    if !cfg!(target_os = "macos") {
        let installed = cx.text_system().all_font_names();
        let _ = UI_FONT.set(pick_ui_font(&installed));
        let _ = CODE_FONT.set(pick_code_font(&installed, diff_font));
    }
    let theme = gpui_kit::component::Theme::global_mut(cx);
    theme.font_family = ui_font().into();
    theme.font_size = gpui_kit::px(13.);
    theme.mono_font_family = code_font().into();
}

/// The code family for chrome: Menlo on macOS, else the first of `LINUX_CODE_FONTS` that the
/// text system has, chosen once by `configure_typography`.
pub fn code_font() -> &'static str {
    if cfg!(target_os = "macos") {
        "Menlo"
    } else {
        CODE_FONT.get().map_or(LINUX_CODE_FALLBACK, String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_tokens_use_their_semantic_palette_colors() {
        let skin = Skin::new(true);

        for token in [Token::Keyword, Token::Operator] {
            assert_eq!(skin.token(token), skin.accent);
        }
        assert_eq!(skin.token(Token::Function), skin.function);
        for token in [
            Token::Type,
            Token::Namespace,
            Token::Attribute,
            Token::Label,
            Token::Property,
        ] {
            assert_eq!(skin.token(token), skin.symbol);
        }
        assert_eq!(skin.token(Token::String), skin.positive);
        for token in [Token::Number, Token::Constant] {
            assert_eq!(skin.token(token), skin.warning);
        }
        for token in [Token::Comment, Token::Punctuation] {
            assert_eq!(skin.token(token), skin.muted);
        }
        for token in [Token::Variable, Token::Parameter, Token::Embedded] {
            assert_eq!(skin.token(token), skin.text);
        }
    }

    #[test]
    fn theme_syntax_overrides_replace_only_their_token() {
        let theme = Theme::parse(
            "[syntax]\ncomment = \"#ff0000\"\n",
            std::path::Path::new("."),
        )
        .unwrap();
        let skin = Skin::from_theme(&theme);
        assert_eq!(skin.token(Token::Comment), c(Rgb(255, 0, 0)));
        assert_eq!(skin.token(Token::Punctuation), skin.muted);
    }

    #[test]
    fn the_interface_font_is_the_first_preferred_family_installed() {
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pick_ui_font(&names(&["DejaVu Sans", "Noto Sans", "Noto Sans Mono"])),
            "Noto Sans"
        );
        assert_eq!(
            pick_ui_font(&names(&["DejaVu Sans", "Adwaita Sans"])),
            "Adwaita Sans"
        );
        assert_eq!(
            pick_ui_font(&names(&["DejaVu Sans", "Liberation Sans"])),
            "DejaVu Sans"
        );
        assert_eq!(
            pick_ui_font(&names(&["Cantarell", "Liberation Sans"])),
            "Cantarell"
        );
        assert_eq!(pick_ui_font(&names(&["Noto Sans Mono"])), "DejaVu Sans");
        assert_eq!(pick_ui_font(&[]), "DejaVu Sans");
    }

    #[test]
    fn the_code_font_is_the_first_preferred_family_installed() {
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pick_code_font(
                &names(&["DejaVu Sans Mono", "Noto Sans Mono", "Noto Sans"]),
                None
            ),
            "Noto Sans Mono"
        );
        assert_eq!(
            pick_code_font(&names(&["Liberation Mono", "Adwaita Mono"]), None),
            "Adwaita Mono"
        );
        assert_eq!(
            pick_code_font(&names(&["Liberation Mono", "DejaVu Sans Mono"]), None),
            "DejaVu Sans Mono"
        );
        assert_eq!(
            pick_code_font(&names(&["Liberation Mono"]), None),
            "Liberation Mono"
        );
        assert_eq!(
            pick_code_font(&names(&["Noto Sans"]), None),
            "DejaVu Sans Mono"
        );
        assert_eq!(pick_code_font(&[], None), "DejaVu Sans Mono");
        assert_eq!(
            pick_code_font(&names(&["Noto Sans"]), Some("JetBrains Mono")),
            "JetBrains Mono"
        );
        assert_eq!(
            pick_code_font(&names(&["Liberation Mono"]), Some("JetBrains Mono")),
            "Liberation Mono"
        );
    }

    const BUILTIN: [bool; 2] = [true, false];

    fn solid(skin: Skin, ground: Ground) -> Rgb {
        to_rgb(skin.ground(ground))
    }

    #[test]
    fn playback_inks_read_on_the_viewer_footer_and_buttons() {
        use crate::design::{ButtonStyle, button_colors};
        let custom = Skin::from_theme(&omarchy_theme("gruvbox"));
        for skin in [Skin::new(true), Skin::new(false), custom] {
            let ground = Ground::Raised;
            let footer = skin.ground(ground);
            let check = |ink, fill| {
                let ratio = to_rgb(ink).contrast_ratio(to_rgb(fill));
                assert!(ratio >= 4.5, "{ratio}:1");
            };
            check(skin.ink(Ink::Muted, footer), footer);
            for style in [ButtonStyle::Quiet, ButtonStyle::Neutral] {
                let colors = button_colors(style, false, true, skin, ground);
                check(
                    colors.ink,
                    if colors.fill.a == 0. {
                        footer
                    } else {
                        colors.fill
                    },
                );
                check(colors.hover_ink, colors.hover);
            }
            assert!(to_rgb(skin.focus_ring(ground)).contrast_ratio(to_rgb(footer)) >= 3.);
        }
    }

    /// Every ink the interface can draw on `fill`, with the label of the one that failed.
    fn assert_inks_read_on(skin: Skin, fill: Hsla, what: &str) {
        let fill_rgb = to_rgb(fill);
        for ink in Ink::ALL {
            let ratio = to_rgb(skin.ink(ink, fill)).contrast_ratio(fill_rgb);
            assert!(ratio >= 4.5, "{ink:?} on {what} is {ratio:.2}:1");
        }
        for tone in Tone::ALL {
            let ratio = to_rgb(skin.tone_ink(tone, fill)).contrast_ratio(fill_rgb);
            assert!(ratio >= 4.5, "{tone:?} ink on {what} is {ratio:.2}:1");
        }
    }

    #[test]
    fn hsla_round_trips_every_eight_bit_colour_it_is_asked_to_hold() {
        for r in (0..=255u32).step_by(5) {
            for g in (0..=255u32).step_by(5) {
                for b in 0..=255u32 {
                    let rgb = Rgb(r as u8, g as u8, b as u8);
                    assert_eq!(to_rgb(c(rgb)), rgb);
                }
            }
        }
    }

    #[test]
    fn excerpt_inks_read_on_lines_and_changed_words() {
        for skin in [Skin::new(true), Skin::new(false)] {
            for fill in [
                skin.base,
                skin.added,
                skin.removed,
                skin.added_word,
                skin.removed_word,
            ] {
                assert_inks_read_on(skin, fill, "excerpt");
                for token in Token::ALL {
                    let ink = skin.token_ink(token, fill);
                    assert!(
                        to_rgb(ink).contrast_ratio(to_rgb(fill)) >= READ_RATIO,
                        "{token:?} on {fill:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn inks_read_on_every_ground() {
        for dark in BUILTIN {
            let skin = Skin::new(dark);
            for ground in Ground::ALL {
                assert_inks_read_on(
                    skin,
                    skin.ground(ground),
                    &format!("{ground:?} (dark {dark})"),
                );
            }
        }
    }

    #[test]
    fn inks_read_on_controls_and_their_hover() {
        for dark in BUILTIN {
            let skin = Skin::new(dark);
            for ground in Ground::ALL {
                for (fill, name) in [
                    (skin.control(ground), "control"),
                    (skin.control_hover(ground), "control hover"),
                ] {
                    assert_inks_read_on(skin, fill, &format!("{name} on {ground:?} (dark {dark})"));
                }
            }
        }
    }

    #[test]
    fn inks_read_on_tints_and_their_hover() {
        for dark in BUILTIN {
            let skin = Skin::new(dark);
            for ground in [Ground::Surface, Ground::Raised] {
                for tone in Tone::ALL {
                    for (fill, name) in [
                        (skin.tint(tone, ground), "tint"),
                        (skin.tint_hover(tone, ground), "tint hover"),
                    ] {
                        assert_inks_read_on(
                            skin,
                            fill,
                            &format!("{tone:?} {name} on {ground:?} (dark {dark})"),
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn text_on_an_accent_fill_reads() {
        for dark in BUILTIN {
            let skin = Skin::new(dark);
            let ratio = to_rgb(skin.on_accent()).contrast_ratio(to_rgb(skin.accent));
            assert!(ratio >= 4.5, "on_accent is {ratio:.2}:1 (dark {dark})");
        }
    }

    #[test]
    fn text_on_a_hovered_accent_fill_reads_at_least_as_well() {
        for dark in BUILTIN {
            let skin = Skin::new(dark);
            let on = to_rgb(skin.on_accent());
            let rest = on.contrast_ratio(to_rgb(skin.accent));
            let hover = on.contrast_ratio(to_rgb(skin.accent_hover()));
            assert!(hover >= rest, "{hover:.2} < {rest:.2} (dark {dark})");
            assert_ne!(skin.accent_hover(), skin.accent);
        }
    }

    #[test]
    fn on_picks_the_skins_darkest_or_lightest_ink() {
        for dark in BUILTIN {
            let skin = Skin::new(dark);
            let spec = SkinSpec::builtin(if dark { Mode::Dark } else { Mode::Light });
            let (lightest, darkest) = if dark {
                (spec.text, spec.base)
            } else {
                (spec.base, spec.text)
            };
            assert_eq!(
                to_rgb(skin.on(skin.base)),
                if dark { lightest } else { darkest }
            );
            assert_eq!(to_rgb(skin.on(c(Rgb(255, 255, 255)))), darkest);
            assert_eq!(to_rgb(skin.on(c(Rgb(0, 0, 0)))), lightest);
        }
    }

    #[test]
    fn comparison_controls_contrast_with_their_actual_fills() {
        let check = |ink, fill, minimum| {
            let ratio = to_rgb(ink).contrast_ratio(to_rgb(fill));
            assert!(ratio >= minimum, "{ink:?} on {fill:?} is {ratio}:1");
        };
        let mut spec = SkinSpec::builtin(Mode::Dark);
        spec.accent = Rgb(116, 116, 116);
        let custom = Skin::build(&spec, true, |t| spec.token(t));
        assert!(to_rgb(custom.on_accent()).contrast_ratio(spec.accent) < READ_RATIO);
        for skin in [Skin::new(true), Skin::new(false), custom] {
            for ground in [Ground::Raised, Ground::Base] {
                let fill = skin.ground(ground);
                check(skin.ink(Ink::Text, fill), fill, 4.5);
                check(skin.ink(Ink::Muted, fill), fill, 4.5);
                check(skin.focus_ring(ground), fill, 3.);
            }
            for chosen in [false, true] {
                let colors = crate::design::segment_colors(chosen, skin, Ground::Base);
                let fill = colors.fill.unwrap_or_else(|| skin.control(Ground::Base));
                check(colors.ink, fill, 4.5);
                check(colors.hover_ink, colors.hover.unwrap_or(fill), 4.5);
            }
        }
    }

    #[test]
    fn evidence_sources_and_pair_labels_contrast_with_their_actual_fills() {
        let custom = |selection: &str| {
            let palette = include_str!("../../core/tests/fixtures/themes/gruvbox/colors.toml")
                .replace("#504945", selection);
            let palette = diffz_core::palette::Palette::parse(&palette).unwrap();
            Skin::from_theme(&Theme::from_palette(palette))
        };
        let mid = custom("#6c6c6c");
        assert_eq!(to_rgb(mid.raised), Rgb(108, 108, 108));
        assert_eq!(
            to_rgb(mid.tint(Tone::Accent, Ground::Raised)),
            Rgb(111, 119, 117)
        );
        let custom = custom("#69615c");
        assert_eq!(to_rgb(custom.raised), Rgb(105, 97, 92));
        for (dark, skin) in [
            (false, Skin::new(false)),
            (true, Skin::new(true)),
            (true, custom),
            (true, mid),
        ] {
            let check = |ink, fill, min| {
                let ratio = to_rgb(ink).contrast_ratio(to_rgb(fill));
                eprintln!(
                    "dark={dark} {:?} on {:?}: {ratio:.2}:1",
                    to_rgb(ink),
                    to_rgb(fill)
                );
                assert!(ratio >= min);
            };
            for (i, source) in crate::review_panels::evidence_rows(skin)
                .into_iter()
                .enumerate()
            {
                let row = source.colors();
                let rest = row.fill.unwrap_or(skin.raised);
                let hover = row.hover.unwrap();
                let (title, detail) = source.resting_labels(row);
                eprintln!("source {i}: rest/focus then hover");
                check(title, rest, 4.5);
                check(detail, rest, 4.5);
                check(row.title, hover, 4.5);
                check(row.detail, hover, 4.5);
                if skin.raised == Skin::new(dark).raised {
                    assert_eq!((title, detail), (row.title, row.detail));
                    assert_ne!(title, detail);
                }
            }
            use crate::design::{ButtonStyle, button_colors};
            for style in [ButtonStyle::Quiet, ButtonStyle::Neutral] {
                let button = button_colors(style, false, true, skin, Ground::Base);
                let fill = if style == ButtonStyle::Quiet {
                    skin.base
                } else {
                    button.fill
                };
                check(button.ink, fill, 4.5);
                check(button.hover_ink, button.hover, 4.5);
            }
            for ground in Ground::ALL {
                let fill = skin.ground(ground);
                check(skin.ink(Ink::Text, fill), fill, 4.5);
                check(skin.ink(Ink::Muted, fill), fill, 4.5);
                check(skin.focus_ring(ground), fill, 3.);
            }
        }
    }

    #[test]
    fn description_captions_load_and_rings_contrast_with_their_actual_fills() {
        use crate::design::{ButtonStyle, button_colors};
        let mut spec = SkinSpec::builtin(Mode::Dark);
        spec.raised = Rgb(116, 116, 116);
        spec.muted = spec.raised;
        spec.accent = spec.raised;
        let custom = Skin::build(&spec, true, |t| spec.token(t));
        for (palette, skin) in [
            ("light", Skin::new(false)),
            ("dark", Skin::new(true)),
            ("custom", custom),
        ] {
            let base = skin.ground(Ground::Base);
            let load = button_colors(ButtonStyle::Quiet, false, true, skin, Ground::Base);
            let raised = skin.ground(Ground::Raised);
            let chip = skin.control(Ground::Raised);
            let open = button_colors(ButtonStyle::Quiet, false, true, skin, Ground::Raised);
            for (role, ink, fill) in [
                ("caption", skin.ink(Ink::Muted, base), base),
                ("Load", load.ink, base),
                ("hover", load.hover_ink, load.hover),
                ("video name", skin.ink(Ink::Text, raised), raised),
                ("Video", skin.ink(Ink::Muted, chip), chip),
                ("Open in Browser", open.ink, raised),
                ("Open in Browser hover", open.hover_ink, open.hover),
            ] {
                let ratio = to_rgb(ink).contrast_ratio(to_rgb(fill));
                eprintln!("{palette} {role}: {ratio:.2}:1");
                assert!(ratio >= 4.5);
            }
            for ground in [Ground::Base, Ground::Surface, Ground::Raised] {
                let ratio =
                    to_rgb(skin.focus_ring(ground)).contrast_ratio(to_rgb(skin.ground(ground)));
                eprintln!("{palette} ring on {ground:?}: {ratio:.2}:1");
                assert!(ratio >= 3.);
            }
        }
    }

    #[test]
    fn splitter_edges_contrast_with_the_panel_and_the_page() {
        let mut spec = SkinSpec::builtin(Mode::Dark);
        spec.base = Rgb(16, 16, 16);
        spec.surface = Rgb(48, 48, 48);
        spec.accent = Rgb(96, 96, 96);
        let custom = Skin::build(&spec, true, |t| spec.token(t));
        assert!(spec.accent.contrast_ratio(spec.base) >= 3.);
        assert!(spec.accent.contrast_ratio(spec.surface) < 3.);
        for skin in [Skin::new(true), Skin::new(false), custom] {
            for panel_left in [true, false] {
                let ring = crate::design::splitter_ring(skin, panel_left);
                for left in [true, false] {
                    let edge = ring
                        .iter()
                        .filter(|s| (s.offset.x < gpui_kit::px(0.)) == left)
                        .max_by_key(|s| s.offset.x.abs())
                        .unwrap();
                    let fill = if left == panel_left {
                        skin.surface
                    } else {
                        skin.base
                    };
                    assert!(to_rgb(edge.color).contrast_ratio(to_rgb(fill)) >= 3.);
                }
            }
        }
    }

    #[test]
    fn the_focus_ring_is_seen_on_every_ground_and_tint() {
        for dark in BUILTIN {
            let skin = Skin::new(dark);
            for ground in Ground::ALL {
                let ratio = to_rgb(skin.focus_ring(ground)).contrast_ratio(solid(skin, ground));
                assert!(
                    ratio >= 3.0,
                    "ring on {ground:?} is {ratio:.2}:1 (dark {dark})"
                );
            }
            for ground in [Ground::Surface, Ground::Raised] {
                for tone in Tone::ALL {
                    for fill in [skin.tint(tone, ground), skin.tint_hover(tone, ground)] {
                        let ratio = to_rgb(skin.focus_ring_on(fill)).contrast_ratio(to_rgb(fill));
                        assert!(
                            ratio >= 3.0,
                            "ring on {tone:?} tint is {ratio:.2}:1 (dark {dark})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn faint_is_muted_where_muted_has_no_room_to_dim() {
        let light = Skin::new(false);
        let dark = Skin::new(true);
        for ground in Ground::ALL {
            let fill = light.ground(ground);
            assert_eq!(
                light.ink(Ink::Faint, fill),
                light.ink(Ink::Muted, fill),
                "light {ground:?}"
            );
            let fill = dark.ground(ground);
            assert_ne!(
                dark.ink(Ink::Faint, fill),
                dark.ink(Ink::Muted, fill),
                "dark {ground:?}"
            );
        }
    }

    #[test]
    fn faint_never_dims_past_forty_percent() {
        // White on black reads at 4.5:1 well past a 40% dim (about 50% still passes), so
        // only the cap stops the walk.
        let theme = Theme::parse(
            "[skin]\nbase = \"#000000\"\nsurface = \"#000000\"\nraised = \"#000000\"\n\
             text = \"#ffffff\"\nmuted = \"#ffffff\"\n",
            std::path::Path::new("."),
        )
        .unwrap();
        let skin = Skin::from_theme(&theme);
        let fill = skin.ground(Ground::Base);
        let muted = to_rgb(skin.ink(Ink::Muted, fill));
        assert_eq!(muted, Rgb(255, 255, 255));
        let past_the_cap = muted.mix(to_rgb(fill), 0.5);
        assert!(
            past_the_cap.contrast_ratio(to_rgb(fill)) >= 4.5,
            "the fixture must leave room past the cap"
        );
        assert_eq!(
            to_rgb(skin.ink(Ink::Faint, fill)),
            muted.mix(to_rgb(fill), 0.4)
        );
    }

    #[test]
    fn control_and_tint_fills_are_the_documented_mixes_over_the_ground() {
        let dark = Skin::new(true);
        let spec = SkinSpec::builtin(Mode::Dark);
        let ground = spec.surface;
        assert_eq!(
            to_rgb(dark.control(Ground::Surface)),
            Rgb::composite(ground, spec.text, 0.08)
        );
        assert_eq!(
            to_rgb(dark.control_hover(Ground::Surface)),
            Rgb::composite(ground, spec.text, 0.13)
        );
        assert_eq!(
            to_rgb(dark.tint(Tone::Ok, Ground::Surface)),
            Rgb::composite(ground, spec.positive, 0.16)
        );
        assert_eq!(
            to_rgb(dark.tint_hover(Tone::Warn, Ground::Surface)),
            Rgb::composite(ground, spec.warning, 0.24)
        );
        assert_eq!(
            to_rgb(dark.tint_border(Tone::Danger, Ground::Surface)),
            Rgb::composite(ground, spec.negative, 0.35)
        );
        assert_eq!(
            to_rgb(dark.tint(Tone::Accent, Ground::Surface)),
            Rgb::composite(ground, spec.accent, 0.16)
        );

        let light = Skin::new(false);
        let spec = SkinSpec::builtin(Mode::Light);
        assert_eq!(
            to_rgb(light.control(Ground::Raised)),
            Rgb::composite(spec.raised, spec.text, 0.06)
        );
        assert_eq!(
            to_rgb(light.control_hover(Ground::Raised)),
            Rgb::composite(spec.raised, spec.text, 0.11)
        );
    }

    #[test]
    fn syntax_comment_colour_is_the_raw_muted_theme_colour() {
        for (dark, muted) in [
            (true, Rgb(0x9b, 0xa5, 0xb5)),
            (false, Rgb(0x5a, 0x68, 0x7a)),
        ] {
            let skin = Skin::new(dark);
            assert_eq!(skin.token(Token::Comment), c(muted));
            assert_eq!(skin.token(Token::Punctuation), c(muted));
            assert_eq!(skin.token(Token::Comment), skin.muted);
        }
    }

    fn omarchy_theme(name: &str) -> Theme {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../core/tests/fixtures/themes")
            .join(name);
        let palette = diffz_core::palette::Palette::load(&path).unwrap();
        Theme::from_palette(palette)
    }

    #[test]
    fn inks_derived_from_an_omarchy_palette_read() {
        for name in ["tokyo-night", "gruvbox", "catppuccin-latte"] {
            let skin = Skin::from_theme(&omarchy_theme(name));
            for ground in Ground::ALL {
                assert_inks_read_on(skin, skin.ground(ground), &format!("{name} {ground:?}"));
            }
            for ground in [Ground::Surface, Ground::Raised] {
                for tone in Tone::ALL {
                    assert_inks_read_on(
                        skin,
                        skin.tint(tone, ground),
                        &format!("{name} {tone:?} tint on {ground:?}"),
                    );
                }
            }
        }
    }

    #[test]
    fn a_low_contrast_theme_keeps_its_own_keys() {
        let theme = Theme::parse(
            "[skin]\nbase = \"#808080\"\nsurface = \"#858585\"\nraised = \"#8a8a8a\"\n\
             text = \"#8c8c8c\"\nmuted = \"#868686\"\n",
            std::path::Path::new("."),
        )
        .unwrap();
        let skin = Skin::from_theme(&theme);
        assert_eq!(skin.text, c(Rgb(0x8c, 0x8c, 0x8c)));
        assert_eq!(skin.muted, c(Rgb(0x86, 0x86, 0x86)));
        assert_eq!(skin.surface, c(Rgb(0x85, 0x85, 0x85)));
        assert_eq!(theme.skin.text, Rgb(0x8c, 0x8c, 0x8c));
        assert_eq!(skin.token(Token::Comment), skin.muted);
        // The theme's own text is not repaired, but the ink drawn from it is solved, and when
        // the skin's own extremes cannot reach 4.5:1 the walk ends at pure black or white.
        let surface = skin.ground(Ground::Surface);
        let solved = to_rgb(skin.ink(Ink::Text, surface)).contrast_ratio(to_rgb(surface));
        let raw = theme.skin.text.contrast_ratio(theme.skin.surface);
        assert!(
            raw < 4.5,
            "the fixture must start below 4.5:1, not {raw:.2}:1"
        );
        assert!(solved >= 4.5, "the derived ink is {solved:.2}:1");
    }
}
