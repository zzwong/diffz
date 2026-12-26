# Design

diffz is where a reviewer decides whether a change should land. The reviewer
asks three questions, and every surface serves one of them:

- What changed? The diff, the file tree, lenses and commits.
- What was it meant to do? The description, intent, commit messages and
  sessions.
- What shows it works? Checks, screenshots, findings and attachments.

The diff is the content. Everything around it, from the file list to the
thread panels, should read quickly, stay out of the way and look like one
program.

This page is the contract for interface code in `crates/ui`. The tokens and
helpers live in `crates/ui/src/design/`, the derived colours in
`crates/ui/src/theme.rs`.

## Rules

Each rule can be checked by reading the code or the screen.

1. Style text through `design`. Pick a role with `.ty(Role::…)`; do not set a
   size, weight or line height by hand. `.mono()` swaps the family for the
   code font and nothing else.
2. Five chrome sizes. Text a user reads is 13 px or 11 px. 12 px appears
   only on controls, 10 px only inside keycaps and 14 px only on a title.
   Code and rendered Markdown are content and have their own styles.
3. Hierarchy is ink, then weight, then size. There are three inks: `Text`,
   `Muted` and `Faint`. Semibold means a heading or the current item. Medium
   means pressable and is never the only signal, because a font without a
   500 face draws it as Regular. Bold means a search match.
4. Accent means "here". A solid accent fill is the keyboard cursor, the
   chosen segment or the primary action. An accent tint is the item the
   main view shows. Accent text is a link or a match. Accent never
   decorates.
5. State colours mean state. `positive`, `warning` and `negative` appear only
   when something passed, needs attention or failed. A neutral fact is
   `Muted`. State is also said in words or in shape.
6. One look per job: one selection look per kind of list, one keycap, one
   card, one overlay frame, one notice, one field. A change that needs a
   new look adds it to `design/` first.
7. Take colours from `Skin`. Never draw text with a raw theme colour on a
   fill it was not solved for; ask `skin.ink(…)` or `skin.tone_ink(…)` for
   the fill the text sits on.
8. Fills are derived, not faded. Use `control`, `tint` and their hover and
   border forms. Do not apply `.opacity(…)` to a skin colour to make a fill.
9. Spacing, radii, heights, icon sizes and shadows come from `design`. A
   value that is not there is added there first, with its reason.
10. Syntax highlighting and the diff read the theme's raw colours, including
    raw `muted` for comments. Derived inks are for the interface around the
    diff.
11. Copy: actions are Title Case and end in "…" when they ask for more
    input. Labels are sentence case. No UPPERCASE labels. A count agrees with
    its number ("1 match", "2 matches"; `diffz_core::plural::count`). A sentence
    ends in a period. An arrow in text uses the shared icon in `glyphs.rs`.
12. A change that moves pixels comes with matched before and after
    screenshots.

`crates/ui/tests/design_debt.rs` enforces rules 1, 7, 8 and 9 for new code.
It counts the one-off patterns per file against
`crates/ui/design-debt.toml`. The counts only go down.

## Grounds and inks

Three grounds, from the page outward: `Base`, `Surface`, `Raised`. The skin's
`base`, `surface` and `raised` colours fill them.

Three inks, from strongest to weakest: `Text`, `Muted`, `Faint`. One value of
each cannot be readable everywhere: an ink that reads on `surface` can fall
short on `raised` or on a tint over it. So an ink is solved against the fill
it is drawn on:

- `ink(Text | Muted, fill)` is the theme colour, moved toward the skin's
  darkest or lightest ink until it reaches 4.5:1 on `fill`. A colour that
  already reads is not moved.
- `ink(Faint, fill)` is `muted` dimmed toward the fill in tenths, up to 40%,
  for as long as 4.5:1 holds. Where `muted` has no room to dim, it equals
  `Muted`. On the built-in light skin it does on every ground. On the dark
  skin it dims by 20% on `Base` and `Surface` and by 10% on `Raised`.
- `tone_ink(tone, fill)` does the same for `accent`, `positive`, `warning` and
  `negative`.
- `on(fill)` is the skin's darkest or lightest ink, whichever has more
  contrast on `fill`. `on_accent()` is that for `accent`. The darkest and
  lightest are the skin's `base` and `text`.
- When the skin's own extreme cannot reach the ratio, as on a mid-tone fill,
  the ink is moved toward whichever of pure black and white has more
  contrast there instead, so every solved ink reads at 4.5:1. On such a
  theme an interface ink can be a colour the theme does not contain.
  `on` and `on_accent` always return the skin's own inks.
- `focus_ring(ground)` and `focus_ring_on(fill)` solve `accent` to 3:1.

Fills:

- `control(ground)` and `control_hover(ground)` are the text colour at 8% and
  13% over the ground in dark skins, 6% and 11% in light skins, composited
  to one opaque colour.
- `tint(tone, ground)` is the tone at 16%, `tint_hover` at 24% and
  `tint_border` at 35%. The tones are `Accent`, `Ok`, `Warn` and `Danger`.

Fills are opaque so that a ratio can be computed against them.

## Type roles

| Role            | Size / line | Weight   | Use                                                  |
| --------------- | ----------- | -------- | ---------------------------------------------------- |
| `Title`         | 14 / 20     | Semibold | overlay, panel and review titles                     |
| `Heading`       | 13 / 20     | Semibold | a section heading, a card title, an author name, the current row |
| `Body`          | 13 / 20     | Regular  | row labels, prose, inputs, menu text                 |
| `BodyMedium`    | 13 / 20     | Medium   | titles of rows you pick, as in the palette and pickers |
| `Control`       | 12 / 16     | Medium   | buttons, segments, popup triggers                    |
| `Caption`       | 11 / 16     | Regular  | subtitles, metadata, timestamps, hints, counts       |
| `CaptionStrong` | 11 / 16     | Semibold | list section labels (in `Muted`), chips              |
| `Keycap`        | 10 / 12     | Medium   | keycap glyphs only                                   |

Prose that follows the user's code size, such as a rendered Markdown file in
the diff, takes its line height from its role and its size from
`TypeStyle::content_size`.

Emphasis comes from the role's weight and ink, not from capitals. Monospace
text in chrome, such as a path or a SHA, takes the size of the role it sits
in and changes only the family. Labels painted inside the diff follow the
code font: `diff_label_size` is one point under it and `diff_glyph_size` two.

## Spacing, shape and size

- Spacing: 2, 4, 6, 8, 12, 16, 20. Use the `SPACE_*` tokens. Kit's numbered
  helpers (`p_3`, `gap_2`) are rems and land between them, so the design debt
  test counts them.
- A panel or dialog title starts on the text edge of its body: the body's
  padding plus `TEXT_EDGE`. `PanelHeader::inset` takes that padding.
- Radii: 5, 7, 10, 12 and full.
- Minimum heights: row 28, two-line row 44, control 26, field 28, segment
  22, segment track 28, keycap 18, bar 36. The toggle is 36 by 20. A text
  area is 112 tall, a rendered preview scrolls past 320, and so does the list
  inside a picker.
- Icons: 16, and 13 beside small text.
- Shadows: a floating card is two layers, 0/12/32 at 40% and 0/1/3 at 25%.
  A sheet is one, 0/16/40 at 48%.

## Three ways to mark a row

- **Cursor** is where the keyboard acts in a palette, picker or menu. It is
  a solid accent pill with `on_accent` ink.
- **Current** is what the main view is showing: the open file, the active
  thread. It is the accent `tint` with `Text` ink, in Semibold.
- **Chosen** is a segment selected in a set. It is a solid accent fill in
  Semibold, with `chosen_ink`: `on_accent` when it reads at 4.5:1, otherwise
  solved against the accent fill.

In Lenses, apply the current tint across the entire row and use a complete
ring for focus. Avoid decorative leading stripes, partial borders and inset
shadows that follow a rounded corner. Lines in a map connect actual items.
Keep a text view of the same relationships and a signed diff within reach.

Leave 4 px between destinations in Sessions and Lenses. Group a checkpoint
with its files by indentation. Reserve separators for distinct sections.
The dense file tree keeps the full row as a hit target and insets the fill
by 1 px at the top and bottom.

A row can be current and under the cursor at once. Then the cursor look wins
and the row keeps Semibold. Hover is the `control_hover` fill. Focus is the
ring. None of these depends on animation. ListRow checks the title, detail
and tail inks on the resting fill as well as the hover fill. They stay stable
when both read. On a mid-tone ground they can switch with the fill, even
when the row scrolls under a stationary pointer.

A list the main view follows, such as lens results, uses
`selected_in(selected, &focus)`. Its row is the cursor to assistive technology,
and looks current until keys move the selection inside that list.

A chip that describes a row is a `badge`, which sits before the tail so counts
and ages line up down the list. `accessory` is for a control.

Home's inbox follows the same split. The selected row is what the briefing
shows, so it is current, the tint the sidebar's current row wears. It takes
the cursor look only while keys move the selection, and a click or opening
Home puts it back to current.

Ordinary navigation follows the live selection, not the last paint. A click
on part of a row, Enter or Space reveals and acts in one press, even after
scrolling or just moving focus. This includes Open on a local commit. If
filtering removes that button, the file tree takes its place as the focus
or dialog return target. Consent and actions that start network reads still
require their full disclosures to stay visible throughout the press.

A list that applies a choice, such as the theme picker, marks the row in use
with a check at its end, so the cursor and the applied row are told apart even
when the cursor sits on the applied one.

In a picker the arrow keys of its field or list move the cursor, so its rows
are not tab stops (`arrow_driven`). A list with no cursor, such as the recent
reviews, keeps its rows as tab stops. A row nobody can press does not take the
hover fill. A row that cannot run stays in the list as a disabled row with its
reason as the detail line, and the cursor skips it.

## File icons

The tree uses `design/file_icon.rs` at the small icon size. Colour identifies
file types, never review state. **Appearance…** offers
**Use color for file icons**. A missing or unknown value defaults to
**Selected**. This mode shows the original artwork on the current and
hovered files. The solid keyboard cursor takes precedence and uses a mask
in `on_accent`. **Always** keeps the artwork even there, on a patch of
Surface. **Never** keeps the row's mask ink throughout. Folders and
toolbar glyphs stay masks. Try all three in Rows in the gallery.

The file browser resolves `AppIcon::for_path` when it builds the rows.
The [built-in mapping](../crates/ui/icons/README.md) gives each file icon a
stable asset path and serves the same bytes to the mask and colour paths.
See `THIRD_PARTY_NOTICES.md` for the Material Icon Theme source.

GPUI draws the first colour frame at the exact device size.
One application cache holds up to 256 asset and pixel-size
pairs, separate from review images. Eviction removes the image from every
window's atlas. If Selected shows only masks on the first frame, the next
frame draws one file icon at zero opacity to initialise the window's colour
atlas and sprite pipeline before a hover or scroll. A visible colour icon
on the first frame makes that extra draw unnecessary. **Never** uses no
colour atlas for file icons.

## Motion

**Appearance… → Motion** offers **Snappy**, **Natural** and **Off**.
A missing or unknown value defaults to **Snappy**. Each row explains the
pace or what stops. The check stays on the saved choice. A note beside
Motion appears while the system overrides Snappy or Natural. Off already
reduces motion, so it shows no override note. Choosing a pace again uses
the latest system reading, including changes while Off.

Appearance opens at the saved theme and keeps shortcuts for File icons,
Motion and Themes above the list. Each shows the saved value. Click one or
use Left and Right to jump to the saved choice in that section without
applying a change. Use Up, Down, Home and End to move the cursor, Enter or
Space to apply, or click any visible part of a row. Tab moves between the
list, Close and the shortcuts. A resize reveals the cursor. A single press
applies the live choice even after scrolling or before the next paint. Esc restores the
opener, including when one dialog replaced another. Clicking Appearance
leaves the previous keyboard focus as the return target, so diff shortcuts
work immediately after a mouse pick from the diff.
Try the same choices on Frames in `diffz --gallery` without saving anything.

`design/motion.rs` takes the system request from GPUI. Reduced motion wins
without rewriting the choice. Kit reads the following signals:

- Linux: the desktop portal's `org.freedesktop.appearance` `reduced-motion`
  setting. Base reads it asynchronously, then listens for changes if the read
  succeeded. Until it answers, or without a supporting portal, the saved
  choice applies. A failed subscription leaves the last reading in force.
- macOS: `NSWorkspace.accessibilityDisplayShouldReduceMotion` at startup and
  on window activation. A change while the window stays active can wait until
  the next activation. There is no polling.

A menu, dialog or file peek takes its full space and input immediately.
Only the shadow and, for a modal, the backdrop deepen. A cubic ease-out runs
once for 120 ms (Snappy) or 180 ms (Natural). Closing takes no frames.
The peek keeps its edge dwell and leave grace, not a slide or fade. Nothing
moves on hover. Focus, text, disclosures and hit targets never fade or travel.

For a live read outside the diff, the Working mark gives each dot Text ink
for one interval, then rests in Muted. The Caption carries the message. A
saved check or outbox state and the marks inside the diff stay still. A
covered or clipped wait does not keep drawing. Off, a reduced-motion request
or an inactive or hidden window settles entries and stops the pass.

A precise scroll can coast after release even when another window has
keyboard focus. Changing focus does not interrupt it. A second swipe in the
same direction adds to the speed. Mouse wheel notches glide to their full
distance, and on Linux a fast spin goes further with each notch. Off or
system reduction stops both, and so does a press or a key. Hiding the window
or covering the reader with a modal stops the reader's coast. Both paces keep
the same release velocity and decay. Direct scroll deltas still apply,
including system momentum on macOS. The policy does not time saves, change
Kit's cursor blink or control explicit media playback. Only the choice goes
into reader settings, not system readings, frame state or media.

`SmoothScroll::layer` is the first child of each window's root and does this
for whatever is under the pointer, so a new list or panel needs nothing of its
own. A view that tracks gestures itself calls `scrolling::claim` from its
scroll listener. The reader does, to stop at a file edge, and so does the
image viewer, where a swipe must not coast the zoom.

## Interface font

On macOS the interface uses `.SystemUIFont`. On Linux it uses the first
installed family of `LINUX_UI_FONTS` in `crates/ui/src/theme.rs`: Noto Sans,
Adwaita Sans, DejaVu Sans, Ubuntu, Cantarell. The roles above need four
distinct weights, and the order puts first the families that have them.

GPUI on Linux resolves families through its own font database, not through
fontconfig's substitution. Two things follow:

- `.SystemUIFont` means IBM Plex Sans there. Few systems install it.
- A family GPUI cannot find falls back to the first installed font of a
  fixed list, at Regular only. Medium, Semibold and Bold then all draw as
  Regular.

The Type page of `diffz --gallery` draws a weight specimen of the interface
family and of the other candidates, and says how many faces each one
resolves to. On a Fedora 44 machine without DejaVu, where `fc-match "DejaVu
Sans"` answers `NotoSans[wght].ttf: "Noto Sans" "Regular"`:

| Request          | Draws        | Faces for Regular, Medium, Semibold, Bold |
| ---------------- | ------------ | ----------------------------------------- |
| `Noto Sans`      | Noto Sans    | 4                                         |
| `Adwaita Sans`   | Adwaita Sans | 4                                         |
| `.SystemUIFont`  | Adwaita Sans | 1                                         |
| `DejaVu Sans`    | Adwaita Sans | 1                                         |

With `FONTCONFIG_FILE` pointing at a configuration that holds only DejaVu
Sans and DejaVu Sans Mono, the interface becomes DejaVu Sans with two faces:
Medium draws as Book and Semibold as Bold. Every other request draws DejaVu
Sans with one face. So on a DejaVu-only machine Medium is not distinguishable
from Regular, which rule 3 already allows for.

Noto Sans here is a variable font; the renderer patch in `patches/`
instances its weight axis. Adwaita Sans ships static Medium and SemiBold
faces.

## Code font

`.mono()` asks for `code_font()`. On macOS that is Menlo. On Linux it is the
first installed family of `LINUX_CODE_FONTS` in `crates/ui/src/theme.rs`: Noto
Sans Mono, Adwaita Mono, DejaVu Sans Mono, Liberation Mono. GPUI does not
follow fontconfig's substitution here either, so a name that is not installed
draws as a proportional font with one face. Noto Sans Mono comes first because
it has a weight axis, so the current row in the file tree can be Semibold. When
none of the four is installed, chrome takes the family diff text resolved, which
is fontconfig's `monospace` unless `--font` names another. The two can differ
on a system whose `monospace` is not Noto Sans Mono.

The Type page of `diffz --gallery` has a specimen for the code family that
says which family it resolved and how many faces its four weights use.

## Shared blocks

`crates/ui/src/design/` holds one block per job. Run `diffz --gallery` to see
every block in every state, in either built-in skin. The gallery reads no
state directory and opens no review.

- `controls.rs`: `Button` in five styles (Quiet, Neutral, Accent, Primary,
  Danger), `Segmented`, `Toggle`, `keycap`, `key_hints` and
  `key_hints_without_enter`, `key_hint` (one keycap with its words, pressable
  when it has a click handler), `chip` and `icon_chip` (a chip with a leading
  icon), `status_mark`, `Field` (also as a number field that steps with Up and
  Down), `TextArea` with `text_pane` for its rendered form, `SizeGrid`,
  `Disclosure`. A disclosure in a panel list (`panel_item`) takes focus on
  click and leaves Left and Right to the panel. Click, Enter and Space toggle
  it. A disabled button says why, beside it or in the status bar. A
  copy button says Copied for two seconds. `panel_splitter` puts a panel's
  six-pixel drag strip in the Tab order. Its focus ring follows the strip as
  Left and Right move it, whether the panel is docked or floating. Each
  side solves the ring against its own ground, `Surface` on the panel and
  `Base` on the page. In Frames, Tab scrolls the divider into view. Drag it
  or use Left and Right.
- `slider.rs`: `slider` is a single tab stop with a visible label and a
  percentage. It exposes a named slider with the current value, bounds 0 and
  100, step 1 and value actions. Left and Down subtract one point, Right and
  Up add one, and Home and End jump to the ends. Press the rail to jump or
  drag past its bounds to reach either end. Only the pressed surface tracks
  movement, from the first motion through release. The thumb and focus ring use the
  ring ink on the actual ground; the rail uses Muted. Try it on Media in the
  gallery. A second drag surface can share that keyboard stop. Changing
  comparison mode or file ends a drag, even when returning before release.
- `rows.rs`: `ListRow` with the cursor, current and chosen looks above (its tail
  can be set in the code font), match letters, one or several keycaps, a check
  for the row in use, an optional code prefix (a short SHA), a line of chips, a
  tooltip and an accessory button. A `path` title loses text from the left
  so the filename stays visible. Its tooltip and accessible name keep the full
  path. Try the live file list in Rows. Also `section_label`, `SectionHeading`, `Card`
  (`flat` drops its frame for a surface that already is a card, such as a
  popover) and `Row`.
- `excerpt.rs`: `excerpt` shows code above a thread, never a control inside
  its opener. It takes a verified line range on one side of one loaded hunk.
  Show the target and at most one neighbour either side, keeping the end of
  a long range. Give the target's number stronger ink. Use the diff's signs,
  four-column tabs, syntax spans and word changes, with the colours solved
  against each line or changed word. Wrap long lines inside the card and
  show an ellipsis when code extends beyond two visual lines. A line
  without a verified anchor says the excerpt is unavailable. A file comment
  has no excerpt. Share row offsets and background highlighting across cards
  on the same hunk side. Request decoration only where the excerpt meets
  the visible pane. Cancel work when its last visible reader leaves. Charge
  repeated parses and different hunks to one budget for the open review;
  once spent, keep the verified lines readable without decoration. See Rows
  for both sides and the unavailable state.

  A **Suggested change** in a line thread uses the same signs, fills and
  syntax inks as the excerpt. Set both sides in monospace Caption under a
  CaptionStrong heading. Wrap instead of clamping. Show the original lines
  as removals, then the proposed lines as additions. An empty block proposes
  deletion; one blank line gets a plus sign. Never offer to apply a change.

  Keep the excerpt on the opening comment. On GitHub, `suggestion` replaces
  that comment’s whole verified range. GitLab measures from the opening
  position’s `new_line`, even when a range starts on a removal and ends on
  context. Keep that thread on the left. Use the new number only when both
  coordinates identify the same loaded context row. A range end alone or
  an older save that cannot distinguish it from the opening position does
  not establish the new number for a left-side note. On a verified removal
  without a new endpoint, show ordinary fenced Markdown in the thread,
  collapse whitespace in the preview as on other thread cards and count
  no suggestions.

  On GitLab, `suggestion` and `suggestion:-0+0` replace just the anchor line.
  `suggestion:-N+M` includes N lines above it and M below. `suggestion:-N`
  and `suggestion:+M` leave the other offset at zero. For malformed suffixes,
  diffz keeps the block as Markdown rather than following GitLab’s fallback
  to a one-line change. Each block has its own range. Replies use the opening
  anchor, not their own coordinates. Require a unique verified root and the
  entire range on one side of one loaded hunk. Otherwise explain why the
  original lines are unavailable. Never shorten a range to fit.

  Count complete top-level backtick fences in the original message, including
  replies, and keep each change between its surrounding paragraphs. The literal
  suggestion label follows at least three backticks. Allow up to three spaces
  before either delimiter and at least as many closing ticks as opening ticks.
  Four backticks can enclose triple fences. Leave ambiguous same-length nested
  examples as Markdown, even across blank lines before a stray outer fence.
  A separate code block with its own closing fence does not invalidate a
  suggestion. Exclude the delimiter lines but never subtract the opening
  fence’s indentation from the source lines.

  In the Comments reader, copy rendered paragraphs and suggested changes in
  reading order, including across replies. Take one source range per suggestion.
  Keep tabs, indentation, blank lines and line endings, not the signs or the
  visual line wraps. Solve
  each selected token against the selection fill, even for part of a token.

  Separate prose blocks share the first visible definition for a reference.
  Reuse only definitions that still parse on their own, once per block that
  uses them. Limit the added Markdown to 128 KiB per message. A reference
  without its definition can appear as literal text. Never load images here.

  Request syntax only for a visible side, sharing the excerpt work budget.
  When both syntax slots are busy, wake waiting readers on completion even
  if the card that started the work has gone away. Recheck visibility first.
  Keep spans for the first 96 proposed lines. Removals use the shared cache
  of up to 96 lines per hunk side, with up to 512 spans per line starting
  before byte 512. These limits affect colour, not the text.
  A short suggestion can repeat a large range, so the reader also limits
  layout to 128 suggestions and a 2 MiB allowance for their source text,
  counting an extra 128 bytes per line. Show a notice rather than a partial
  change when a limit is reached. The Rows page shows single and multiple
  lines, deletion and an unavailable original.
- `frames.rs`: `PanelHeader`, `TitleSelector` (a panel's title as a control
  that opens a menu of the panel's kinds), `panel_summary` with `summary_cell`
  buttons, `Overlay` (a centred modal, Picker
  560 px or Sheet 680 px wide, a fill overlay that covers the window less 24 px
  for a picture, a floating form beside a row, or a menu anchored to a control,
  240 to 360 px wide), `menu`
  and `menu_row`, `path_heading` for a header whose title is a path, `Notice` in
  five tones (Neutral, Accent, Ok, Warning, Danger), `floating_status` (a
  passing message over the bottom of the diff, which takes no room in the
  layout and no clicks), `note` (a grey Caption sentence that states a fact), `empty`, `loading` (a Caption beside the Working
  mark), and `panel_empty` and `panel_loading`, the same two on a panel's
  text edge.
- `tooltip.rs`: the tooltip card (Caption on the raised ground with the overlay's
  border and shadow, the key after a " · " in the muted ink) and `with_tooltip`.
  GPUI puts a tooltip at the pointer, where it covers the next control on a bar,
  so a control's tooltip opens under it, or above it at the bottom of the window.
  Buttons above another bar use `tooltip_below_next_bar` to clear that bar
  too. A list row keeps it beside the pointer (`with_pointer_tooltip`).
- `glyphs.rs`: `with_arrows`, text in which each "→" is drawn as the arrow icon, and
  `arrow`, the icon alone. Use it for any name or title built as text that can
  hold an arrow. `review_title` keeps ordinary arrows in the text. A local
  Git comparison shows the path and ref names above the revision pair in
  Files. Older saved comparisons identify the pair by the two object IDs
  in the Git origin. Both revisions take their natural widths. If the pair is
  too wide, each end drops text from the left and the arrow stays between
  them. The heading keeps its full accessible name.
- `media.rs`: `MediaCard`, one version of a changed image on a mat with its
  size and format, or a neutral notice that says why it is not drawn.
  Local reviews draw PNG, JPEG, GIF and WebP automatically. In a GitHub
  pull request, the reader offers Load Images for the selected file and
  warns that GitHub CLI may follow redirects to other hosts. Click the
  button or Tab to it and press Enter. The action covers both sides of
  this file until you close or replace the review. Opening the same review
  again requires a new choice. No image bytes or choices enter saved state.
  Refresh checks the listing again. If the evidence changes, the reader
  closes that file’s viewer and replaces its previews and size facts.
  Other files keep their previews and choices. If the file loses eligibility,
  loading it again requires a new choice.
  The disclosure and cards use the space outside the context panel even
  when it floats. If two panels leave too little room for the action,
  close one to see Load Images. Keyboard and pointer activation both
  require a visible disclosure throughout the press. Clipping the warning
  or button cancels the press even if it returns before release.
  The refresh shortcut uses the same
  unobscured width. Narrow cards stack Copy Path below the notice
  and give the icon’s column to the explanation. The format chip wraps
  below the dimensions and file size when they cannot share a line.
  Both loading indicators share the height of one full-sized placeholder.
  The Caption above the cards gives the file size change when both byte
  counts are known, including a zero change. Subtract before rounding.
  In a stacked comparison, dimensions and the byte change get separate
  lines. A concurrent file mode change keeps its own line even when a
  preview fails. A missing side has no size. Equal sizes do not imply equal
  images.
  Animated PNGs show only the default image, which can differ from the
  first animation frame. The cards and viewer identify it even when reduced.
  These files have no playback or still-image comparison controls.
  Animated GIFs and WebPs get the neutral “Animation · first frame only”
  chip beside the side name.
  The viewer shortens the path from the left to keep the side and animation
  label visible. For GIF and WebP, both views start with the first canvas
  before disposal, with transparent space around an inset frame. The cards
  never play.
  The Media gallery opens the viewer from Changed, Focused, Animation
  and Reduced. Tab, Shift-Tab and window resize reveal the focused card,
  including a notice with Copy Path. Esc brings the opener back into view.
  If scrolling hides the notice, Enter or Space reveals it without copying.
  Shared scale follows the controls and has no tab stops.
  Before decoding WebP, diffz bounds simultaneous allocation requests against
  128 MiB per decode, including 4 MiB of scratch allowance. The 16 MiB input
  limit is separate. This is not a process memory limit. The decoder holds
  a rebuilt still, frame output and codec workspace together. Only the frame
  output survives into expansion to a separate RGBA canvas, if needed.
  For opaque VP8, a 4000 × 3000 frame fits up to about 10.35 MiB of VP8
  payload, a 4000 × 4000 frame up to about 7.91 MiB. The bound includes
  padded YUV blocks, a possible failed 24-bit partition allocation and
  partition copies. Compressed alpha also needs a lossless decode alongside
  YUV and the RGBA frame, so it can reach the limit sooner.

  For lossless WebP and compressed alpha, the transform and entropy images
  determine the table count. The highest red:green index plus one counts
  even unused groups. Each costs 296 KiB without a colour cache, up to
  808 KiB with one. Even a tiny image can exceed the limit above 428 or
  157 groups respectively. Larger frames have less space for tables.
  These are conservative bounds: refusal does not mean the image actually
  needs that much memory.
  For a recognized image, the reader explains why the preview is unavailable
  instead of showing the generic binary notice. GitHub pull requests use
  the old path at the comparison base and the new path at the head. The
  file listing must confirm the patch paths. A move without a previous path
  in the per-file fallback can show only the new version. If GitHub also
  identifies the new file as empty, the reader shows 0 B and explains that
  the previous path is unavailable. It offers no load action and shows no
  size change. A zero-line entry can suggest an image, but only the bytes
  establish its format. Known empty additions keep their empty-file note.
  For an older header-only entry without evidence, the reader gives the
  shortcut to refresh from GitHub.
  A complete empty-blob ID in the listing or verified patch establishes
  0 B for a present side without a download. A prefix is not enough.
  The change appears once the other size is known. An API metadata
  response is not the file and gives no byte count.
  A denied read or a file GitHub could not find gets a notice on its own side, not an
  added or deleted file label. Other hosted reviews still require a local
  review for previews. A patch alone has no repository to read from.
  `media_pair` sets Before beside After, or one above the other when the
  pane is narrower than 520 px. Tab reveals the focused image or the card
  containing Copy Path. Esc returns to the opener. If the cards stack or
  Before grows as it loads, the focused card stays in view. Scrolling with
  the wheel still lets you move away. If the card is taller than the pane,
  its heading comes into view. Enter or Space opens the focused picture
  from memory even after scrolling it out of view. Clicking the visible
  part of a picture also opens it. If scrolling clips a notice with Copy
  Path, Enter or Space reveals it. Release the key and press again to copy
  the path. A click on a clipped Copy Path also reveals it without copying. The
  whole notice, including the button and room for its focus ring, must
  stay visible through release.
  A different file or snapshot
  starts at the top, even when both images are cached.
  If the device cannot draw the padded texture, the card
  and viewer show a notice instead of a blank mat. Evicting a rejected
  texture keeps the device notice and the file’s dimensions, format and
  byte count without reading the file again.

  A non-interlaced PNG over 8192 px on a side or 16 million pixels can show a
  **Reduced** preview. The card and viewer keep the original dimensions. Fit
  centres the unpadded preview inside a 320 px mat or the viewer without
  stretching or enlarging it. If both edges round to the same device pixel,
  Fit uses one pixel on that axis. Only a full-size preview has original pixels
  for a 1:1 view. When either of two loaded sides is reduced, both cards
  use the same scale for original pixels. The larger width and height must
  fit the mat and neither side can exceed its texture resolution. Stacking
  keeps that scale. See Shared scale in the Media gallery. The decoder
  samples pixel centres by row, up to 4096 px on a side and 4 million output
  pixels. The 16 MiB file limit still applies. Reduction stops at 64 million
  source pixels, 131072 rows or 256 KiB per row at eight bytes per pixel.
  If decoding fails after the PNG header passes validation, the card keeps
  the original dimensions. The store counts the padded texture, not the
  original bitmap.

  The PNG decoder skips text and ICC profiles. Its 1 MiB limit covers chunk
  buffer growth and the output row. The initial buffer and metadata copies,
  including one EXIF copy as large as the buffer, bring the allowance for
  these payloads to 2 MiB plus 2 KiB per reduction. This excludes the file,
  rolling inflate and filter buffers, preview pixels and allocator overhead.

- `media/zoom.rs`: `StillViewer` starts at Fit. Use the wheel or pinch over
  the picture to zoom toward the pointer. The minus and plus buttons and
  `-` and `+` keys zoom about the centre. Drag or use Shift with the arrow
  keys to pan. Fit or `0` recentres the picture. Zoom goes up to 32 times
  the fitted size, using only the decoded preview, even for Reduced images.
  Left and Right switch between file sides, keeping the view when the
  previews have the same dimensions. Closing the viewer resets the view.
  A single picture in Description, Evidence or an artifact uses the same
  controls. Side-by-side Evidence pairs and playback keep their fitted view.

- `playback.rs`: the local changed-file viewer keeps Play or Pause, Next
  Frame and Restart in its fixed footer. The first button is Neutral, the
  others Quiet, and the frame label uses Caption in Muted on Raised. Tab
  reaches all three. The viewer enables playback only after it draws its
  own still. It waits for each frame to paint before pulling the next one.
  If a frame cannot be displayed, playback stops and the viewer restores
  the still with a reason. Enter or Space presses the focused button. With focus
  on the viewer, Space plays or pauses. Period steps and R returns to frame
  one without playing. Pause keeps the time left on the current frame.
  Step skips that wait and pauses on the next frame with its full delay.
  Stepping past the end returns to frame one. Playback stops on the last
  frame, marked “Ended”. Play starts a new pass.
  While a frame awaits paint confirmation, only the latest input counts.
  Next Frame, Restart and Play from Ended wait for a successful paint and
  take precedence over an expired timer. Pause and resume take effect
  immediately and clear any waiting action. A failed paint, hiding the
  window, leaving the viewer or changing the side, file or review discards
  both the action and the stream. The Media gallery demonstrates these
  control states without a clock or a second decoder. Period and R work
  while a sample button has focus. Tab and window resize reveal the
  focused controls, but the wheel can still scroll them out of view.

  Playback is available only for local GIFs. In a GitHub pull request,
  Load Images shows only the default image of an animated PNG or the
  first frame of an animated GIF or WebP, even in the viewer. The viewer
  offers no playback controls, and playback shortcuts never read the file
  again. A change to the file’s listing evidence
  closes its viewer and cancels any pending work for the old evidence.

  In a local review, only Play or the first step reads the GIF again.
  The bytes must match the preview digest. Each pass reads at most 16 MiB,
  with at most 8192 px on a side, 2.1 million pixels per canvas, 300 frames
  and 250 million canvas pixels total. ICC and XMP metadata are each limited to 1 MiB.
  The scheduled delay is at least 40 ms. A pull composes one canvas;
  only a pull already in flight can finish after Pause. A timer
  holds no decode slot. Of the review’s 192 MiB, playback reserves 64 MiB
  for the encoded source, metadata, indexed scratch, two RGBA canvases
  and two bordered textures during replacement. This is a retention budget,
  not a limit on process or GPU memory. The viewer retires successfully
  keyed atlas textures, but a failed insertion can leave the renderer with
  an allocation that has no key to remove. On refusal the viewer shows the
  first frame with the reason.
  WebP stays still: the codec can allocate from a later frame’s dimensions
  before checking them, and even the checked still workspace exceeds the
  playback allowance.

- `media/mat.rs`: changed still images start side by side. Only equal original
  dimensions and two full-resolution textures enable the other modes. The
  segmented choice stays above the scrolling cards and wraps in a narrow pane.
  Image cards reserve room between both panels even when the context panel
  floats, from loading through a preview or a notice with Copy Path. This
  space does not depend on which comparison modes are available. Tab and
  Shift-Tab reveal the focused card, including on return from the viewer.
  Layout changes reveal it again, but wheel scrolling stays put.
  Switching files from a comparison control or Copy Path returns focus to
  the diff so the next file shortcut still works. Changes to the file mode
  and size stay visible. Swipe, Onion Skin and Difference also show
  each side’s dimensions, byte size and format there. A reduced preview
  keeps its original dimensions but never enables these modes.
  A checker of Base and its control hover fill marks transparent pixels inside
  each fitted still, even for an added file or unequal sizes. A thin fit keeps
  at least one device pixel on each axis inside the mat. Swipe clips both
  versions at the same divider without changing their fit. The line disappears
  if the image is too narrow to show both the divider and the picture.
  Drag the picture or adjust the Before slider. Onion Skin varies the share
  of After, mixing colour weighted by alpha and returning straight pixels;
  its endpoints use the originals. Difference marks a pixel white if any
  straight colour or alpha byte differs and black otherwise. Its count and
  percentage exclude the replicated border. Blend and difference run off the
  interface thread. Onion Skin shows the last blend and its actual percentage
  while the next blend runs. It keeps only the latest slider request behind
  that job. Returning to the percentage on screen cancels the replacement
  and keeps the displayed texture. The store holds the cancelled job’s
  reservation until the worker returns. Each result costs one padded
  texture. Onion Skin checks space when it starts a replacement and when
  a visible picture finishes decoding. It drops the old blend if that
  frees enough space to keep the replacement and all visible pictures.
  The mat shows Before while the first blend runs or when only one
  result fits. Only a refused reservation triggers a memory notice.
  If the blend is unavailable, the caption still gives the percentage
  on screen.
  Switching modes uses the two decoded images without reading the
  files again. Refreshing an unchanged review replaces the comparison
  result, not the decoded originals. If the listing changes the evidence for
  this file, the reader discards the result and resets to Side by Side.
  If the device rejects a texture, matching sides, the viewer and derived
  modes share the failure while the pair is retained. The notice replaces
  the image, the result is retired and adjustments do not retry.

- `media/description.rs`: `DescriptionImage` sits between selectable paragraphs
  on the text edge. A Base mat holds the declared ratio at the available width,
  capped at the declared width with a 216 px floor for readable notices. The
  height stays between two two-line rows (88 px) and 440 px. An unsized image
  starts at the minimum and takes its first decoded ratio once. The picture
  fits inside a 6 px inset. Captions say what is pending or why a read failed.
  Only the Load action shows the full host. Its wrapped lines set a minimum
  height that also applies while loading, after success and after refusal.
  Restoring Load on refresh leaves later pictures in place. The full host
  and Load must fit together in the scroll viewport throughout the press,
  clear of overlays and tooltips. Scrolling away and back requires a fresh
  click or key press. A modal,
  panel change or inactive window interrupts the press. Activating a clipped
  prompt only focuses it and brings it into view. Holding Enter or Space
  continues an accepted press without counting as another one. Each action has its own focus stop. Resizing or reflow reveals the
  focused item without reversing ordinary scrolling. In Description, click a
  ready picture or press Enter or Space to open it from memory, even after
  scrolling the focused picture out of view. The viewer has no comparison
  controls. Esc reveals the same picture again. A caption inside the reserved mat and in the viewer
  identifies an animation’s first frame or APNG default image. A reduced
  preview keeps its original dimensions in the viewer. A device refusal
  follows that occurrence between the mat and viewer, not other pictures
  or changed files. The Media page demonstrates Load with a bundled picture.
  `description_video` uses a Raised card with a Heading file name, a neutral
  Video chip and a Quiet Open in Browser button. A long name ends in an
  ellipsis. The group and action still name the whole file. Tab and Shift-Tab
  reveal the card. Click, Enter or Space opens the GitHub pull request, not
  the file. As with Load, scrolling the name or action out of view cancels
  the press, even if it returns. A clipped action comes back into view without opening
  the browser. A window, panel, file or review change interrupts the press.
  If Enter and Space overlap, only the most recent press can open the review,
  and only if that key is released first. The Media gallery acknowledges the
  action without opening a browser.

  Only a bare HTTPS upload on its own line in a top-level paragraph qualifies.
  The paths are `github.com/user-attachments/assets/NAME` and `ID/NAME` on
  `user-images.githubusercontent.com` or `private-user-images.githubusercontent.com`,
  with a numeric ID. Names use letters, digits, dots, underscores and hyphens,
  with an explicit MP4, MOV or WebM extension. Opaque attachments and links
  inside sentences stay links. A recognized standalone upload with credentials,
  a query, a fragment or ambiguous punctuation says “Video unavailable” instead,
  including in a newly saved review. The check covers the whole line, including
  addresses split by Markdown or surrounded by Unicode whitespace or
  character references. A space written as a character reference inside a
  query does not split the address. Code and
  ordinary HTML examples do not become cards. A card contains no player
  and starts no read on its own. Each description shows at most 32
  video cards. Later uploads say “Video unavailable” in the surrounding prose
  without adding controls. The video limit is separate from the picture limit.
  Pictures keep their occurrence indices and independent Load choices.

- `media/description/poster.rs`: With an optional Linux decoder, Description
  offers Load for named MP4 uploads on the [supported routes](video.md).
  All other videos keep the link card. `PosterCard` puts the occurrence
  number in the Video chip and the filename beside it. Caption lines name
  the host and each possible redirect host. A long host wraps between DNS
  labels without losing letters. For Load and Open in Browser, the whole
  card must remain visible from press through release. Tab and Shift-Tab
  reveal these Quiet actions. Scroll input interrupts a press even if the
  card stays in place or returns before the next frame. Resizing or
  overlapping activation keys also interrupt a press.
  Load moves focus to Open in Browser, which still opens only the review.
  Once accepted, the request continues even if you hide the window, open a
  menu or leave the panel. Refreshing or closing the review cancels it.
  An approved read cannot evict the last visible pictures and posters just
  because a menu covers them or the window hides or loses focus.
  Each Load covers one read of this occurrence. After a memory refusal,
  Load returns when the card scrolls back into view or space frees up.
  When several refused cards share the viewport, restore only as many
  actions as fit in memory, in reading order. Only a new press can start
  another read.
  A checked duration appears beside Open in Browser. Only then does the
  first frame become an Open Video button. It sits on Base above a Control
  label on the control fill. A refusal replaces the frame with a reason in
  words. A preview with no duration stays still. Open Video uses only the
  loaded clip. Enter or Space opens the focused video on the first press,
  even after scrolling it out of view.
- `playback/video.rs`: Open Video shows a fitted, silent viewer. It starts
  stopped. After the poster paints, Tab reaches Play, Previous Frame, Next
  Frame and the timeline. The footer uses the animation viewer’s button
  styles and Caption for the frame number and elapsed and total seconds.
  The [timeline](video.md) uses the comparison slider’s rail and thumb on
  Raised. Its label distinguishes a requested time from the painted frame.
  Steps and short pauses can share a pass. Waiting for the viewer to
  request a frame does not spend decode time. The first pause on a frame
  gives the idle decoder 600 ms. Toggling playback on that frame does not
  extend the wait. The viewer keeps the picture and its remaining delay
  when it releases the decoder. Each opening can start 16 passes per
  rolling second, including cancelled starts. If a burst needs more, keep
  the controls live and wait for the latest target without reading the
  video again. Esc cancels the wait and returns to the same video.
  In Media, open the second video to try
  the controls with a bundled still and no running clock.
- Evidence lists the supported description occurrences and verified changed
  image files. Its selector count includes both pictures in a labelled pair
  but only one entry for a file with two revisions. Each description card
  has a Raised source row and the same `DescriptionImage` as the description.
  The source row goes to the occurrence, even while it awaits Load. The mat
  repeats the number and side beside the host and Load so a tall image can
  scroll its source row away. All three must fit together to approve a read.
  Load and Open name the occurrence and its side, even for repeated alt text.
  A Raised file row keeps the filename visible and reveals the file in the
  reader, clearing filters that hide it. Enter or Space follows a focused
  source row even after scrolling it out of view.
  On refresh a dialog returns to the same eligible file or to the selector,
  never a replacement row. A new
  description projection always retires its old source and mat handles. Listing
  a file does not load either revision or accept the GitHub CLI warning.
  The two panels share one texture and one Load decision per occurrence.
  Scrolling requests only visible permitted mats. A displaced picture can
  retry when it returns to view or when space frees up and its last texture
  fits without displacing another visible image. The store waits for pending
  reads to settle and counts retained textures and reservations. Leaving a
  loaded image file for text makes its pair reclaimable. Under pressure,
  that step can fetch approved pictures over the network again and evict
  the pair. Returning to the image can read both sides again. Each round
  trip can repeat those reads. Approval still covers only that occurrence,
  not another copy of its address or a replacement description. Read, decode
  and device failures do not get this retry. An evicted video always needs
  a fresh Load.

  Only adjacent Before and After labels pair: matching heading levels,
  standalone labels or the two image labels. Neither filenames nor order
  alone are labels. A lone caption still names its image. Competing labels
  and pictures in the original Markdown count even inside links and lists
  or beyond the 32-image limit. These checks never authorize a read.
  Enter or Space opens a ready, unpaired picture from memory even after
  scrolling it out of view. Esc reveals the same mat. A paired picture
  still requires a visible opener because it can request its partner.
  A blocked or failed partner removes the comparison hint and leaves the
  usable picture to open alone. Otherwise an approved image opens alone
  until its partner has permission too. Then either opens `picture_pair_overlay`: two equal-width
  fitted stills with Heading labels and separate Caption facts on Raised.
  Each side keeps its preview caveat. The viewer never plays or combines
  these images. Esc returns to the opening mat. In the Media gallery,
  activate Load and open that sample to try the pair.
- `markdown.rs`: the rendered-Markdown style for descriptions and comments, and
  `markdown`, which applies it at the body size. `description_text` disables
  image resolution during both measurement and painting.
- `a11y.rs`: the disabled state that assistive technology reads, and the
  arrow-key walk through a menu's rows. Every block also sets its own role
  and name.

A panel with several kinds of content, such as the context panel on the right
of a review, names the kind on show in its header and opens a menu to switch.
Five labels as tabs or segments do not fit the panel's 280 px minimum, and the
title still names the kind at any width. The menu marks the current kind and shows a
count where the panel already holds one.

A `panel_summary` puts one Heading and a muted sentence above a row of
shortcuts. A `summary_cell` stacks a count over a Caption and reads both as
one button. Three fit across a 280 px panel. Each opens the same view as the
menu and returns focus to the title selector. Zero still opens the view,
which explains what was saved or what could not be read. The Comments total
includes saved threads, conversation comments and drafts, not on-demand
findings or discussions. Check results never stand in for a review decision.
An individual vote says “Approval recorded”, not that the review is approved.
A read-only compare says checks were not captured, not that none were reported.
The count and caption use inks solved for the current fill. Keyboard focus
adds a ring without changing that fill. Below the shortcuts, `description_title`
uses `wrapping_arrows` to keep the full title visible. Like Files, it drops
only the exact review identity the provider appended to the title.
Only a local comparison gives its short revisions a separate line
with `with_arrows`. When Clear Release Filter disappears on activation or
refresh, focus returns to the selector if the action had focus.

In Checks, a saved fact, including a gate that Entire reports as stale, uses
`note`. A failed read or malformed result uses a Danger `notice`. Older
snapshots have only plain strings, so they always use `note`. GitHub and
GitLab save the outcome of check collection separately. An empty result
gets an explanation even beside a reviewer or conversation error. A failed
read shows its diagnostic without claiming that the revision had no checks.
Malformed rows leave valid results visible. Their notice names the resource
without quoting the response.

A modal keeps Tab inside, closes on Esc or a click on the backdrop, and
gives focus back to the control that opened it. Tab stays inside through
gpui-base's focus trap: the window root takes Tab and Shift-Tab as actions
before any key listener sees them, so a key listener on the card cannot
keep focus in. An anchored menu opens below its anchor and flips above it,
and stays 8 px inside the window. Up and Down move between its rows, and a
second click on its anchor closes it. An anchored overlay that holds a long
form takes `max_height` for the room the window has, and scrolls past it.
The settled modal backdrop is black at 45%.

A `floating` form keeps the header, scrolling body, footer and focus trap of
an overlay, with the floating card's radius and shadows and no dimming. The
pane and row report their bounds in the same prepaint pass. The form opens
4 px below the whole row, including wraps, then tries above. If neither fits
or the row is absent, it docks at the bottom. It stays 8 px inside the usable
pane and no wider than a sheet. If the pane cannot fit a 320 px form, the
form extends over Files, stopping before the inspector. It still follows the
row vertically. If a resize leaves less room even there, the inspector stays
hidden until it fits again or the form closes. This applies to docked and
overlaid inspectors. The path and footer use the resulting card width.
A flexible text area can give up one two-line row (44 px) when a wrapped
toolbar would otherwise force the form to dock. The toolbar, field and notices
share the scrolling body so the field keeps its minimum height and a warning
cannot cover it. The body reveals the focused field after a resize or a
return from a menu. Tab to Retry Saving to reveal the warning. Scrolling
by hand still lets you read the notes. A click outside dismisses without
activating what is underneath. The wheel still scrolls the pane
outside the form.

A `toolbar_menu` replaces the form footer so covered actions cannot take
focus. It asks for 360 px of form height, or 380 px for a nested form,
limited by the pane. It measures the toolbar and form together, opens on
the side with more room, shifts inward and scrolls long lists inside its
frame. At the width limit it measures wrapped text before placing the footer.
The textarea drives the cursor in a slash list. In Code language, Tab and
Shift-Tab focus Back. Enter there returns to the commands. In the table
picker, Tab enters Columns and Shift-Tab enters Rows. Both then cycle through
Back, the steppers, the fields and Insert, skipping disabled controls.
Saved replies skips Save This Draft when the draft is empty or already saved.
If no action is available, Tab reaches Back. Otherwise Tab reaches the
selected reply’s Remove button when there is one. The picker reveals each
control as it gains focus, even after a wheel scroll. If you scroll the
focused Remove button out of view, Enter or Space reveals it instead of
removing the reply. Its icon uses the cursor row’s `on_accent` ink.
When Back has focus, Save This Draft
does not show the cursor. Removing a reply returns focus to the
textarea and reveals the next reply, or the previous one at the end.
Esc closes the picker and returns to the textarea before it closes the form.

A keycap draws arrows and Enter as icons. Noto Sans has no arrow glyphs,
and the face fontconfig falls back to draws them too small to read at the
keycap's 10 px. Text outside a keycap has the same problem, so an arrow in a
title or path is drawn as the same icon (`with_arrows`).

The focus ring is two shadows: a 2 px ring with a 1 px gap in the ground's
colour. A row paints its fill on its inner element, because the gap shadow
of a focused row would otherwise cover the row's own fill.

## Line markers

`marker.rs` paints one target beside the line numbers, on the first visual
line only. The gutter keeps 46 px for a bubble, a severity symbol, two
Caption characters and the focus ring. Reports arriving later do not change
where the code wraps. A bubble means a conversation or draft. A dot, ring,
round warning or square error shows the strongest report. Count each thread
once, not its replies. Show 9+ above nine and keep the exact total in the
accessible description. See Rows in the gallery.

Unified context joins the old and new coordinates of the same row. Split
keeps a target on each marked side, left before right. If the space clear
of both panels cannot fit two gutters and eight source columns per side,
the diff uses unified rows until it has room again. If two number columns
would crowd out the marker or the first tab stop, the old number sits above
the new one. Each still selects its own side. Changing the layout keeps the
selection on its source side, including the byte columns at both ends.

Following a lens or draft tints the target rows on the selected side.
Keep the range available to copy or comment on. Text selection and search
use the exact character bounds again as soon as they take over.

A conversation adds a stop at its end. A report adds one stop on the last
line of its range in the diff on its side, even if that line is offscreen.
If the diff shows none of the range, there is no stop. Loading more context
can move the stop without changing the report’s range. Each marker counts
all items that cover its line.

M and Shift+M step through marked lines in this file and wrap at either end.
Enter opens the items at the moving end of the selection, even inside a
range on a line without a marker. Clicking a marker opens the same item
or list. A lone conversation or draft opens directly. The reader opens
beside that line and names the conversation’s side and range. Read
Conversations Together labels each excerpt separately. Esc returns to the
opening line without scrolling if it is still visible.

On an unmarked line, click + to start a draft. A marker list offers New
Comment… for each eligible side, even for a single report. These actions
do not count as markers. Use the arrow keys to pick a row and Enter or
Space to open it. Release the key before choosing again or typing in the
editor. Reports are read-only. C still comments on the selected range.

## Lists in a panel

The context panel holds one list per kind: commits, releases, checks,
annotations, reviewers, sessions and approval history. They share one look,
and a new kind of list copies it.

- Wrap a focusable control or a short row of controls in `PanelList::item`.
  A keyboard move reveals the new focus, even within one row. Scrolling
  without moving focus leaves the reader in place. An expanded disclosure
  leaves room for the start of its content.
- One container. A list is a `card` of `list_row`s on `Ground::Raised`, under
  a `section_heading` when it has a name. A row inside it builds its chips,
  marks and buttons on the same ground.
- The state mark comes first. A reviewer's approval, a check's result and
  any later state use `leading(status_mark(…))`, and the detail line says
  the same thing in words. An action ends the row as an accessory.
- Text that belongs to one row but is too long for its detail line (release
  notes, an approval's comment) goes under the row, in the same slot of the
  card, as wrapped text. The detail line stays one line.
- Threads and findings are cards of their own, not rows. They carry an
  author, a time, a place, rendered Markdown and their own actions, which the
  one title line and one detail line of a row cannot hold. They keep the
  card's ground, line and radius, so the panel still reads as one container
  family. Only a discussion Entire explicitly reports as resolved starts as
  a disclosure. Its button precedes the content it opens; Tab reveals the
  focused control and Left and Right still change the panel kind. In Comments,
  Home, End and page keys move list focus to a visible card or disclosure
  on the new page, or to the list itself when no opener fits. Keep the ring
  visible through reflow without undoing wheel scrolling. Enter or Space
  reveals and opens a focused saved thread. A new page starts at the top.
  Thread card previews collapse whitespace and close a cut code span if
  the 180-character limit leaves room for both delimiters, some code and
  the ellipsis.
  The line reader keeps each thread's messages together under one excerpt.
- "Nothing to show" is always `panel_empty`, and a wait is `panel_loading`. A
  `note` is extra information beside content, such as where the rows came
  from. A gap the reader has to act on is a `notice`.
- Text outside a frame starts on `TEXT_EDGE`: the heading, a note, a
  sub-label (`panel_label`) and a sentence that stands in for a list
  (`panel_empty`, `panel_loading`). It sits `TEXT_EDGE` inside the frames'
  outer edge, so a heading reads as lined up with its list without sitting
  against the frame's line. For a standalone footer action, `quiet_at_text_edge`
  hangs a Quiet button in the panel gutter. Its label starts on `TEXT_EDGE`
  and the whole padded target keeps its hover fill and focus ring.
- Actions in rows, headings, pagers and footers are Quiet. Summary cells
  use the control fill so the shortcuts stand out from the counts beside
  headings. Neutral is for the second action of a dialog or a form.

## Review scope

GitHub pull requests and local Git comparisons have a Quiet **Everything…**
button under the review title in the Files sidebar. It reads **All…** in a
narrow sidebar. **Mark Reviewed** and **Review** stay in the reader toolbar.
When the sidebar is hidden, file navigation and progress sit below the diff.
**Files** opens the same transient tree as hovering over the sidebar toggle.
In the diff, S opens Review Scope even on other sources, where the picker
explains why the choices are unavailable.

The picker uses the same modal and arrow-driven rows as the command
palette. Everything stays available. A disabled row explains why the other
choices cannot run. From excludes its tree. To includes its tree and starts
at the installed head. Both lists show controls and invisible formatting in
commit subjects as `\u{hex}` and literal backslashes as `\\`.
The picker checks the endpoint in use separately from
the keyboard cursor. It never treats adjacent rows as parent and child.
Local choices act on the first press, including keys typed while the
commit list loads. For a GitHub pull request, Check GitHub names the
repository and pull request before it reads history. Opening or dismissing
the picker does not start that read. A GitHub read or a confirmation that
saves local history requires the whole row and its disclosure to stay
visible through release. Scrolling cancels the press. A clipped row
reveals itself without starting that action. A double-click can open the
next page, but its second click cannot confirm a change or start a GitHub
read there. Reopening a range keeps the checks on its applied endpoints
while the cursor starts at the base or installed head.

A comparison keeps the source, scope name, short revisions, Read-only label
and Everything action in view. The file and line totals describe the entire
comparison. Filtering narrows the tree, not those totals. Find and Copy use
only this patch. Everything restores the full reader, including its filter,
selection, scroll position and keyboard focus. Return there to follow line
markers, comment, load images, mark files or submit a review. Refresh leaves
the comparison and checks the original source. Opening a saved review starts in Everything.

Since Last Review uses only a confirmed submission saved for this GitHub
pull request and reviewer. For a local Git comparison, Mark Review Done
records the installed head locally. It sends nothing and changes no file
marks. To continue a local review on a new head, choose its earlier tip at
the same root and base. Nothing links reviews just because their paths match.

Local comparisons and GitHub pull requests with no changed files keep diff
focus and the scope shortcut. A refused completion can offer Done Anyway…
in the picker. It opens a sheet with Back
selected. Each hidden submodule change has its own page, with full commit
IDs, old and new pointers and the exact path in code-font notes. Show path
bytes in order, escaping spaces, backslashes and non-printing or non-ASCII
bytes as `\xHH`. Split a long name between bytes, never inside an escape.
Keep each part and the action together in the scroll area. A fresh press
must see the entire group. Every page starts on Back. Going back or closing
the picker discards progress. Only the last acknowledgment can save.
If a pending save blocks that press, the page stays open. Saving requires
a fresh press once the review is ready.

## Where the pieces came from

The contrast maths and the solved inks are ported from rex-ox at commit
049eea12:

- `Rgb::luminance`, `Rgb::contrast_ratio`: `crates/gui/src/themes.rs`
  (`luminance`, `contrast_ratio`).
- `Rgb::mix` stepping, `Rgb::step_until`: `crates/gui/src/contrast.rs`
  (`readable`).
- `Skin::on`, `Skin::on_accent`: `crates/gui/src/theme.rs` (`on_color`,
  `ink_on`, `on_accent`).
- `Skin::focus_ring`: the 3:1 solver in
  `crates/gui/src/text_field_chrome.rs` (`field_focus_ring`).

The blocks follow rex-ox at the same commit:

- Buttons, segments, toggles, rows, cards and section headings:
  `crates/gui/src/settings_window/kit.rs`.
- Accessibility nodes: `crates/gui/src/a11y.rs`.
- Fields and the focus ring: `crates/gui/src/text_field_chrome.rs`.
- Chips and status marks: `crates/gui/src/chrome/badges.rs`.
- Anchored menus: `crates/gui/src/popover.rs`.
- Picker rows, sections and key hints:
  `crates/gui/src/palette/presentation.rs`.

Image textures follow `crates/gui/src/images.rs` at rex-ox commit 62522270:
the decoded picture is converted to BGRA with a one-texel copy of its edge
around it, and painted with its bounds grown by that border, so the atlas
never samples a neighbour's pixels at the picture's edge.

rex-ox's vendored renderer resolves `.SystemUIFont` through fontconfig to a
family with a real Bold (`select_system_ui_fallback`). diffz's pinned GPUI
has no such call, so `pick_ui_font` chooses the family from the installed
names instead.

Where diffz differs: inks and rings step toward the skin's own darkest or
lightest ink first, where rex-ox steps toward fixed black or white. diffz
goes on to pure black or white only when the skin's own extreme cannot
reach the ratio.
