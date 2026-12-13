# Themes

Palettes in Omarchy's `colors.toml` format drive diffz. They colour the
semantic skin tokens of the diff view; they also feed the gpui-component
widget palette. A `theme.toml` can extend a palette and override any skin
colour or syntax token. The picker panel shows every available theme, and the
theme files in use reload as you edit them.

## File icons

Open **Appearance…** from the palette button in the status bar. Under
**Use color for file icons**, choose **Always**, **Selected** or **Never**.
**Selected** uses colour for the current file and the file under the pointer,
except on the solid keyboard cursor. A missing or unknown value defaults to
**Selected**. Click a choice or move with Up and Down and press Enter or
Space. Scrolling does not change which choice the keys apply. Esc closes
the picker without changing the setting. The choice applies to
all reviews and stays the same when you switch themes.

## Selecting a palette

Choose **Omarchy current theme** in **Appearance…** or launch with
`diffz --theme current change.patch`. This reads
`~/.local/state/omarchy/current/theme/colors.toml`. The choice is saved;
Omarchy colors are opt-in, not automatically selected on first launch.
The app checks the active file's modification time every two seconds.
A named theme or `--theme /path/to/theme-folder` works on other desktops too;
the path may also name a `theme.toml` or `colors.toml` directly.

## `colors.toml` format

A theme is either a directory containing `colors.toml` or the `colors.toml`
file itself, addressed by path. Every key holds one `#rrggbb` colour, and
`mode` says either `"dark"` or `"light"`, with anything else counted as dark.
Keys that are not recognised are ignored; comments (`#`) and blank lines cause
no trouble.

Canonical keys, listed in the order the spec defines:

```toml
accent
selection
muted

background
dark_background
darker_background
lighter_background

foreground
dark_foreground
light_foreground
bright_foreground

red
yellow
orange
green
cyan
blue
magenta
brown

bright_red
bright_yellow
bright_green
bright_cyan
bright_blue
bright_magenta
```

Every one of the 25 keys must be present. When a key is missing or a value is
malformed, the error message lists each one, like
`missing: red, green; bad value for accent: "#12"`.

### Legacy aliases

You can use each alias in place of its canonical key. If both spellings show
up, in any order, the canonical one wins:

| Alias       | Canonical           |
| ----------- | ------------------- |
| `bg`        | `background`        |
| `fg`        | `foreground`        |
| `dark_bg`   | `dark_background`   |
| `darker_bg` | `darker_background` |
| `lighter_bg`| `lighter_background`|
| `dark_fg`   | `dark_foreground`   |
| `light_fg`  | `light_foreground`  |
| `bright_fg` | `bright_foreground` |

## `theme.toml`

A theme folder may hold a `theme.toml`, which wins over a `colors.toml` in the
same folder. It reads a subset of TOML: two top-level keys, a `[skin]` table
and a `[syntax]` table, each entry a quoted `#rrggbb` colour.

```toml
extends = "colors.toml"   # a palette, relative to this file
mode = "dark"             # "dark" or "light"

[skin]
added = "#18332a"
removed_word = "#703845"

[syntax]
comment = "#7f8c98"
string = "#a3d9a5"
```

- `extends` is optional. Its palette sets every skin colour through the
  mapping below and colours the widgets. Without it, the skin starts from the
  built-in dark or light colours and the widgets keep their built-in theme.
- `mode` defaults to the palette's mode, or dark.
- `[skin]` takes any skin token from the table below. `[syntax]` takes any of
  `keyword`, `function`, `type`, `string`, `number`, `comment`, `property`,
  `constant`, `operator`, `punctuation`, `variable`, `parameter`,
  `attribute`, `namespace`, `label` and `embedded`; a token left out keeps its
  colour from the syntax mapping below.
- Unknown keys and sections are ignored, and the status line lists them. A
  malformed colour is an error that names the key.
- diffz watches the `theme.toml` and the palette it extends; saving either
  reloads the theme.

## Skin mapping

A `Palette` becomes a `Skin` for the diff view plus the chrome around it:

| Skin token             | Source                    |
| ---------------------- | ------------------------- |
| `base`                 | `background`              |
| `surface`              | `lighter_background`      |
| `raised`               | `selection`               |
| `text`                 | `foreground`              |
| `muted`                | `dark_foreground`         |
| `border`               | `muted`                   |
| `accent`               | `accent`                  |
| `selection`            | `selection`               |
| `positive`             | `green`                   |
| `negative`             | `red`                     |
| `warning`              | `yellow`                  |
| `function`             | `magenta`                 |
| `symbol`               | `cyan`                    |
| `added`                | `background`.mix(`green`, 0.18)  |
| `removed`              | `background`.mix(`red`, 0.18)    |
| `added_word`           | `background`.mix(`green`, 0.40)  |
| `removed_word`         | `background`.mix(`red`, 0.40)    |

## Syntax mapping

Without a `[syntax]` override, each token takes a skin colour:

| Syntax tokens                                            | Skin token |
| -------------------------------------------------------- | ---------- |
| `keyword`, `operator`                                    | `accent`   |
| `function`                                               | `function` |
| `type`, `namespace`, `attribute`, `label`, `property`    | `symbol`   |
| `string`                                                 | `positive` |
| `number`, `constant`                                     | `warning`  |
| `comment`, `punctuation`                                 | `muted`    |
| `variable`, `parameter`, `embedded`                      | `text`     |

## Widget mapping

The same palette also fills the gpui-component widget theme
(`ThemeConfig.colors`):

| Widget token             | Source                                   |
| ------------------------ | ---------------------------------------- |
| `background`             | `background`                             |
| `foreground`             | `foreground`                             |
| `border`                 | `muted`                                  |
| `muted`                  | `lighter_background`                     |
| `muted_foreground`       | `dark_foreground`                        |
| `accent`                 | `selection`                              |
| `accent_foreground`      | `foreground`                             |
| `primary`                | `accent`                                 |
| `primary_foreground`     | `background`                             |
| `primary_hover`          | `accent`.mix(`foreground`, 0.15)         |
| `primary_active`         | `accent`.mix(`background`, 0.15)         |
| `secondary`              | `lighter_background`                     |
| `secondary_foreground`   | `foreground`                             |
| `secondary_hover`        | `selection`                              |
| `secondary_active`       | `muted`                                  |
| `input`                  | `muted`                                  |
| `ring`                   | `accent`                                 |
| `selection`              | `selection`                              |
| `popover`                | `dark_background`                        |
| `popover_foreground`     | `foreground`                             |
| `list`                   | `background`                             |
| `list_hover`             | `lighter_background`                     |
| `list_active`            | `selection`                              |
| `list_active_border`     | `accent`                                 |
| `sidebar`                | `dark_background`                        |
| `sidebar_foreground`     | `foreground`                             |
| `sidebar_border`         | `muted`                                  |
| `sidebar_accent`         | `selection`                              |
| `sidebar_primary`        | `accent`                                 |
| `button`                 | `lighter_background`                     |
| `button_hover`           | `selection`                              |
| `button_active`          | `muted`                                  |
| `button_foreground`      | `foreground`                             |
| `button_primary`         | `accent`                                 |
| `button_primary_foreground` | `background`                          |
| `scrollbar`              | `background`                             |
| `scrollbar_thumb`        | `muted`                                  |
| `scrollbar_thumb_hover`  | `dark_foreground`                        |
| `link`                   | `blue`                                   |
| `caret`                  | `bright_foreground`                      |
| `success`                | `green`                                  |
| `warning`                | `yellow`                                 |
| `danger`                 | `red`                                    |
| `info`                   | `blue`                                   |

Widget tokens not listed here stay unset and inherit the gpui-component
fallback instead.

## Derived interface colours

The skin holds the colours a theme sets. The interface around the diff also
needs colours no theme sets, so they are derived from the skin, per fill, when
the interface draws:

| Role                       | Derived as                                      |
| -------------------------- | ----------------------------------------------- |
| `control`, `control_hover` | `text` at 8% and 13% over the ground (6% and 11% in a light skin) |
| `tint`, hover, border      | a tone colour at 16%, 24% and 35% over the ground |
| `ink(Text)`, `ink(Muted)`  | `text` or `muted`, moved until it reads at 4.5:1 on its fill |
| `ink(Faint)`               | `muted` dimmed toward the fill by up to 40% while 4.5:1 holds |
| `tone_ink`                 | `accent`, `positive`, `warning` or `negative`, solved the same way |
| `on`, `on_accent`          | the skin's darkest or lightest ink with more contrast |
| `focus_ring`               | `accent`, solved to 3:1                          |

The tones are `accent`, `positive`, `warning` and `negative`. A ground is
`base`, `surface` or `raised`. Syntax highlighting and the diff read the skin
and syntax colours as written, including `muted` for comments.

Custom themes keep every key they set, and diffz never rewrites a theme's
keys. A theme whose `text` fails on its own `surface` is not repaired: the
diff and anything drawn with the raw `text` colour keep that contrast.

Only the derived inks are solved, so a theme with a pale `muted` still gets
readable secondary text. A solved ink moves toward the skin's own darkest or
lightest ink first. When that cannot reach 4.5:1 on a fill, as on a mid-tone
`raised` or a tint over it, it moves toward pure black or white instead, so an
interface ink on such a theme can be a colour the theme does not contain. `on`
and `on_accent` always return one of the skin's own inks.
