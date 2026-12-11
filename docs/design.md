# Design

diffz is for reading a change and deciding about it. The diff is the content. Everything
around it, from the file list to the thread panels, should read quickly, stay out of the
way and look like one program.

This page is the contract for interface code in `crates/ui`. The tokens and helpers live in
`crates/ui/src/design/`, the derived colours in `crates/ui/src/theme.rs`.

## Rules

1. Style text through `design`. Pick a role with `.ty(Role::…)`; do not set a size, weight or
   line height by hand. `.mono()` swaps the family for the code font and nothing else.
2. Take colours from `Skin`. Never draw text with a raw theme colour on a fill it was not
   solved for; ask `skin.ink(…)` or `skin.tone_ink(…)` for the fill the text sits on.
3. Fills are derived, not faded. Use `control`, `tint` and their hover and border forms. Do not
   apply `.opacity(…)` to a skin colour to make a fill.
4. Spacing, radii, heights, icon sizes and shadows come from `design`. A value that is not
   there is added there first, with its reason.
5. Syntax highlighting and the diff read the theme's raw colours, including raw `muted` for
   comments. Derived inks are for the interface around the diff.
6. A change that moves pixels comes with matched before and after screenshots.

`crates/ui/tests/design_debt.rs` enforces the first four for new code. It counts the one-off
patterns per file against `crates/ui/design-debt.toml`. The counts only go down.

## Grounds and inks

Three grounds, from the page outward: `Base`, `Surface`, `Raised`. The skin's `base`,
`surface` and `raised` colours fill them.

Three inks, from strongest to weakest: `Text`, `Muted`, `Faint`. One value of each cannot be
readable everywhere: an ink that reads on `surface` can fall short on `raised` or on a tint
over it. So an ink is solved against the fill it is drawn on:

- `ink(Text | Muted, fill)` is the theme colour, moved toward the skin's darkest or lightest
  ink until it reaches 4.5:1 on `fill`. A colour that already reads is not moved.
- `ink(Faint, fill)` is `muted` dimmed toward the fill in tenths, up to 40%, for as long as
  4.5:1 holds. Where `muted` has no room to dim, it equals `Muted`. On the built-in light
  `surface` it does; on the dark one it does not.
- `tone_ink(tone, fill)` does the same for `accent`, `positive`, `warning` and `negative`.
- `on(fill)` is the skin's darkest or lightest ink, whichever has more contrast on `fill`.
  `on_accent()` is that for `accent`. The darkest and lightest are the skin's `base` and `text`.
- When the skin's own extreme cannot reach the ratio, as on a mid-tone fill, the ink is
  moved toward whichever of pure black and white has more contrast there instead, so every
  solved ink reads at 4.5:1.
- `focus_ring(ground)` and `focus_ring_on(fill)` solve `accent` to 3:1.

Fills:

- `control(ground)` and `control_hover(ground)` are the text colour at 8% and 13% over the
  ground in dark skins, 6% and 11% in light skins, composited to one opaque colour.
- `tint(tone, ground)` is the tone at 16%, `tint_hover` at 24% and `tint_border` at 35%. The
  tones are `Accent`, `Ok`, `Warn` and `Danger`.

Fills are opaque so that a ratio can be computed against them.

## Type roles

| Role            | Size / line | Weight   | Use                                  |
| --------------- | ----------- | -------- | ------------------------------------ |
| `Title`         | 14 / 20     | Semibold | the name of a screen or a sheet      |
| `Heading`       | 13 / 20     | Semibold | a section                            |
| `Body`          | 13 / 20     | Regular  | running text                         |
| `BodyMedium`    | 13 / 20     | Medium   | a row's primary line                 |
| `Control`       | 12 / 16     | Medium   | buttons, tabs, menu items            |
| `Caption`       | 11 / 16     | Regular  | secondary lines, counts, timestamps  |
| `CaptionStrong` | 11 / 16     | Semibold | a label over a group                 |
| `Keycap`        | 10 / 12     | Medium   | a keyboard shortcut                  |

Emphasis comes from the role's weight and colour, not from capitals. Labels painted inside
the diff follow the code font: `diff_label_size` is one point under it and
`diff_glyph_size` two.

## Spacing, shape and size

- Spacing: 2, 4, 6, 8, 12, 16, 20.
- Radii: 5, 7, 10, 12 and full.
- Minimum heights: row 28, two-line row 44, control 26, field 28, segment 22, segment track
  28, keycap 18, bar 36. The toggle is 36 by 20.
- Icons: 16, and 13 beside small text.
- Shadows: a floating card is two layers, 0/12/32 at 40% and 0/1/3 at 25%. A sheet is one,
  0/16/40 at 48%.

## Three ways to mark a row

- **Cursor** is where the keyboard acts. It is the `control_hover` fill, plus the focus ring
  when the surface has focus. It never uses the accent fill.
- **Current** is what the view is showing: the open file, the active tab. It is the accent
  `tint` with `Text` ink.
- **Chosen** is what the user has marked for an action. It is a check in the accent `tone_ink`
  with no fill, so a row can be chosen and current and under the cursor at once.

## Where the pieces came from

The contrast maths and the solved inks are ported from rex-ox at commit 049eea12:

- `Rgb::luminance`, `Rgb::contrast_ratio`: `crates/gui/src/themes.rs` (`luminance`,
  `contrast_ratio`).
- `Rgb::mix` stepping, `Rgb::step_until`: `crates/gui/src/contrast.rs` (`readable`).
- `Skin::on`, `Skin::on_accent`: `crates/gui/src/theme.rs` (`on_color`, `ink_on`,
  `on_accent`).
- `Skin::focus_ring`: the 3:1 solver in `crates/gui/src/text_field_chrome.rs`
  (`field_focus_ring`).

Where diffz differs: inks and rings step toward the skin's own darkest or lightest ink before
pure black or white, where rex-ox steps toward fixed black or white.
