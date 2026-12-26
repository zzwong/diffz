//! Rows and the containers they sit in: the list row a palette, picker, menu or panel
//! shows, section labels and headings, and the settings-style card of rows. The row
//! anatomy and match letters follow rex-ox's `palette/presentation.rs` at 049eea12; the
//! card and row follow its `settings_window/kit.rs`.
use super::controls::{ClickHandler, Shown, focus_ring, keycap_drawn, tab_stop};
use super::glyphs::{ARROW, with_arrows};
use super::tokens::{Role as Ty, *};
use super::tooltip::with_pointer_tooltip;
use super::type_style::TypeStyle;
use crate::theme::{Ground, Ink, Skin, Tone};
use gpui_kit::IntoElement;
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{Icon, IconName};
use gpui_kit::{Role, prelude::*, *};
use std::{ops::Range, rc::Rc};

/// Shared row treatment. The interactive inks are solved on the hover fill;
/// ListRow also checks its title, detail and tail on the resting fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowColors {
    pub fill: Option<Hsla>,
    pub hover: Option<Hsla>,
    pub title: Hsla,
    pub detail: Hsla,
    pub matched: Hsla,
    pub weight: FontWeight,
}

impl RowColors {
    /// Apply the solved row weight to a custom row element outside `ListRow`.
    pub fn apply_weight<E: Styled>(self, el: E) -> E {
        el.font_weight(self.weight)
    }
}

/// How a row looks for its cursor, current and enabled state. The cursor look wins when a
/// row is both, and the row keeps Semibold from being current.
pub fn row_colors(
    cursor: bool,
    current: bool,
    enabled: bool,
    title_role: Ty,
    skin: Skin,
    ground: Ground,
) -> RowColors {
    let weight = if current {
        FontWeight::SEMIBOLD
    } else {
        title_role.weight()
    };
    if cursor && enabled {
        let on = skin.on_accent();
        return RowColors {
            fill: Some(skin.accent),
            hover: None,
            title: on,
            detail: on,
            matched: on,
            weight,
        };
    }
    if current && enabled {
        let hover = skin.tint_hover(Tone::Accent, ground);
        return RowColors {
            fill: Some(skin.tint(Tone::Accent, ground)),
            hover: Some(hover),
            title: skin.ink(Ink::Text, hover),
            detail: skin.ink(Ink::Muted, hover),
            matched: skin.tone_ink(Tone::Accent, hover),
            weight,
        };
    }
    let hover = skin.control_hover(ground);
    let title = if enabled {
        skin.ink(Ink::Text, hover)
    } else {
        skin.ink(Ink::Faint, skin.ground(ground))
    };
    RowColors {
        fill: None,
        hover: enabled.then_some(hover),
        title,
        detail: skin.ink(Ink::Muted, hover),
        // Matched letters in a row that cannot run stay bold but are not lit, so the row
        // never reads as a live choice.
        matched: if enabled {
            skin.tone_ink(Tone::Accent, hover)
        } else {
            title
        },
        weight,
    }
}

/// Byte ranges of `text` that are in order, do not overlap and fall on character
/// boundaries. Anything else is dropped rather than risk a panic in the text layout.
pub fn clean_matches(text: &str, ranges: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        let fits = range.start < range.end
            && range.end <= text.len()
            && text.is_char_boundary(range.start)
            && text.is_char_boundary(range.end)
            && out.last().is_none_or(|last| last.end <= range.start);
        if fits {
            out.push(range.clone());
        }
    }
    out
}

/// The hover group of a row and its accessory, so both take the hover fill together.
const ROW_GROUP: &str = "design-list-row";

/// Independent navigation targets need space for their fill and focus ring.
/// Card separators are for settings rows, not for a list of destinations.
pub(crate) fn navigation_group(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .flex()
        .flex_col()
        .gap(SPACE_4)
}

/// One row of a list, picker or menu.
#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    skin: Skin,
    ground: Ground,
    role: Role,
    title: SharedString,
    path: bool,
    title_role: Ty,
    matches: Vec<Range<usize>>,
    detail: Option<SharedString>,
    wrap_detail: bool,
    leading: Option<AnyElement>,
    tail: Option<SharedString>,
    tail_mono: bool,
    keys: Vec<SharedString>,
    code: Option<SharedString>,
    chips: Vec<AnyElement>,
    opens: bool,
    cursor: bool,
    current: bool,
    list: Option<FocusHandle>,
    resting: bool,
    checked: bool,
    arrow_driven: bool,
    badges: Vec<AnyElement>,
    accessory: Option<AnyElement>,
    disabled: Option<SharedString>,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
    focus: Option<FocusHandle>,
    shown: Shown,
}

pub fn list_row(id: impl Into<ElementId>, title: impl Into<SharedString>, skin: Skin) -> ListRow {
    ListRow {
        id: id.into(),
        skin,
        ground: Ground::Surface,
        role: Role::ListItem,
        title: title.into(),
        path: false,
        title_role: Ty::Body,
        matches: Vec::new(),
        detail: None,
        wrap_detail: false,
        leading: None,
        tail: None,
        tail_mono: false,
        keys: Vec::new(),
        code: None,
        chips: Vec::new(),
        opens: false,
        cursor: false,
        current: false,
        list: None,
        resting: false,
        checked: false,
        arrow_driven: false,
        badges: Vec::new(),
        accessory: None,
        disabled: None,
        tooltip: None,
        on_click: None,
        focus: None,
        shown: Shown::Live,
    }
}

impl ListRow {
    /// What the pointer rests on says: the full text of a title the row has to cut off, or
    /// the action of a row whose title does not name it. Assistive tech reads it as the
    /// row's description when the row has no detail line.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    /// The role assistive technology hears: a list item unless the row is in a menu.
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// Titles of rows the reader picks from, as in the palette, are Medium.
    pub fn pickable(mut self) -> Self {
        self.title_role = Ty::BodyMedium;
        self
    }

    /// Keep the filename at the visible edge and offer the uncut path on hover.
    pub fn path(mut self) -> Self {
        self.path = true;
        self.tooltip = Some(self.title.clone());
        self
    }

    /// Byte ranges of the title that matched a search; they are drawn Bold.
    pub fn matches(mut self, ranges: Vec<Range<usize>>) -> Self {
        self.matches = ranges;
        self
    }

    pub(crate) fn lens_summary(self, summary: impl Into<SharedString>) -> Self {
        let summary = summary.into();
        if summary.is_empty() {
            self
        } else if summary.chars().count() > 24 {
            self.wrapped_detail(summary)
        } else {
            self.tail(summary)
        }
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Let a summary grow with its text in lists with variable row heights.
    pub(crate) fn wrapped_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.wrap_detail = true;
        self.detail(detail)
    }

    pub fn leading(mut self, el: impl IntoElement) -> Self {
        self.leading = Some(el.into_any_element());
        self
    }

    pub fn tail(mut self, tail: impl Into<SharedString>) -> Self {
        self.tail = Some(tail.into());
        self
    }

    /// Draws the tail in the code font, for text that is code, such as a fence.
    pub fn tail_mono(mut self) -> Self {
        self.tail_mono = true;
        self
    }

    /// A short identifier before the title in the code font and the detail ink, such as a
    /// commit's short SHA. It never shrinks, so the title gives way first.
    pub fn code(mut self, code: impl Into<SharedString>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// A line of chips or small facts under the title and detail, such as a commit's
    /// trailers, a finding's state or a date. Build chips on the row's ground.
    pub fn chips(mut self, chips: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.chips
            .extend(chips.into_iter().map(IntoElement::into_any_element));
        self
    }

    /// The key that runs the row, drawn as a keycap at its end.
    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.keys = vec![key.into()];
        self
    }

    /// Several keys, one keycap each, for a row that two keys run.
    pub fn keys(mut self, keys: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.keys = keys.into_iter().map(Into::into).collect();
        self
    }

    /// The row opens a second step, so it ends in a chevron.
    pub fn opens(mut self) -> Self {
        self.opens = true;
        self
    }

    /// Where the keyboard acts: a solid accent pill.
    pub fn cursor(mut self, cursor: bool) -> Self {
        self.cursor = cursor;
        self
    }

    /// The selected row of a list whose selection the main view follows. It is current, and
    /// takes the cursor look only while keys move the selection inside `list`.
    pub fn selected_in(mut self, selected: bool, list: &FocusHandle) -> Self {
        self.cursor = selected;
        self.current = selected;
        self.list = Some(list.clone());
        self
    }

    /// What the main view shows: the accent tint, in Semibold.
    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    /// The row is the one in use, such as the theme that is applied: a check ends it. It is
    /// told apart from the cursor, which can be on another row.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// The row is reached with the arrow keys of the field or list above it, which keep the
    /// cursor, so Tab passes over it. A click still picks it.
    pub fn arrow_driven(mut self) -> Self {
        self.arrow_driven = true;
        self
    }

    /// A chip before the tail, so tails still line up down the list.
    pub fn badge(mut self, el: impl IntoElement) -> Self {
        self.badges.push(el.into_any_element());
        self
    }

    /// A second control in the row, such as a button. It is its own tab stop beside the row,
    /// never inside the row's own button.
    pub fn accessory(mut self, el: impl IntoElement) -> Self {
        self.accessory = Some(el.into_any_element());
        self
    }

    /// The row cannot be picked; `reason` takes the place of the detail line.
    pub fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }

    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    pub(crate) fn colors(&self) -> RowColors {
        row_colors(
            self.cursor && !self.resting,
            self.current,
            self.disabled.is_none(),
            self.title_role,
            self.skin,
            self.ground,
        )
    }

    /// Keep a stable ink across hover when it reads on both fills. On mid-tone
    /// grounds the two fills can require opposite ends of the palette.
    pub(crate) fn resting_labels(&self, colors: RowColors) -> (Hsla, Hsla) {
        if self.shown == Shown::Hover || colors.hover.is_none() {
            return (colors.title, colors.detail);
        }
        let fill = colors.fill.unwrap_or_else(|| self.skin.ground(self.ground));
        (
            self.skin.row_ink(colors.title, Ink::Text, fill),
            self.skin.row_ink(colors.detail, Ink::Muted, fill),
        )
    }

    /// The pressable part of the row, as assistive technology sees it.
    pub fn main(&mut self) -> Stateful<Div> {
        let colors = self.colors();
        self.main_with_labels(colors, self.resting_labels(colors))
    }

    fn main_with_labels(
        &mut self,
        colors: RowColors,
        (title_ink, detail_ink): (Hsla, Hsla),
    ) -> Stateful<Div> {
        let skin = self.skin;
        let detail = self.disabled.clone().or_else(|| self.detail.clone());
        let two_lines = detail.is_some() || !self.chips.is_empty();
        let highlights: Vec<_> = clean_matches(&self.title, &self.matches)
            .into_iter()
            .map(|range| {
                (
                    range,
                    HighlightStyle {
                        color: Some(colors.matched),
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let title = if !self.path && self.title.contains(ARROW) {
            with_arrows(&self.title, title_ink)
                .test_text(self.title.clone())
                .into_any_element()
        } else {
            StyledText::new(self.title.clone())
                .with_highlights(highlights)
                .into_any_element()
        };
        let code = self.code.clone().map(|code| {
            div()
                .flex_shrink_0()
                .ty(self.title_role)
                .mono()
                .text_color(colors.detail)
                .whitespace_nowrap()
                .child(code)
        });
        let chips = std::mem::take(&mut self.chips);
        let caps = (!self.keys.is_empty()).then(|| {
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(SPACE_4)
                .children(self.keys.iter().map(|key| {
                    keycap_drawn(
                        key.clone(),
                        colors.detail,
                        if self.cursor && !self.resting {
                            colors.title
                        } else {
                            skin.border
                        },
                    )
                }))
        });
        div()
            .id(self.id.clone())
            .role(self.role)
            .aria_label(if self.checked {
                SharedString::from(format!("{}, in use", self.title))
            } else {
                self.title.clone()
            })
            .when_some(
                detail
                    .clone()
                    .or_else(|| self.tooltip.clone())
                    .or_else(|| self.tail.clone()),
                |d, text| d.aria_description(text),
            )
            .when(self.cursor, |d| d.aria_selected(true))
            .when(!self.keys.is_empty(), |d| {
                d.aria_keyshortcuts(self.keys.join(" "))
            })
            .flex_1()
            .min_w_0()
            .min_h(if two_lines {
                ROW_HEIGHT_TWO_LINE
            } else {
                ROW_HEIGHT
            })
            .px(SPACE_8)
            .py(if two_lines { px(3.) } else { SPACE_4 })
            .flex()
            .items_center()
            .gap(SPACE_8)
            .rounded(RADIUS_MD)
            .when_some(self.leading.take(), |d, leading| {
                d.child(
                    div()
                        .min_w(ICON_SIZE)
                        .min_h(ICON_SIZE)
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(colors.detail)
                        .child(leading),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(SPACE_2)
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_baseline()
                            .gap(SPACE_6)
                            .children(code)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(self.title_role)
                                    .font_weight(colors.weight)
                                    .overflow_hidden()
                                    .map(|d| {
                                        if self.path {
                                            d.text_ellipsis_start()
                                        } else {
                                            d.text_ellipsis()
                                        }
                                    })
                                    .whitespace_nowrap()
                                    .text_color(title_ink)
                                    .child(title),
                            ),
                    )
                    .when_some(detail, |d, detail| {
                        let body = if detail.contains(ARROW) {
                            with_arrows(&detail, detail_ink)
                                .test_text(detail.clone())
                                .into_any_element()
                        } else {
                            div().child(detail).into_any_element()
                        };
                        d.child(
                            div()
                                .ty(Ty::Caption)
                                .overflow_hidden()
                                .map(|d| {
                                    if self.wrap_detail {
                                        d.whitespace_normal()
                                    } else {
                                        d.text_ellipsis().whitespace_nowrap()
                                    }
                                })
                                .text_color(detail_ink)
                                .child(body),
                        )
                    })
                    .when(!chips.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(SPACE_4)
                                .pt(SPACE_2)
                                .children(chips),
                        )
                    }),
            )
            .children(
                std::mem::take(&mut self.badges)
                    .into_iter()
                    .map(|badge| div().flex_shrink_0().child(badge)),
            )
            .when_some(self.tail.clone(), |d, tail| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .ty(Ty::Caption)
                        .text_color(detail_ink)
                        .when(self.tail_mono, |d| d.mono())
                        .whitespace_nowrap()
                        .child(tail),
                )
            })
            .children(caps)
            .when(self.checked, |d| {
                d.child(
                    Icon::new(IconName::Check)
                        .size(ICON_SIZE_SMALL)
                        .text_color(colors.title),
                )
            })
            .when(self.opens, |d| {
                d.child(
                    Icon::new(IconName::ChevronRight)
                        .size(ICON_SIZE_SMALL)
                        .text_color(colors.detail),
                )
            })
    }
}

impl RenderOnce for ListRow {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = (self.on_click.is_some() || self.accessory.is_some())
            .then(|| std::sync::Arc::new(self.id.clone()));
        // In a menu the keyboard's place is the cursor pill, as in a picker, not a ring.
        if let Some(id) = &id
            && self.role == Role::MenuItem
            && self.disabled.is_none()
            && self.on_click.is_some()
        {
            let handle = match self.focus.take() {
                Some(handle) => handle,
                None => window
                    .use_keyed_state(
                        ElementId::NamedChild(id.clone(), "focus".into()),
                        cx,
                        |_, cx| cx.focus_handle(),
                    )
                    .read(cx)
                    .clone(),
            };
            self.cursor |= handle.is_focused(window);
            self.focus = Some(handle);
        }
        if let Some(list) = self.list.take() {
            self.resting = !(window.last_input_was_keyboard() && list.contains_focused(window, cx));
        }
        let mut colors = self.colors();
        let mut labels = self.resting_labels(colors);
        let Some(id) = id else {
            if self.shown != Shown::Hover {
                colors.hover = None;
            }
            return self.frame(colors, labels).into_any_element();
        };
        // GPUI keys the implicit focus handle by the whole path. Keep the frame
        // in that path even when becoming current changes the hover treatment.
        let key = ElementId::NamedChild(id, "row-hover".into());
        let hover = if let Some(fill) = colors.hover
            && labels != (colors.title, colors.detail)
        {
            // Group hover paints the current fill, but text layout only sees the last
            // mouse move. Use one state for both when scrolling moves the row.
            let hover = window.use_keyed_state(key.clone(), cx, |_, _| false);
            colors.hover = None;
            if *hover.read(cx) {
                colors.fill = Some(fill);
                labels = (colors.title, colors.detail);
            }
            Some(hover)
        } else {
            None
        };
        self.frame(colors, labels)
            .id(key)
            .when_some(hover, |d, hover| {
                // GPUI remembers the last hover on the listener's element. Drop it
                // with the ink state so both restart together under a still pointer.
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .id("ink-hover")
                        .on_hover(move |over, _, cx| hover.write(cx, *over)),
                )
            })
            .into_any_element()
    }
}

impl ListRow {
    fn frame(mut self, colors: RowColors, labels: (Hsla, Hsla)) -> Div {
        let skin = self.skin;
        let enabled = self.disabled.is_none();
        let ring = focus_ring(skin, self.ground);
        let shown = self.shown;
        let mut main = self.main_with_labels(colors, labels);
        if let (true, Some(on_click)) = (enabled, self.on_click.clone()) {
            if !self.arrow_driven {
                main = tab_stop(main, self.focus.as_ref());
            }
            main = main
                .cursor_pointer()
                .capture_key_down(|event, window, _| {
                    if event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        window.prevent_default();
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(move |event, window, cx| on_click(event, window, cx));
            main = if self.role == Role::MenuItem || self.arrow_driven {
                main
            } else if shown == Shown::Focus {
                main.shadow(ring)
            } else {
                main.focus_visible(move |s| s.shadow(ring))
            };
        }
        let fill = match (shown, colors.hover) {
            (Shown::Hover, Some(hover)) => Some(hover),
            _ => colors.fill,
        };
        // The pressable part paints the row's fill too. Its focus ring has a gap drawn in the
        // ground colour under it, which would otherwise cover the fill of the row around it.
        let main = main
            .when_some(fill, |d, fill| d.bg(fill))
            .when_some(colors.hover, |d, hover| {
                d.group_hover(ROW_GROUP, move |s| s.bg(hover))
            })
            .when_some(self.tooltip.take(), |d, text| {
                with_pointer_tooltip(d, text, skin)
            });
        let control = crate::design::a11y::Control::new(main, enabled).observed();
        div()
            .group(ROW_GROUP)
            .flex()
            .items_center()
            .gap(SPACE_4)
            .rounded(RADIUS_MD)
            .when_some(fill, |d, fill| d.bg(fill))
            .when_some(colors.hover, |d, hover| d.hover(move |s| s.bg(hover)))
            .child(control)
            .when_some(self.accessory.take(), |d, accessory| {
                d.child(div().flex_shrink_0().pr(SPACE_4).child(accessory))
            })
    }
}

/// A label over a group of rows, in Muted Semibold at caption size.
pub fn section_label(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Heading)
        .aria_level(3)
        .aria_label(text.clone())
        .px(SPACE_8)
        .pt(SPACE_8)
        .pb(SPACE_4)
        .ty(Ty::CaptionStrong)
        .text_color(skin.ink(Ink::Muted, skin.ground(ground)))
        .child(text)
}

/// `section_label` for a panel whose lists are framed: it starts on the same edge as the
/// section heading above it.
pub fn panel_label(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    section_label(id, text, skin, ground).px(TEXT_EDGE)
}

/// The heading of a section, with an optional count and an action at its end. It keeps 20 px
/// above it unless it is the first thing in its container.
#[derive(IntoElement)]
pub struct SectionHeading {
    id: ElementId,
    title: SharedString,
    skin: Skin,
    ground: Ground,
    count: Option<SharedString>,
    action: Option<AnyElement>,
    first: bool,
}

pub fn section_heading(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    skin: Skin,
) -> SectionHeading {
    SectionHeading {
        id: id.into(),
        title: title.into(),
        skin,
        ground: Ground::Surface,
        count: None,
        action: None,
        first: false,
    }
}

impl SectionHeading {
    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn count(mut self, count: impl Into<SharedString>) -> Self {
        self.count = Some(count.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    pub fn first(mut self) -> Self {
        self.first = true;
        self
    }

    pub fn heading(&self) -> Stateful<Div> {
        let fill = self.skin.ground(self.ground);
        div()
            .id(self.id.clone())
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(self.title.clone())
            .when(!self.first, |d| d.mt(SPACE_20))
            .mb(SPACE_8)
            .px(TEXT_EDGE)
            .min_h(CONTROL_HEIGHT)
            .flex()
            .items_center()
            .gap(SPACE_8)
            .child(
                div()
                    .min_w_0()
                    .ty(Ty::Heading)
                    .text_color(self.skin.ink(Ink::Text, fill))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(self.title.clone()),
            )
            .when_some(self.count.clone(), |d, count| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .ty(Ty::Caption)
                        .text_color(self.skin.ink(Ink::Muted, fill))
                        .child(count),
                )
            })
    }
}

impl RenderOnce for SectionHeading {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let action = self.action.take();
        self.heading().child(div().flex_1()).children(action)
    }
}

/// A raised card of rows split by inset lines. Rows inside it sit on `Ground::Raised`.
#[derive(IntoElement)]
pub struct Card {
    id: ElementId,
    label: SharedString,
    skin: Skin,
    rows: Vec<AnyElement>,
    flat: bool,
}

pub fn card(id: impl Into<ElementId>, label: impl Into<SharedString>, skin: Skin) -> Card {
    Card {
        id: id.into(),
        label: label.into(),
        skin,
        rows: Vec::new(),
        flat: false,
    }
}

impl Card {
    /// The rows without the card's own fill, line and corners, for a surface that already is
    /// a card, such as a popover. The inset lines between rows stay, so a card never sits
    /// inside a card.
    pub fn flat(mut self) -> Self {
        self.flat = true;
        self
    }

    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = impl IntoElement>) -> Self {
        self.rows
            .extend(rows.into_iter().map(IntoElement::into_any_element));
        self
    }

    pub fn frame(&self) -> Stateful<Div> {
        let frame = div()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .flex()
            .flex_col();
        if self.flat {
            return frame;
        }
        frame
            .rounded(RADIUS_LG)
            .bg(self.skin.ground(Ground::Raised))
            .border_1()
            .border_color(self.skin.border)
    }
}

impl RenderOnce for Card {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let total = self.rows.len();
        let line = self.skin.border;
        let mut frame = self.frame();
        for (ix, row) in self.rows.into_iter().enumerate() {
            frame = frame.child(row);
            if ix + 1 < total {
                frame = frame.child(div().mx(SPACE_12).h(px(1.)).flex_shrink_0().bg(line));
            }
        }
        frame
    }
}

/// A row of a card: its label and an optional subtitle on the left, a control on the right.
/// It grows with its text and keeps 8 px above and below.
#[derive(IntoElement)]
pub struct Row {
    id: ElementId,
    label: SharedString,
    subtitle: Option<SharedString>,
    control: Option<AnyElement>,
    skin: Skin,
    ground: Ground,
}

pub fn row(id: impl Into<ElementId>, label: impl Into<SharedString>, skin: Skin) -> Row {
    Row {
        id: id.into(),
        label: label.into(),
        subtitle: None,
        control: None,
        skin,
        ground: Ground::Raised,
    }
}

impl Row {
    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn frame(&self) -> Stateful<Div> {
        let fill = self.skin.ground(self.ground);
        div()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .when_some(self.subtitle.clone(), |d, s| d.aria_description(s))
            .px(SPACE_12)
            .py(SPACE_8)
            .min_h(ROW_HEIGHT)
            .flex()
            .items_center()
            .gap(SPACE_12)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(SPACE_2)
                    .child(
                        div()
                            .ty(Ty::Body)
                            .text_color(self.skin.ink(Ink::Text, fill))
                            .child(self.label.clone()),
                    )
                    .when_some(self.subtitle.clone(), |d, subtitle| {
                        d.child(
                            div()
                                .ty(Ty::Caption)
                                .text_color(self.skin.ink(Ink::Muted, fill))
                                .child(subtitle),
                        )
                    }),
            )
    }
}

impl RenderOnce for Row {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let control = self.control.take();
        self.frame().when_some(control, |d, control| {
            d.child(div().flex_shrink_0().flex().items_center().child(control))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn evidence_paths_keep_the_filename_and_offer_the_complete_path() {
        let [picture, first, second] = crate::review_panels::evidence_rows(Skin::new(true));
        assert!(!picture.path);
        for (row, file) in [(first, "wide.png"), (second, "compact.png")] {
            let full = format!("assets/images/new-design/shared/common/screens/{file}");
            assert!(row.path);
            assert_eq!(row.title.as_str(), full);
            assert_eq!(row.tooltip.as_deref(), Some(full.as_str()));
        }
    }

    #[gpui_kit::test]
    fn a_followed_selection_is_solid_only_while_keys_move_it(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;

        struct Sample(FocusHandle);
        impl Render for Sample {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let skin = Skin::new(true);
                div().size_full().track_focus(&self.0).child(
                    div().underline().child(
                        list_row("row", "Result", skin)
                            .selected_in(true, &self.0)
                            .on_click(|_, _, _| {}),
                    ),
                )
            }
        }
        let skin = Skin::new(true);
        let (view, visual) = cx.add_window_view(|_, cx| Sample(cx.focus_handle()));
        let solid = |w: &mut Window, c: &mut App| {
            w.render_frame(c);
            assert_eq!(w.find("row").selected(), Some(true));
            w.painted_quads()
                .iter()
                .any(|q| q.background.as_solid() == Some(skin.accent))
        };
        visual.simulate_click(point(px(20.), px(10.)), Default::default());
        assert!(!visual.update(solid));
        visual.update(|w, c| view.read(c).0.clone().focus(w, c));
        visual.simulate_keystrokes("down");
        assert!(visual.update(solid));
    }

    #[gpui_kit::test]
    fn wrapped_summaries_grow_without_changing_fixed_height_rows(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;

        struct Sample;
        impl Render for Sample {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let detail = "1 line widens what an agent or workflow may do";
                let row = |id| list_row(id, "Permissions", Skin::new(true)).on_click(|_, _, _| {});
                div()
                    .w(px(140.))
                    .child(row("fixed").detail(detail))
                    .child(row("wrapped").wrapped_detail(detail))
                    .child(row("next"))
            }
        }
        let (_, visual) = cx.add_window_view(|_, _| Sample);
        visual.update(|w, cx| {
            w.render_frame(cx);
            let fixed = w.find("fixed").bounds();
            let wrapped = w.find("wrapped").bounds();
            assert!(wrapped.size.height > fixed.size.height);
            assert!(wrapped.bottom() <= w.find("next").bounds().top());
        });
    }

    #[gpui_kit::test]
    fn a_row_switches_ink_during_text_layout_and_switches_back(cx: &mut TestAppContext) {
        use diffz_core::{palette::Palette, theme::Theme};
        use gpui_kit::test::TestWindowExt;

        struct Sample(Skin, bool);
        impl Sample {
            fn row(&self) -> ListRow {
                list_row("row", "Evidence", self.0)
                    .on(Ground::Raised)
                    .current(self.1)
                    .detail("Show in Diff")
                    .tail("11")
                    .on_click(|_, _, _| {})
            }
        }
        impl Render for Sample {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .id("list")
                    .h(px(120.))
                    .overflow_y_scroll()
                    .bg(self.0.raised)
                    .child(div().id("outside").test_support().h(px(40.)))
                    // Underlines inherit the shaped text's ink and are observable after paint.
                    .child(div().underline().child(self.row()))
                    .child(div().h(px(120.)))
            }
        }
        for (selection, current) in [("#6c6c6c", false), ("#6c6c6c", true), ("#696969", true)] {
            let palette = include_str!("../../../core/tests/fixtures/themes/gruvbox/colors.toml")
                .replace("#504945", selection);
            let skin = Skin::from_theme(&Theme::from_palette(Palette::parse(&palette).unwrap()));
            let sample = Sample(skin, current);
            let row = sample.row();
            let colors = row.colors();
            let check = |w: &Window, hovered: bool| {
                let (title, detail) = if hovered {
                    (colors.title, colors.detail)
                } else {
                    row.resting_labels(colors)
                };
                let lines = w.painted_underlines();
                assert_eq!(lines.len(), 3, "title, detail and count: {lines:?}");
                assert_eq!(lines.iter().filter(|l| l.color == title).count(), 1);
                assert_eq!(lines.iter().filter(|l| l.color == detail).count(), 2);
                assert_eq!(
                    w.painted_quads()
                        .iter()
                        .any(|q| q.background.as_solid() == colors.hover),
                    hovered
                );
            };
            let (view, visual) = cx.add_window_view(|_, _| sample);
            let position = visual.update(|w, cx| {
                for target in ["outside", "row", "outside", "row"] {
                    w.render_frame(cx);
                    w.hover(target, cx);
                    w.render_frame(cx);
                    check(w, target == "row");
                }
                w.mouse_position()
            });
            for (dy, hovered) in [(-40., false), (40., true)] {
                visual.simulate_event(ScrollEvent {
                    position,
                    delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                    ..Default::default()
                });
                visual.run_until_parked();
                visual.update(|w, cx| {
                    w.render_frame(cx);
                    assert_eq!(w.mouse_position(), position);
                    assert_eq!(w.find("row").bounds().contains(&position), hovered);
                    check(w, hovered);
                });
            }
            // Only the current row needs separate hover inks on #696969.
            for next in [!current, current] {
                visual.update(|w, cx| {
                    view.update(cx, |sample, cx| {
                        sample.1 = next;
                        cx.notify();
                    });
                    w.render_frame(cx);
                });
                visual.run_until_parked();
            }
            visual.update(|w, cx| {
                w.render_frame(cx);
                assert_eq!(w.mouse_position(), position);
                check(w, true);
            });
        }
    }

    #[test]
    fn built_in_list_states_keep_stable_title_and_detail_inks() {
        for skin in [Skin::new(true), Skin::new(false)] {
            for on in Ground::ALL {
                for current in [false, true] {
                    let row = || list_row("sample", "File", skin).on(on).current(current);
                    for sample in [
                        row(),
                        row().shown(Shown::Hover),
                        row().shown(Shown::Focus),
                        row().cursor(true),
                        row().disabled("Unavailable"),
                    ] {
                        let colors = sample.colors();
                        assert_eq!(sample.resting_labels(colors), (colors.title, colors.detail));
                    }
                }
            }
        }
    }

    #[test]
    fn a_row_can_be_cursor_and_current_at_once() {
        for dark in [true, false] {
            let skin = Skin::new(dark);
            let both = row_colors(true, true, true, Ty::Body, skin, Ground::Raised);
            let cursor = row_colors(true, false, true, Ty::Body, skin, Ground::Raised);
            let current = row_colors(false, true, true, Ty::Body, skin, Ground::Raised);
            assert_eq!(both.fill, Some(skin.accent), "the cursor look wins");
            assert_eq!(both.title, skin.on_accent());
            assert_eq!(both.weight, FontWeight::SEMIBOLD, "and it stays Semibold");
            assert_eq!(cursor.weight, FontWeight::NORMAL);
            assert_eq!(current.fill, Some(skin.tint(Tone::Accent, Ground::Raised)));
            assert_eq!(current.weight, FontWeight::SEMIBOLD);
        }
    }

    #[test]
    fn a_current_row_keeps_its_tint_under_the_pointer() {
        let skin = Skin::new(true);
        let current = row_colors(false, true, true, Ty::Body, skin, Ground::Surface);
        assert_eq!(
            current.hover,
            Some(skin.tint_hover(Tone::Accent, Ground::Surface))
        );
        let cursor = row_colors(true, false, true, Ty::Body, skin, Ground::Surface);
        assert_eq!(
            cursor.hover, None,
            "the cursor pill does not change under the pointer"
        );
    }

    #[test]
    fn match_ranges_that_could_panic_are_dropped() {
        let text = "héllo world";
        let none = Vec::<Range<usize>>::new();
        assert_eq!(clean_matches(text, &[0..1, 3..5]), vec![0..1, 3..5]);
        assert_eq!(clean_matches(text, std::slice::from_ref(&(1..2))), none);
        assert_eq!(clean_matches(text, &[3..5, 0..1]), vec![3..5]);
        assert_eq!(clean_matches(text, std::slice::from_ref(&(0..99))), none);
        assert_eq!(clean_matches(text, std::slice::from_ref(&(2..2))), none);
    }
}
