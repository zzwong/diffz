//! Buttons, segmented controls, switches, keycaps, chips, status marks, fields and
//! disclosures. Each block takes the `Skin` and the ground it sits on, solves its inks for
//! the fill it paints, and sets its own accessibility role and label.
//!
//! The anatomy follows rex-ox at 049eea12: `settings_window/kit.rs` (buttons, the switch,
//! segments), `text_field_chrome.rs` (the field frame and its ring), `chrome/badges.rs`
//! (status marks, drawn static here).
use super::a11y::Control;
use super::tokens::{Role as Ty, *};
use super::tooltip::{next_bar_clearance, with_tooltip, with_tooltip_clearance};
use super::type_style::TypeStyle;
use crate::icons::AppIcon;
use crate::theme::{Ground, Ink, Skin, Tone};
use gpui_kit::IntoElement;
use gpui_kit::component::{
    Icon, IconName,
    input::{Input, InputState, Textarea, TextareaState},
};
use gpui_kit::{Role, prelude::*, *};
use std::{rc::Rc, time::Duration};

pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub type PickHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;
/// Learns the reason a disabled control gives while the pointer rests on it, and `None`
/// when the pointer leaves. A status bar shows it where the control has no room for it.
pub type ReasonHandler = Rc<dyn Fn(Option<SharedString>, &mut Window, &mut App)>;

/// How long a copy button says "Copied" after a click.
pub const COPIED_FOR: Duration = Duration::from_secs(2);
pub const COPIED_LABEL: &str = "Copied";

/// A state the gallery draws without a pointer or keyboard: the hover fill or the focus
/// ring, as they look when live.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    Live,
    Hover,
    Focus,
}

/// The 2 px focus ring with a 1 px gap of the ground between it and the control. Shadows
/// take no layout space, so focus never moves anything.
pub fn focus_ring(skin: Skin, ground: Ground) -> Vec<BoxShadow> {
    ring_shadows(skin.focus_ring(ground), skin.ground(ground))
}

fn ring_shadows(ring: Hsla, gap: Hsla) -> Vec<BoxShadow> {
    let solid = |color: Hsla, spread: f32| BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    vec![solid(ring, 3.), solid(gap, 1.)]
}

/// Adds the focus ring for keyboard focus, or always when the gallery shows it.
pub(crate) fn with_ring<E: InteractiveElement + Styled>(
    el: E,
    ring: Vec<BoxShadow>,
    shown: Shown,
) -> E {
    if shown == Shown::Focus {
        el.shadow(ring)
    } else {
        el.focus_visible(move |s| s.shadow(ring))
    }
}

/// Makes a control a tab stop. With `handle` the caller can move focus to the control and
/// ask whether it has it, as an overlay does to give focus back to its anchor.
pub(crate) fn tab_stop(el: Stateful<Div>, handle: Option<&FocusHandle>) -> Stateful<Div> {
    match handle {
        Some(handle) => el.track_focus(&handle.clone().tab_stop(true)),
        None => el.focusable().tab_stop(true),
    }
}

/// A row can contain several tab stops. Follow a new keyboard stop, but
/// leave wheel scrolling alone while focus stays put.
#[derive(IntoElement)]
pub(crate) struct RevealRow {
    id: ElementId,
    scroll: ScrollHandle,
    row: AnyElement,
}

pub(crate) fn reveal_row(
    id: impl Into<ElementId>,
    scroll: &ScrollHandle,
    row: impl IntoElement,
) -> RevealRow {
    RevealRow {
        id: id.into(),
        scroll: scroll.clone(),
        row: row.into_any_element(),
    }
}

impl RenderOnce for RevealRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, cx| {
            (
                cx.focus_handle(),
                std::cell::Cell::new(None::<WeakFocusHandle>),
            )
        });
        let (scope, previous) = state.read(cx);
        let focus = window.focused(cx).filter(|f| scope.contains(f, window));
        let old = previous.replace(focus.as_ref().map(FocusHandle::downgrade));
        let reveal = window.last_input_was_keyboard()
            && focus.is_some_and(|f| old.is_none_or(|old| old != f));
        div()
            .track_focus(scope)
            .flex_shrink_0()
            .child(self.row)
            .when(reveal, |d| {
                d.on_children_prepainted(move |bounds, w, _| {
                    super::reveal_media_bounds(&self.scroll, bounds[0].dilate(SPACE_4), w);
                })
            })
    }
}

/// Each edge touches a different ground. Offset the ring and gap onto just
/// that side so even a theme with opposite light and dark grounds works.
pub(crate) fn splitter_ring(skin: Skin, panel_left: bool) -> Vec<BoxShadow> {
    let mut shadows = Vec::new();
    for left in [true, false] {
        let ground = if left == panel_left {
            Ground::Surface
        } else {
            Ground::Base
        };
        for mut shadow in focus_ring(skin, ground) {
            shadow.offset.x = if left {
                -shadow.spread_radius
            } else {
                shadow.spread_radius
            };
            shadow.spread_radius = px(0.);
            shadows.push(shadow);
        }
    }
    shadows
}

pub fn splitter_step(key: &str) -> Option<Pixels> {
    match key {
        "left" => Some(-SPACE_16),
        "right" => Some(SPACE_16),
        _ => None,
    }
}

/// The focus ring surrounds the same six-pixel strip that accepts a drag.
pub fn panel_splitter(
    id: &'static str,
    name: &'static str,
    focus: &FocusHandle,
    skin: Skin,
    panel_left: bool,
) -> Stateful<Div> {
    let strip = div()
        .id(id)
        .role(Role::Splitter)
        .aria_label(name)
        .aria_description("Use Left and Right to resize the panel.")
        .w(SPACE_6)
        .h_full()
        .flex_shrink_0()
        .cursor_col_resize()
        .hover(|s| s.bg(skin.accent));
    with_ring(
        tab_stop(strip, Some(focus)),
        splitter_ring(skin, panel_left),
        Shown::Live,
    )
}

pub(super) fn icon_el(icon: Icon, size: Pixels, color: Hsla) -> Icon {
    icon.size(size).text_color(color)
}

fn caption(text: SharedString, skin: Skin, ground: Ground) -> Div {
    div()
        .ty(Ty::Caption)
        .text_color(skin.ink(Ink::Muted, skin.ground(ground)))
        .child(text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    /// No fill until the pointer rests on it: toolbars and footers.
    Quiet,
    Neutral,
    /// The accent as a tint: a recommended action that is not the main one.
    Accent,
    /// The one main action of a dialog.
    Primary,
    Danger,
}

impl ButtonStyle {
    pub const ALL: [ButtonStyle; 5] = [
        ButtonStyle::Quiet,
        ButtonStyle::Neutral,
        ButtonStyle::Accent,
        ButtonStyle::Primary,
        ButtonStyle::Danger,
    ];
}

/// Where a disabled control says why.
#[derive(Clone)]
enum ReasonAt {
    Tooltip,
    Below,
    Beside,
    Elsewhere(ReasonHandler),
}

/// The fill, hover fill, line and ink of a button in one state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonColors {
    pub fill: Hsla,
    pub hover: Hsla,
    pub line: Hsla,
    pub ink: Hsla,
    pub hover_ink: Hsla,
}

/// The colours of a button. A disabled button is the faint ink on the neutral control fill
/// whatever its style, so that it never reads as a live choice and needs no opacity.
pub fn button_colors(
    style: ButtonStyle,
    selected: bool,
    enabled: bool,
    skin: Skin,
    ground: Ground,
) -> ButtonColors {
    let clear = gpui_kit::transparent_black();
    let solved = |fill: Hsla, hover: Hsla, line: Hsla, ink: &dyn Fn(Hsla) -> Hsla| ButtonColors {
        fill,
        hover,
        line,
        ink: ink(if fill == clear {
            skin.ground(ground)
        } else {
            fill
        }),
        hover_ink: ink(hover),
    };
    if !enabled {
        let fill = skin.control(ground);
        return solved(fill, fill, skin.border, &|f| skin.ink(Ink::Faint, f));
    }
    let tinted = |tone: Tone| {
        solved(
            skin.tint(tone, ground),
            skin.tint_hover(tone, ground),
            skin.tint_border(tone, ground),
            &|f| skin.tone_ink(tone, f),
        )
    };
    match (style, selected) {
        (ButtonStyle::Quiet, false) => solved(clear, skin.control_hover(ground), clear, &|f| {
            skin.ink(Ink::Text, f)
        }),
        (ButtonStyle::Quiet, true) => {
            let mut colors = tinted(Tone::Accent);
            colors.line = clear;
            colors
        }
        (ButtonStyle::Neutral, false) => solved(
            skin.control(ground),
            skin.control_hover(ground),
            skin.border,
            &|f| skin.ink(Ink::Text, f),
        ),
        (ButtonStyle::Neutral, true) | (ButtonStyle::Accent, _) => tinted(Tone::Accent),
        (ButtonStyle::Primary, _) => ButtonColors {
            fill: skin.accent,
            hover: skin.accent_hover(),
            line: skin.accent,
            ink: skin.on_accent(),
            hover_ink: skin.on_accent(),
        },
        (ButtonStyle::Danger, _) => tinted(Tone::Danger),
    }
}

/// Says "Copied" on a copy button for `COPIED_FOR` after each copy. A later copy restarts
/// the wait, so the label never reverts early.
#[derive(Default)]
pub struct CopyFeedback {
    showing: bool,
    generation: u64,
}

impl CopyFeedback {
    pub fn showing(&self) -> bool {
        self.showing
    }

    pub fn copied(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.showing = true;
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |feedback, cx| {
                if feedback.generation == generation {
                    feedback.showing = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

/// A push button. Build one with `button` or `icon_button`.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    skin: Skin,
    ground: Ground,
    style: ButtonStyle,
    at_text_edge: bool,
    label: Option<SharedString>,
    icon: Option<Icon>,
    tile: bool,
    a11y_label: Option<SharedString>,
    tooltip: Option<SharedString>,
    tooltip_clearance: Pixels,
    key: Option<SharedString>,
    selected: Option<bool>,
    disabled: Option<SharedString>,
    reason: ReasonAt,
    copies: Option<SharedString>,
    on_click: Option<ClickHandler>,
    max_width: Option<Pixels>,
    focus: Option<FocusHandle>,
    shown: Shown,
}

/// A labelled button, Neutral until `style` says otherwise.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, skin: Skin) -> Button {
    Button::new(id.into(), Some(label.into()), skin)
}

/// A button that shows only an icon. `a11y_label` names it, since there is no text.
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    a11y_label: impl Into<SharedString>,
    skin: Skin,
) -> Button {
    let mut button = Button::new(id.into(), None, skin);
    button.icon = Some(icon.into());
    button.a11y_label = Some(a11y_label.into());
    button
}

/// Leave room for Open File even at the narrowest inspector width.
pub(crate) fn lens_comment_button(width: f32, skin: Skin) -> Button {
    let comment = if width < 340. {
        icon_button("lens-comment", AppIcon::MessageSquare, "Comment", skin)
            .tooltip("Comment on this result")
    } else {
        button("lens-comment", "Comment", skin)
    };
    comment.style(ButtonStyle::Quiet)
}

/// Move within an ordered list without displacing the query or result actions.
pub(crate) fn step_button(
    id: &'static str,
    forward: bool,
    label: &'static str,
    skin: Skin,
) -> Button {
    let arrow = if forward {
        AppIcon::ArrowDown
    } else {
        AppIcon::ArrowUp
    };
    icon_button(id, Icon::new(arrow), label, skin)
        .style(ButtonStyle::Quiet)
        .tooltip(label)
}

impl Button {
    fn new(id: ElementId, label: Option<SharedString>, skin: Skin) -> Self {
        Self {
            id,
            skin,
            ground: Ground::Surface,
            style: ButtonStyle::Neutral,
            at_text_edge: false,
            label,
            icon: None,
            tile: false,
            a11y_label: None,
            tooltip: None,
            tooltip_clearance: px(0.),
            key: None,
            selected: None,
            disabled: None,
            reason: ReasonAt::Below,
            copies: None,
            on_click: None,
            max_width: None,
            focus: None,
            shown: Shown::Live,
        }
    }

    /// A picture above the label, with the same focus and click target.
    pub(crate) fn source_tile(mut self, icon: impl Into<Icon>) -> Self {
        self.tile = true;
        self.icon(icon)
    }

    /// Tracks focus with `handle`, so the caller can focus the button.
    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }

    /// A standalone panel action. Hang the Quiet button in the gutter so its
    /// label lines up with the notes, without taking padding out of the target.
    pub fn quiet_at_text_edge(mut self) -> Self {
        self.style = ButtonStyle::Quiet;
        self.at_text_edge = true;
        self
    }

    /// The ground the button sits on, which its inks are solved against.
    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The name assistive technology reads, when the visible label is not enough.
    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y_label = Some(label.into());
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Keep the next bar of controls visible when this button is hovered.
    pub fn tooltip_below_next_bar(mut self) -> Self {
        self.tooltip_clearance = next_bar_clearance();
        self
    }

    /// Runs `on_click` on a click, and shows `text` with the command's key in the tooltip.
    pub fn command(
        mut self,
        text: &str,
        command: crate::commands::Command,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.tooltip = Some(crate::commands::tip(text, command).into());
        self.key = crate::commands::shortcut(command).map(Into::into);
        self.on_click = Some(Rc::new(on_click));
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }

    /// A button that turns a setting on and off. When `on`, it wears the accent tint.
    pub fn selected(mut self, on: bool) -> Self {
        self.selected = Some(on);
        self
    }

    /// The button cannot run, and `reason` says why in a Caption line under it.
    pub fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    pub(crate) fn reason_in_tooltip(mut self) -> Self {
        self.tooltip = self.disabled.clone();
        self.reason = ReasonAt::Tooltip;
        self
    }

    /// Puts a disabled button's reason beside it instead of under it.
    pub fn reason_beside(mut self) -> Self {
        self.reason = ReasonAt::Beside;
        self
    }

    /// For a bar with no room for the reason: `show` learns it while the pointer rests on
    /// the disabled button, so the status bar can say it.
    pub fn reason_elsewhere(
        mut self,
        show: impl Fn(Option<SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.reason = ReasonAt::Elsewhere(Rc::new(show));
        self
    }

    /// Copies `text` on a click, and says "Copied" for two seconds.
    pub fn copies(mut self, text: impl Into<SharedString>) -> Self {
        self.copies = Some(text.into());
        self
    }

    /// Caps the width; a longer label ends in an ellipsis.
    pub fn max_width(mut self, width: Pixels) -> Self {
        self.max_width = Some(width);
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    pub fn is_enabled(&self) -> bool {
        self.disabled.is_none()
    }

    /// The control itself, without the reason line. `copied` swaps the label for "Copied".
    pub fn control(&self, copied: bool) -> Control {
        let skin = self.skin;
        let enabled = self.disabled.is_none();
        let colors = button_colors(
            self.style,
            self.selected.unwrap_or(false),
            enabled,
            skin,
            self.ground,
        );
        let label = match (&self.label, copied) {
            (Some(_), true) => Some(SharedString::from(COPIED_LABEL)),
            (label, _) => label.clone(),
        };
        let icon_only = label.is_none();
        let a11y = match (&self.a11y_label, copied) {
            (_, true) => SharedString::from(COPIED_LABEL),
            (Some(name), _) => name.clone(),
            (None, _) => label.clone().unwrap_or_default(),
        };
        debug_assert!(!a11y.is_empty(), "a button needs a name");
        let hover = self.shown == Shown::Hover;
        let (fill, ink) = if hover && enabled {
            (colors.hover, colors.hover_ink)
        } else {
            (colors.fill, colors.ink)
        };
        let icon_size = if self.tile {
            CONTROL_HEIGHT
        } else if icon_only {
            ICON_SIZE
        } else {
            ICON_SIZE_SMALL
        };
        let el = div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .role(Role::Button)
            .aria_label(a11y)
            .h(CONTROL_HEIGHT)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(SPACE_6)
            .when(self.tile, |d| {
                d.flex_col().h(ROW_HEIGHT_TWO_LINE + SPACE_20).w(px(98.))
            })
            .when(icon_only, |d| d.w(CONTROL_HEIGHT))
            .when(!icon_only, |d| {
                d.px(if self.tile {
                    SPACE_6
                } else if self.style == ButtonStyle::Quiet {
                    SPACE_8
                } else {
                    SPACE_12
                })
            })
            .when(self.at_text_edge, |d| {
                // Account for both the padding and the transparent border.
                d.ml(TEXT_EDGE - SPACE_8 - px(1.))
            })
            .when_some(self.max_width, |d, w| d.max_w(w).min_w_0())
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(colors.line)
            .bg(fill)
            .ty(Ty::Control)
            .text_color(ink)
            .whitespace_nowrap()
            .when_some(self.icon.clone(), |d, icon| {
                d.child(icon_el(icon, icon_size, ink))
            })
            .when_some(label, |d, label| {
                d.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(label),
                )
            })
            .when_some(self.selected, |d, on| {
                d.aria_toggled(if on { Toggled::True } else { Toggled::False })
            })
            .when_some(self.key.clone(), |d, key| d.aria_keyshortcuts(key));
        let el = match (&self.disabled, &self.tooltip) {
            (Some(reason), _) => el.aria_description(reason.clone()),
            (None, Some(tip)) => el.aria_description(tip.clone()),
            (None, None) => el,
        };
        let el = if enabled {
            let hover_fill = colors.hover;
            let hover_ink = colors.hover_ink;
            let el = tab_stop(el, self.focus.as_ref())
                .cursor_pointer()
                // A press must not take focus from where the reader was working.
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .hover(move |s| s.bg(hover_fill).text_color(hover_ink));
            with_ring(el, focus_ring(skin, self.ground), self.shown)
        } else {
            el
        };
        let el = match &self.tooltip {
            Some(text) => with_tooltip_clearance(el, text.clone(), skin, self.tooltip_clearance),
            None => el,
        };
        Control::new(el, enabled)
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let feedback = self.copies.as_ref().map(|_| {
            window.use_keyed_state(
                ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "copied".into()),
                cx,
                |_, _| CopyFeedback::default(),
            )
        });
        let copied = feedback.as_ref().is_some_and(|f| f.read(cx).showing());
        let mut control = self.control(copied);
        if self.disabled.is_none() {
            let on_click = self.on_click.clone();
            let copies = self.copies.clone();
            if on_click.is_some() || copies.is_some() {
                control = control.map(|el| {
                    el.on_click(move |event, window, cx| {
                        // Two quick presses belong to the button. A title bar
                        // ancestor would otherwise also maximize the window.
                        if event.click_count() == 2 {
                            cx.stop_propagation();
                        }
                        if let (Some(text), Some(feedback)) = (&copies, &feedback) {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                            feedback.update(cx, |f, cx| f.copied(cx));
                        }
                        if let Some(on_click) = &on_click {
                            on_click(event, window, cx);
                        }
                    })
                });
            }
        }
        let Some(reason) = self.disabled.clone() else {
            return control.observed();
        };
        match self.reason {
            ReasonAt::Tooltip => control.observed(),
            ReasonAt::Below => div()
                .flex()
                .flex_col()
                .items_start()
                .gap(SPACE_2)
                .child(control)
                .child(caption(reason, self.skin, self.ground))
                .into_any_element(),
            ReasonAt::Beside => div()
                .flex()
                .items_center()
                .gap(SPACE_8)
                .child(control)
                .child(caption(reason, self.skin, self.ground))
                .into_any_element(),
            ReasonAt::Elsewhere(show) => control
                .map(|el| {
                    el.on_hover(move |hovered, window, cx| {
                        show(hovered.then(|| reason.clone()), window, cx)
                    })
                })
                .into_any_element(),
        }
    }
}

/// One choice in a `segmented` control.
#[derive(Clone)]
pub struct Segment {
    pub label: SharedString,
    pub icon: Option<IconName>,
    pub count: Option<usize>,
}

impl Segment {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            count: None,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }
}

/// Where an arrow key moves the choice in a set of `count`, wrapping at the ends. Other
/// keys return `None`.
pub fn segment_step(key: &str, chosen: usize, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match key {
        "left" | "up" => Some((chosen + count - 1) % count),
        "right" | "down" => Some((chosen + 1) % count),
        "home" => Some(0),
        "end" => Some(count - 1),
        _ => None,
    }
}

/// The fill, hover fill and ink of one segment. The chosen segment has no hover fill, so it
/// keeps its look while the pointer rests on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SegmentColors {
    pub fill: Option<Hsla>,
    pub hover: Option<Hsla>,
    pub ink: Hsla,
    pub hover_ink: Hsla,
}

pub fn segment_colors(chosen: bool, skin: Skin, ground: Ground) -> SegmentColors {
    if chosen {
        let ink = skin.chosen_ink();
        return SegmentColors {
            fill: Some(skin.accent),
            hover: None,
            ink,
            hover_ink: ink,
        };
    }
    let hover = skin.control_hover(ground);
    SegmentColors {
        fill: None,
        hover: Some(hover),
        ink: skin.ink(Ink::Muted, skin.control(ground)),
        hover_ink: skin.ink(Ink::Text, hover),
    }
}

/// A radio group drawn as a row of segments in a track. The chosen segment is a solid
/// accent fill in Semibold. The track is one tab stop; arrow keys move the choice.
#[derive(IntoElement)]
pub struct Segmented {
    id: ElementId,
    label: SharedString,
    skin: Skin,
    ground: Ground,
    segments: Vec<Segment>,
    wrap: bool,
    chosen: usize,
    on_pick: Option<PickHandler>,
    focus: Option<FocusHandle>,
    shown: Shown,
}

pub fn segmented(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    skin: Skin,
) -> Segmented {
    Segmented {
        id: id.into(),
        label: label.into(),
        skin,
        ground: Ground::Surface,
        segments: Vec::new(),
        wrap: false,
        chosen: 0,
        on_pick: None,
        focus: None,
        shown: Shown::Live,
    }
}

impl Segmented {
    /// Keep every choice in reach when a floating panel leaves less than a row.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn segment(mut self, segment: Segment) -> Self {
        self.segments.push(segment);
        self
    }

    pub fn segments(mut self, segments: impl IntoIterator<Item = Segment>) -> Self {
        self.segments.extend(segments);
        self
    }

    pub fn chosen(mut self, ix: usize) -> Self {
        self.chosen = ix;
        self
    }

    pub fn on_pick(mut self, pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(pick));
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

    /// The radio button for segment `ix`, as assistive technology sees it. `focused` says
    /// whether the track has focus; only then does the chosen segment claim it for assistive
    /// technology, since GPUI allows one claim per frame.
    pub fn segment_element(&self, ix: usize, focused: bool) -> Stateful<Div> {
        let segment = &self.segments[ix];
        let chosen = ix == self.chosen;
        let colors = segment_colors(chosen, self.skin, self.ground);
        let ink = colors.ink;
        let name = match segment.count {
            Some(count) => format!("{}, {count}", segment.label),
            None => segment.label.to_string(),
        };
        div()
            .id(ElementId::NamedChild(
                std::sync::Arc::new(self.id.clone()),
                SharedString::from(format!("segment-{ix}")),
            ))
            .debug_selector(|| format!("{}-{ix}", self.id))
            .role(Role::RadioButton)
            .when(self.wrap, |d| {
                d.debug_selector(move || format!("wrapped-segment-{ix}"))
            })
            .aria_label(name)
            .aria_toggled(if chosen {
                Toggled::True
            } else {
                Toggled::False
            })
            .aria_position_in_set(ix + 1)
            .aria_size_of_set(self.segments.len())
            .when(chosen && focused, |d| d.aria_active_descendant())
            .h(SEGMENT_HEIGHT)
            .px(SPACE_8)
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(SPACE_6)
            .rounded(RADIUS_SM)
            .ty(Ty::Control)
            .whitespace_nowrap()
            .text_color(ink)
            .cursor_pointer()
            .when_some(colors.fill, |d, fill| d.bg(fill))
            .when(chosen, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when_some(colors.hover, |d, hover| {
                let hover_ink = colors.hover_ink;
                d.hover(move |s| s.bg(hover).text_color(hover_ink))
            })
            .when_some(segment.icon.clone(), |d, icon| {
                d.child(icon_el(Icon::new(icon), ICON_SIZE_SMALL, ink))
            })
            .child(segment.label.clone())
            .when_some(segment.count, |d, count| {
                d.child(div().ty(Ty::Caption).child(count.to_string()))
            })
    }

    /// The track, without the segments' click handlers.
    pub fn track(&self) -> Stateful<Div> {
        let skin = self.skin;
        div()
            .id(self.id.clone())
            .role(Role::RadioGroup)
            .aria_label(self.label.clone())
            .h(SEGMENT_TRACK_HEIGHT)
            .when(self.wrap, |s| s.h_auto().max_w_full().flex_wrap())
            .p(SPACE_2)
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(SPACE_2)
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(skin.border)
            .bg(skin.control(self.ground))
    }
}

impl RenderOnce for Segmented {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.segments.len();
        let chosen = self.chosen.min(count.saturating_sub(1));
        let mut track = self.track();
        if let Some(pick) = self.on_pick.clone() {
            let handle = match self.focus.take() {
                Some(handle) => handle,
                None => window
                    .use_keyed_state(
                        ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "focus".into()),
                        cx,
                        |_, cx| cx.focus_handle(),
                    )
                    .read(cx)
                    .clone(),
            };
            let focused = handle.is_focused(window);
            let keys = pick.clone();
            track = tab_stop(track, Some(&handle)).on_key_down(move |event, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                if let Some(next) = segment_step(&event.keystroke.key, chosen, count) {
                    keys(next, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            });
            track = with_ring(track, focus_ring(self.skin, self.ground), self.shown);
            for ix in 0..count {
                let pick = pick.clone();
                track = track.child(
                    self.segment_element(ix, focused)
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_click(move |_, window, cx| pick(ix, window, cx)),
                );
            }
        } else {
            if self.shown == Shown::Focus {
                track = track.shadow(focus_ring(self.skin, self.ground));
            }
            track = track.children((0..count).map(|ix| self.segment_element(ix, false)));
        }
        track
    }
}

/// A 36 by 20 switch with its label beside it.
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    label: SharedString,
    on: bool,
    skin: Skin,
    ground: Ground,
    show_label: bool,
    disabled: Option<SharedString>,
    on_toggle: Option<ToggleHandler>,
    focus: Option<FocusHandle>,
    shown: Shown,
}

pub fn toggle(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    skin: Skin,
) -> Toggle {
    Toggle {
        id: id.into(),
        label: label.into(),
        on,
        skin,
        ground: Ground::Surface,
        show_label: true,
        disabled: None,
        on_toggle: None,
        focus: None,
        shown: Shown::Live,
    }
}

impl Toggle {
    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    /// Hides the visible label where a row already names the switch. Assistive technology
    /// still reads it.
    pub fn hide_label(mut self) -> Self {
        self.show_label = false;
        self
    }

    pub fn disabled(mut self, reason: impl Into<SharedString>) -> Self {
        self.disabled = Some(reason.into());
        self
    }

    pub fn on_toggle(mut self, toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(toggle));
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    pub fn control(&self) -> Control {
        self.build(None, self.shown == Shown::Focus)
    }

    /// Only a switch that does something is a tab stop. The tab stop is the whole control
    /// while the ring goes round the switch alone, so `ring` comes from the caller rather
    /// than from GPUI's focus style, which only styles the focused element itself.
    fn build(&self, focus: Option<&FocusHandle>, ring: bool) -> Control {
        let skin = self.skin;
        let enabled = self.disabled.is_none();
        let live = enabled && self.on_toggle.is_some();
        let ground = skin.ground(self.ground);
        let (track, line, knob) = match (enabled, self.on) {
            (false, _) => {
                let fill = skin.control(self.ground);
                (fill, skin.border, skin.ink(Ink::Faint, fill))
            }
            (true, true) => (skin.accent, skin.accent, skin.on_accent()),
            (true, false) => {
                let fill = skin.control_hover(self.ground);
                (fill, skin.border, skin.ink(Ink::Muted, fill))
            }
        };
        let label_ink = if enabled {
            skin.ink(Ink::Text, ground)
        } else {
            skin.ink(Ink::Faint, ground)
        };
        let switch = div()
            .w(TOGGLE_WIDTH)
            .h(TOGGLE_HEIGHT)
            .flex_shrink_0()
            .p(SPACE_2)
            .rounded(RADIUS_FULL)
            .border_1()
            .border_color(line)
            .bg(track)
            .flex()
            .items_center()
            .when(self.on, |d| d.justify_end())
            .child(div().size(TOGGLE_KNOB).rounded(RADIUS_FULL).bg(knob))
            .when(ring && enabled, |d| d.shadow(focus_ring(skin, self.ground)));
        let el = div()
            .id(self.id.clone())
            .role(Role::Switch)
            .aria_label(self.label.clone())
            .aria_toggled(if self.on {
                Toggled::True
            } else {
                Toggled::False
            })
            .flex()
            .items_center()
            .gap(SPACE_8)
            .child(switch)
            .when(self.show_label, |d| {
                d.child(
                    div()
                        .ty(Ty::Body)
                        .text_color(label_ink)
                        .child(self.label.clone()),
                )
            })
            .when_some(self.disabled.clone(), |d, reason| {
                d.aria_description(reason)
            });
        let el = if live {
            tab_stop(el, focus)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        } else {
            el
        };
        Control::new(el, enabled)
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on = self.on;
        let live = self.disabled.is_none() && self.on_toggle.is_some();
        let handle = live.then(|| match &self.focus {
            Some(handle) => handle.clone(),
            None => window
                .use_keyed_state(
                    ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "focus".into()),
                    cx,
                    |_, cx| cx.focus_handle(),
                )
                .read(cx)
                .clone(),
        });
        let ring = self.shown == Shown::Focus
            || handle
                .as_ref()
                .is_some_and(|h| h.is_focused(window) && window.last_input_was_keyboard());
        let mut control = self.build(handle.as_ref(), ring);
        if let (true, Some(toggle)) = (self.disabled.is_none(), self.on_toggle.clone()) {
            control = control.map(|el| el.on_click(move |_, window, cx| toggle(!on, window, cx)));
        }
        match self.disabled.clone() {
            None => control.into_any_element(),
            Some(reason) => div()
                .flex()
                .flex_col()
                .gap(SPACE_2)
                .child(control)
                .child(caption(reason, self.skin, self.ground))
                .into_any_element(),
        }
    }
}

/// The icon drawn for an arrow or Enter in a key's name.
fn key_glyph(c: char) -> Option<AppIcon> {
    Some(match c {
        '↑' => AppIcon::ArrowUp,
        '↓' => AppIcon::ArrowDown,
        '←' => AppIcon::ArrowLeft,
        '→' => AppIcon::ArrowRight,
        '↵' | '⏎' => AppIcon::CornerDownLeft,
        _ => return None,
    })
}

/// One outlined key: the footer hints, the shortcut sheet and the status bar all use it.
/// Arrows and Enter are drawn as icons, since Noto Sans and other interface fonts have no
/// arrow glyphs and a fallback face draws them too small to read. A space between glyphs
/// becomes the gap between them.
pub fn keycap(text: impl Into<SharedString>, skin: Skin, ground: Ground) -> Div {
    keycap_drawn(
        text.into(),
        skin.ink(Ink::Muted, skin.ground(ground)),
        skin.border,
    )
}

/// A keycap in the given ink and line, for a row that solves them against its own fill.
pub(super) fn keycap_drawn(text: SharedString, ink: Hsla, border: Hsla) -> Div {
    let cap = div()
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .gap(SPACE_2)
        .h(KEYCAP_HEIGHT)
        .min_w(KEYCAP_HEIGHT)
        .px(SPACE_4)
        .border_1()
        .border_color(border)
        .rounded(RADIUS_SM)
        .ty(Ty::Keycap)
        .text_color(ink);
    if !text.chars().any(|c| key_glyph(c).is_some()) {
        return cap.child(text);
    }
    let mut parts: Vec<AnyElement> = Vec::new();
    let mut run = String::new();
    let flush = |run: &mut String, parts: &mut Vec<AnyElement>| {
        if !run.is_empty() {
            parts.push(std::mem::take(run).into_any_element());
        }
    };
    for c in text.chars() {
        if let Some(icon) = key_glyph(c) {
            flush(&mut run, &mut parts);
            parts.push(icon_el(Icon::from(icon), KEYCAP_ICON_SIZE, ink).into_any_element());
        } else if c == ' ' {
            flush(&mut run, &mut parts);
        } else {
            run.push(c);
        }
    }
    flush(&mut run, &mut parts);
    cap.children(parts)
}

/// The footer of an overlay: keys and the words for what they do, ending with what Enter
/// does there. The words are each overlay's own.
pub fn key_hints(
    id: impl Into<ElementId>,
    hints: &[(&str, &str)],
    enter: &str,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    hint_row(id, hints, Some(enter), skin, ground)
}

/// The footer for a moment when Enter has no words of its own, such as in a text box where it
/// starts a new line, or in a viewer where it only repeats what Esc names.
pub fn key_hints_without_enter(
    id: impl Into<ElementId>,
    hints: &[(&str, &str)],
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    hint_row(id, hints, None, skin, ground)
}

fn hint_row(
    id: impl Into<ElementId>,
    hints: &[(&str, &str)],
    enter: Option<&str>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let hint = |key: &str, words: &str| key_hint_parts(key, words, skin, ground);
    let description = hints
        .iter()
        .map(|(key, words)| format!("{key} {words}"))
        .chain(enter.map(|enter| format!("Enter {enter}")))
        .collect::<Vec<_>>()
        .join(", ");
    div()
        .id(id)
        .role(Role::Group)
        .aria_label("Keys")
        .aria_description(description)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(SPACE_12)
        .children(hints.iter().map(|(key, words)| hint(key, words)))
        .children(enter.map(|enter| hint("↵", enter)))
}

fn key_hint_parts(key: &str, words: &str, skin: Skin, ground: Ground) -> Div {
    div()
        .flex()
        .items_center()
        .gap(SPACE_6)
        .child(keycap(key.to_string(), skin, ground))
        .child(
            div()
                .ty(Ty::Caption)
                .text_color(skin.ink(Ink::Muted, skin.ground(ground)))
                .child(words.to_string()),
        )
}

/// One key and what it does, as in a status bar. With `on_click` it is a quiet button that
/// runs what the key runs; without, it is a plain label with the same spacing.
#[derive(IntoElement)]
pub struct KeyHint {
    id: ElementId,
    key: SharedString,
    words: SharedString,
    skin: Skin,
    ground: Ground,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
    shown: Shown,
}

pub fn key_hint(
    id: impl Into<ElementId>,
    key: impl Into<SharedString>,
    words: impl Into<SharedString>,
    skin: Skin,
) -> KeyHint {
    KeyHint {
        id: id.into(),
        key: key.into(),
        words: words.into(),
        skin,
        ground: Ground::Surface,
        tooltip: None,
        on_click: None,
        shown: Shown::Live,
    }
}

impl KeyHint {
    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    /// The hint as assistive technology sees it: a button when it runs something, else a
    /// label, named by its words and key.
    pub fn control(&self) -> Control {
        let skin = self.skin;
        let live = self.on_click.is_some();
        let hover = skin.control_hover(self.ground);
        let el = div()
            .id(self.id.clone())
            .role(if live { Role::Button } else { Role::Label })
            .aria_label(format!("{} ({})", self.words, self.key))
            .h(CONTROL_HEIGHT)
            .px(SPACE_6)
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded(RADIUS_MD)
            .when(self.shown == Shown::Hover, |d| d.bg(hover))
            .child(key_hint_parts(&self.key, &self.words, skin, self.ground));
        let el = if live {
            tab_stop(el, None)
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .hover(move |s| s.bg(hover))
        } else {
            el
        };
        let el = if live {
            with_ring(el, focus_ring(skin, self.ground), self.shown)
        } else {
            el
        };
        let el = match &self.tooltip {
            Some(text) => with_tooltip(el, text.clone(), skin),
            None => el,
        };
        Control::new(el, true)
    }
}

impl RenderOnce for KeyHint {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_click = self.on_click.clone();
        self.control().map(|el| match on_click {
            Some(on_click) => el.on_click(move |event, window, cx| on_click(event, window, cx)),
            None => el,
        })
    }
}

/// A small label with a tone: a source, a type or a state. Without a tone it is neutral.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    tone: Option<Tone>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    chip_with(id, label, None, tone, skin, ground)
}

/// A chip with a small icon before its label, such as a comment count. `name` is what
/// assistive technology reads instead of the bare number.
pub fn icon_chip(
    id: impl Into<ElementId>,
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
    name: impl Into<SharedString>,
    tone: Option<Tone>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    chip_with(
        id,
        label,
        Some((icon.into(), name.into())),
        tone,
        skin,
        ground,
    )
}

fn chip_with(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<(Icon, SharedString)>,
    tone: Option<Tone>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let label = label.into();
    let (fill, ink) = match tone {
        Some(tone) => {
            let fill = skin.tint(tone, ground);
            (fill, skin.tone_ink(tone, fill))
        }
        None => {
            let fill = skin.control(ground);
            (fill, skin.ink(Ink::Muted, fill))
        }
    };
    let name = icon
        .as_ref()
        .map_or_else(|| label.clone(), |(_, name)| name.clone());
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(name)
        .flex()
        .flex_shrink_0()
        .items_center()
        .gap(SPACE_2)
        .h(KEYCAP_HEIGHT)
        .px(SPACE_6)
        .rounded(RADIUS_SM)
        .bg(fill)
        .ty(Ty::CaptionStrong)
        .text_color(ink)
        .whitespace_nowrap()
        .when_some(icon, |d, (icon, _)| {
            d.child(icon_el(icon, ICON_SIZE_SMALL, ink))
        })
        .child(label)
}

/// The state of a piece of work, each with its own shape so it reads without colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Working,
    Waiting,
    Done,
    Failed,
    Stale,
    Skipped,
}

impl Status {
    pub const ALL: [Status; 6] = [
        Status::Working,
        Status::Waiting,
        Status::Done,
        Status::Failed,
        Status::Stale,
        Status::Skipped,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Status::Working => "Working",
            Status::Waiting => "Waiting",
            Status::Done => "Done",
            Status::Failed => "Failed",
            Status::Stale => "Stale",
            Status::Skipped => "Skipped",
        }
    }
}

const MARK: Pixels = px(14.);
const MARK_INNER: Pixels = px(12.);
const DOT: Pixels = px(3.);

/// Live work gets one pass of stronger ink. A saved status is a fact, not
/// evidence that the application is still doing work.
pub(super) fn activity(skin: Skin, ground: Ground) -> Stateful<Div> {
    let ink = skin.ink(Ink::Text, skin.ground(ground));
    status_mark("activity", Status::Working, skin, ground)
        .relative()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let visible = window.content_mask().bounds.intersect(&bounds) == bounds;
                    if let Some(i) = super::motion::active_dot(visible, window, cx) {
                        let center =
                            bounds.center() + point((DOT + SPACE_2) * (i as f32 - 1.), px(0.));
                        window.paint_quad(
                            fill(Bounds::centered_at(center, size(DOT, DOT)), ink)
                                .corner_radii(DOT / 2.),
                        );
                    }
                },
            )
            .absolute()
            .size_full(),
        )
}

/// A status as a 14 px shape: dots for working, a ring for waiting, a check for done, a
/// filled disc with a bar for failed, a half-filled ring for stale and a struck ring for
/// skipped. It does not move.
pub fn status_mark(
    id: impl Into<ElementId>,
    status: Status,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let fill = skin.ground(ground);
    let muted = skin.ink(Ink::Muted, fill);
    let ring = |color: Hsla| {
        div()
            .size(MARK_INNER)
            .rounded(RADIUS_FULL)
            .border_2()
            .border_color(color)
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
    };
    let shape = match status {
        Status::Working => div()
            .flex()
            .items_center()
            .gap(SPACE_2)
            .children((0..3).map(|_| div().size(DOT).rounded(RADIUS_FULL).bg(muted)))
            .into_any_element(),
        Status::Waiting => ring(muted).into_any_element(),
        Status::Done => icon_el(
            Icon::new(IconName::Check),
            MARK,
            skin.tone_ink(Tone::Ok, fill),
        )
        .into_any_element(),
        Status::Failed => {
            let red = skin.tone_ink(Tone::Danger, fill);
            let on = skin.on(red);
            div()
                .size(MARK_INNER)
                .rounded(RADIUS_FULL)
                .bg(red)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .child(div().w(px(2.)).h(px(4.)).bg(on))
                .child(div().size(px(2.)).bg(on))
                .into_any_element()
        }
        Status::Stale => {
            let amber = skin.tone_ink(Tone::Warn, fill);
            ring(amber)
                .justify_start()
                .child(div().w(px(4.)).h_full().bg(amber))
                .into_any_element()
        }
        Status::Skipped => ring(muted)
            .child(div().w(px(6.)).h(px(2.)).bg(muted))
            .into_any_element(),
    };
    div()
        .id(id)
        .role(Role::Image)
        .aria_label(status.label())
        .size(MARK)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .child(shape)
}

/// The frame around a Kit `Input`: fill, 1 px line, the focus ring while the input has
/// focus, an optional leading icon and trailing count.
#[derive(IntoElement)]
pub struct Field {
    id: ElementId,
    label: SharedString,
    input: Entity<InputState>,
    skin: Skin,
    ground: Ground,
    icon: Option<IconName>,
    trailing: Option<SharedString>,
    number: bool,
    shown: Shown,
}

pub fn field(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    input: &Entity<InputState>,
    skin: Skin,
) -> Field {
    Field {
        id: id.into(),
        label: label.into(),
        input: input.clone(),
        skin,
        ground: Ground::Surface,
        icon: None,
        trailing: None,
        number: false,
        shown: Shown::Live,
    }
}

impl Field {
    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A count or short note at the end, such as "12 of 40".
    pub fn trailing(mut self, text: impl Into<SharedString>) -> Self {
        self.trailing = Some(text.into());
        self
    }

    /// A count the reader types or steps with Up and Down: the text is centred, and the
    /// input's own minimum and maximum bound the steps.
    pub fn number(mut self) -> Self {
        self.number = true;
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    /// The frame, as assistive technology sees it: a group named like the input.
    pub fn frame(&self, focused: bool) -> Stateful<Div> {
        let skin = self.skin;
        let fill = skin.control(self.ground);
        let muted = skin.ink(Ink::Muted, fill);
        div()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .h(FIELD_HEIGHT)
            .px(SPACE_8)
            .flex()
            .items_center()
            .gap(SPACE_6)
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(skin.border)
            .bg(fill)
            .when(focused || self.shown == Shown::Focus, |d| {
                d.shadow(focus_ring(skin, self.ground))
            })
            .when_some(self.icon.clone(), |d, icon| {
                d.child(icon_el(Icon::new(icon), ICON_SIZE_SMALL, muted))
            })
    }
}

impl RenderOnce for Field {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let fill = self.skin.control(self.ground);
        let trailing_ink = self.skin.ink(Ink::Faint, fill);
        let input = Input::new(&self.input)
            .aria_label(self.label.clone())
            .appearance(false)
            .bordered(false)
            // The frame insets the text already.
            .px_0()
            .ty(Ty::Body)
            .text_color(self.skin.ink(Ink::Text, fill));
        let input = if self.number {
            gpui_kit::base::NumberInput::new(&self.input)
                .stepper(false)
                .input(input.text_align(TextAlign::Center))
                .accessibility_label(self.label.clone())
                .into_any_element()
        } else {
            input.into_any_element()
        };
        self.frame(focused)
            .child(div().flex_1().min_w_0().child(input))
            .when_some(self.trailing.clone(), |d, text| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .ty(Ty::Caption)
                        .text_color(trailing_ink)
                        .child(text),
                )
            })
    }
}

/// The frame around a Kit `Textarea`: the field's fill, line and focus ring, at the height
/// of a few lines.
#[derive(IntoElement)]
pub struct TextArea {
    id: ElementId,
    label: SharedString,
    input: Entity<TextareaState>,
    skin: Skin,
    ground: Ground,
    readonly: bool,
    flexible: bool,
    shown: Shown,
}

pub fn text_area(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    input: &Entity<TextareaState>,
    skin: Skin,
) -> TextArea {
    TextArea {
        id: id.into(),
        label: label.into(),
        input: input.clone(),
        skin,
        ground: Ground::Surface,
        readonly: false,
        flexible: false,
        shown: Shown::Live,
    }
}

impl TextArea {
    /// A floating form can trade up to one wrapped row for space beside its target.
    pub fn flexible(mut self) -> Self {
        self.flexible = true;
        self
    }

    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    /// The text can be read and selected but not changed.
    pub fn readonly(mut self, readonly: bool) -> Self {
        self.readonly = readonly;
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    /// The frame, as assistive technology sees it: a group named like the input.
    pub fn frame(&self, focused: bool) -> Stateful<Div> {
        let skin = self.skin;
        div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .h(TEXT_AREA_HEIGHT)
            .when(self.flexible, |d| {
                d.min_h(TEXT_AREA_HEIGHT - ROW_HEIGHT_TWO_LINE)
            })
            // Kit insets the lines of a multiline input itself.
            .py(SPACE_4)
            .rounded(RADIUS_MD)
            .border_1()
            .border_color(skin.border)
            .bg(skin.control(self.ground))
            .when(focused || self.shown == Shown::Focus, |d| {
                d.shadow(focus_ring(skin, self.ground))
            })
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        let fill = self.skin.control(self.ground);
        self.frame(focused).child(
            Textarea::new(&self.input)
                .aria_label(self.label.clone())
                .appearance(false)
                .bordered(false)
                .readonly(self.readonly)
                .ty(Ty::Body)
                .text_color(self.skin.ink(Ink::Text, fill))
                .h_full(),
        )
    }
}

/// A bordered pane for what a text area holds once it is rendered. It has no fill, so
/// Markdown drawn in it is solved against the ground itself.
pub fn text_pane(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    skin: Skin,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .min_h(TEXT_AREA_HEIGHT)
        .p(SPACE_12)
        .rounded(RADIUS_MD)
        .border_1()
        .border_color(skin.border)
}

/// How many cells a `SizeGrid` has along each side.
pub const GRID_CELLS: usize = 5;

/// What a click on a grid cell asks for: its column and row counts.
pub type SizeHandler = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;
/// Learns that the pointer entered (`true`) or left a cell, with the cell's column and row.
pub type SizeHoverHandler = Rc<dyn Fn(usize, usize, bool, &mut Window, &mut App)>;

/// The look of one grid cell: the corner of the chosen size is the cursor, the cells it
/// covers are the accent tint and the rest are a plain control.
pub fn grid_cell_colors(
    column: usize,
    row: usize,
    columns: usize,
    rows: usize,
    skin: Skin,
    ground: Ground,
) -> (Hsla, Hsla) {
    if column == columns && row == rows {
        (skin.accent, skin.accent)
    } else if column <= columns && row <= rows {
        (
            skin.tint(Tone::Accent, ground),
            skin.tint_border(Tone::Accent, ground),
        )
    } else {
        (skin.control(ground), skin.border)
    }
}

/// A square of cells that chooses a size by pointing at its far corner, as for the columns
/// and rows of a table. The cells are not tab stops: the same size is also typed or
/// stepped in two fields beside it.
#[derive(IntoElement)]
pub struct SizeGrid {
    id: ElementId,
    label: SharedString,
    skin: Skin,
    ground: Ground,
    columns: usize,
    rows: usize,
    on_pick: Option<SizeHandler>,
    on_hover: Option<SizeHoverHandler>,
}

pub fn size_grid(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    columns: usize,
    rows: usize,
    skin: Skin,
) -> SizeGrid {
    SizeGrid {
        id: id.into(),
        label: label.into(),
        skin,
        ground: Ground::Surface,
        columns,
        rows,
        on_pick: None,
        on_hover: None,
    }
}

impl SizeGrid {
    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn on_pick(mut self, pick: impl Fn(usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(pick));
        self
    }

    pub fn on_hover(
        mut self,
        hover: impl Fn(usize, usize, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(hover));
        self
    }
}

impl RenderOnce for SizeGrid {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let skin = self.skin;
        let mut grid = div()
            .id(self.id.clone())
            .role(Role::Group)
            .aria_label(self.label.clone())
            .debug_selector(|| self.id.to_string())
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(SPACE_4);
        for row in 1..=GRID_CELLS {
            let mut line = div().flex().gap(SPACE_4);
            for column in 1..=GRID_CELLS {
                let (fill, edge) =
                    grid_cell_colors(column, row, self.columns, self.rows, skin, self.ground);
                let mut cell = div()
                    .id(ElementId::NamedChild(
                        std::sync::Arc::new(self.id.clone()),
                        SharedString::from(format!("cell-{row}-{column}")),
                    ))
                    .role(Role::Button)
                    .aria_label(format!("{column} columns, {row} rows"))
                    .size(CONTROL_HEIGHT)
                    .rounded(RADIUS_SM)
                    .border_1()
                    .border_color(edge)
                    .bg(fill);
                if let Some(pick) = self.on_pick.clone() {
                    cell = cell
                        .cursor_pointer()
                        // A press must not take focus from the text the table goes into.
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                        .on_click(move |_, window, cx| pick(column, row, window, cx));
                }
                if let Some(hover) = self.on_hover.clone() {
                    cell = cell.on_hover(move |hovered, window, cx| {
                        hover(column, row, *hovered, window, cx)
                    });
                }
                line = line.child(cell);
            }
            grid = grid.child(line);
        }
        grid
    }
}

/// Reserve the same name column in both states so expanding a thread
/// does not move the question. Leave most of a narrow row for the message.
pub(crate) fn review_author_width<'a>(
    names: impl Iterator<Item = &'a SharedString>,
    width: Pixels,
    window: &Window,
) -> Pixels {
    let role = Ty::CaptionStrong;
    let limit = (width * 0.25).min(px(144.));
    names
        .map(|name| {
            let mut run =
                crate::native_text::run(name.len(), crate::theme::ui_font(), transparent_black());
            run.font.weight = role.weight();
            window
                .text_system()
                .layout_line(name, px(role.size()), &[run], None)
                .width
                .ceil()
        })
        .max()
        .unwrap_or_default()
        .min(limit)
}

pub(crate) fn review_author(author: SharedString, width: Pixels, skin: Skin) -> Div {
    div()
        .w(width)
        .flex_shrink_0()
        .ty(Ty::CaptionStrong)
        .text_color(skin.ink(Ink::Muted, skin.surface))
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(author)
}

/// A heading or row that opens and closes what follows it. Left closes, Right opens, and
/// Enter or Space switches.
#[derive(IntoElement)]
pub struct Disclosure {
    id: ElementId,
    label: SharedString,
    expanded: bool,
    panel_item: bool,
    framed: bool,
    author: Option<(SharedString, Pixels)>,
    count: Option<usize>,
    skin: Skin,
    ground: Ground,
    on_toggle: Option<ToggleHandler>,
    focus: Option<FocusHandle>,
    shown: Shown,
}

pub fn disclosure(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    expanded: bool,
    skin: Skin,
) -> Disclosure {
    Disclosure {
        id: id.into(),
        label: label.into(),
        expanded,
        panel_item: false,
        framed: false,
        author: None,
        count: None,
        skin,
        ground: Ground::Surface,
        on_toggle: None,
        focus: None,
        shown: Shown::Live,
    }
}

/// What Left and Right ask a disclosure to become, or `None` when it already is.
pub fn disclosure_key(key: &str, expanded: bool) -> Option<bool> {
    match (key, expanded) {
        ("left", true) => Some(false),
        ("right", false) => Some(true),
        _ => None,
    }
}

impl Disclosure {
    /// Inside a review frame the header shares its top corners with the frame.
    /// A reply meets the header at a straight edge, including during hover.
    pub(crate) fn review_header(mut self, author: Option<(SharedString, Pixels)>) -> Self {
        self.framed = true;
        self.author = author;
        self
    }

    /// Leave Left and Right to the panel. Let a click take focus so folding a
    /// section with a focused child does not leave the panel without focus.
    pub fn panel_item(mut self) -> Self {
        self.panel_item = true;
        self
    }

    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub fn on_toggle(mut self, toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(toggle));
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

    pub fn header(&self) -> Stateful<Div> {
        let skin = self.skin;
        let ground = skin.ground(self.ground);
        let hover = skin.control_hover(self.ground);
        let fill = if self.shown == Shown::Hover {
            hover
        } else {
            ground
        };
        let text = skin.ink(Ink::Text, fill);
        let muted = skin.ink(Ink::Muted, fill);
        div()
            .id(self.id.clone())
            .role(Role::Button)
            .aria_label(match (&self.author, self.count) {
                (Some((author, _)), _) => format!("{author} · {}", self.label).into(),
                (_, Some(n)) => format!("{}, {n}", self.label).into(),
                _ => self.label.clone(),
            })
            .aria_expanded(self.expanded)
            .group("disclosure")
            .min_h(ROW_HEIGHT)
            .px(SPACE_8)
            .flex()
            .items_center()
            .gap(SPACE_6)
            .rounded_t(RADIUS_MD)
            .when(!self.framed || !self.expanded, |d| d.rounded_b(RADIUS_MD))
            .bg(fill)
            .hover(move |s| s.bg(hover))
            .child(icon_el(
                Icon::new(if self.expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                }),
                ICON_SIZE_SMALL,
                muted,
            ))
            .when_some(self.author.clone(), |d, (author, width)| {
                d.child(
                    review_author(author, width, skin).group_hover("disclosure", move |s| {
                        s.text_color(skin.ink(Ink::Muted, hover))
                    }),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ty(if self.framed { Ty::Body } else { Ty::Heading })
                    .text_color(text)
                    .group_hover("disclosure", move |s| {
                        s.text_color(skin.ink(Ink::Text, hover))
                    })
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(self.label.clone()),
            )
            .when_some(self.count, |d, count| {
                d.child(
                    div()
                        .ty(Ty::Caption)
                        .text_color(muted)
                        .group_hover("disclosure", move |s| {
                            s.text_color(skin.ink(Ink::Muted, hover))
                        })
                        .child(count.to_string()),
                )
            })
    }
}

impl RenderOnce for Disclosure {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let expanded = self.expanded;
        let ring = focus_ring(self.skin, self.ground);
        let shown = self.shown;
        let header = self.header();
        let header = with_ring(header, ring, shown);
        match self.on_toggle {
            None => header,
            Some(toggle) => {
                let keys = toggle.clone();
                let header = tab_stop(header, self.focus.as_ref())
                    .cursor_pointer()
                    .on_click(move |_, window, cx| toggle(!expanded, window, cx));
                if self.panel_item {
                    return header;
                }
                header
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_key_down(move |event, window, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        if let Some(next) = disclosure_key(&event.keystroke.key, expanded) {
                            keys(next, window, cx);
                            cx.stop_propagation();
                        }
                    })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn arrow_keys_step_the_choice_and_wrap() {
        assert_eq!(segment_step("right", 0, 3), Some(1));
        assert_eq!(segment_step("down", 2, 3), Some(0));
        assert_eq!(segment_step("left", 0, 3), Some(2));
        assert_eq!(segment_step("up", 1, 3), Some(0));
        assert_eq!(segment_step("home", 2, 3), Some(0));
        assert_eq!(segment_step("end", 0, 3), Some(2));
        assert_eq!(segment_step("a", 0, 3), None);
        assert_eq!(segment_step("right", 0, 0), None);
    }

    #[test]
    fn left_closes_and_right_opens_a_disclosure() {
        assert_eq!(disclosure_key("left", true), Some(false));
        assert_eq!(disclosure_key("right", false), Some(true));
        assert_eq!(disclosure_key("left", false), None);
        assert_eq!(disclosure_key("right", true), None);
        assert_eq!(disclosure_key("enter", true), None);
    }

    #[test]
    fn a_disabled_button_looks_the_same_whatever_its_style() {
        for dark in [true, false] {
            let skin = Skin::new(dark);
            let looks: Vec<_> = ButtonStyle::ALL
                .iter()
                .map(|style| button_colors(*style, false, false, skin, Ground::Surface))
                .collect();
            assert!(looks.windows(2).all(|pair| pair[0] == pair[1]));
            assert_eq!(looks[0].fill, skin.control(Ground::Surface));
            assert_eq!(
                looks[0].ink,
                skin.ink(Ink::Faint, skin.control(Ground::Surface))
            );
            assert_eq!(looks[0].fill.a, 1.0, "no opacity on a disabled fill");
        }
    }

    #[test]
    fn a_chosen_segment_keeps_its_look_under_the_pointer() {
        for dark in [true, false] {
            let skin = Skin::new(dark);
            let chosen = segment_colors(true, skin, Ground::Surface);
            assert_eq!(chosen.fill, Some(skin.accent));
            assert_eq!(chosen.hover, None);
            assert_eq!(chosen.hover_ink, chosen.ink);
            let other = segment_colors(false, skin, Ground::Surface);
            assert_eq!(other.hover, Some(skin.control_hover(Ground::Surface)));
        }
    }

    #[test]
    fn a_selected_toggle_button_keeps_its_tint_under_the_pointer() {
        let skin = Skin::new(true);
        let on = button_colors(ButtonStyle::Quiet, true, true, skin, Ground::Surface);
        assert_eq!(on.fill, skin.tint(Tone::Accent, Ground::Surface));
        assert_eq!(on.hover, skin.tint_hover(Tone::Accent, Ground::Surface));
        let off = button_colors(ButtonStyle::Quiet, false, true, skin, Ground::Surface);
        assert_eq!(off.fill, gpui_kit::transparent_black());
    }

    #[test]
    fn the_grid_marks_the_covered_cells_and_the_corner_of_the_size() {
        for dark in [true, false] {
            let skin = Skin::new(dark);
            let on = Ground::Raised;
            let corner = grid_cell_colors(3, 2, 3, 2, skin, on);
            assert_eq!(corner, (skin.accent, skin.accent));
            let covered = grid_cell_colors(1, 2, 3, 2, skin, on);
            assert_eq!(covered.0, skin.tint(Tone::Accent, on));
            let outside = grid_cell_colors(4, 1, 3, 2, skin, on);
            assert_eq!(outside, (skin.control(on), skin.border));
            let below = grid_cell_colors(1, 3, 3, 2, skin, on);
            assert_eq!(below, outside);
        }
    }

    #[gpui_kit::test]
    fn copy_feedback_lasts_two_seconds_from_the_latest_copy(cx: &mut TestAppContext) {
        let feedback = cx.new(|_| CopyFeedback::default());
        feedback.update(cx, |f, cx| f.copied(cx));
        assert!(feedback.read_with(cx, |f, _| f.showing()));
        cx.executor().advance_clock(Duration::from_millis(1500));
        feedback.update(cx, |f, cx| f.copied(cx));
        cx.executor().advance_clock(Duration::from_millis(1500));
        assert!(
            feedback.read_with(cx, |f, _| f.showing()),
            "a second copy restarts the wait"
        );
        cx.executor().advance_clock(Duration::from_millis(500));
        assert!(!feedback.read_with(cx, |f, _| f.showing()));
    }
}
