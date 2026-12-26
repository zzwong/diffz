//! Frames around content: the panel header, the overlay in its modal and anchored forms,
//! the menu, the notice and the empty line. The floating card follows rex-ox's
//! `popover.rs` at 049eea12 without its reveal animation.
mod floating;

use super::a11y::cycle_focus;
use super::controls::{
    ButtonStyle, ClickHandler, Shown, focus_ring, icon_button, tab_stop, with_ring,
};
use super::rows::ListRow;
use super::tokens::{Role as Ty, *};
use super::type_style::TypeStyle;
use crate::theme::{Ground, Ink, Skin, Tone};
use gpui_kit::IntoElement;
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::{ElementExt, Icon, IconName};
use gpui_kit::{Role, prelude::*, *};
use std::{cell::Cell, rc::Rc};

/// Include the two hairlines and the clearance for the keyboard focus ring
/// in the source row's reserved space, including before it has been measured.
pub(crate) fn review_height(expanded: bool) -> Pixels {
    let frame = SPACE_4 * 2. + px(2.);
    let header = ROW_HEIGHT + frame;
    if expanded {
        header + ROW_HEIGHT_TWO_LINE
    } else {
        header
    }
}

pub(crate) fn review_frame(skin: Skin) -> Div {
    div()
        .flex()
        .flex_col()
        .mx(SPACE_8)
        .my(SPACE_4)
        .rounded(RADIUS_MD)
        .border_1()
        .border_color(skin.border)
        .bg(skin.surface)
}

pub type DismissHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A local range can fill the panel on its own. Give the short revisions
/// their own line rather than dividing its width with the repository path.
pub fn description_title(
    name: &str,
    revisions: Option<&str>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let ink = skin.ink(Ink::Text, skin.ground(ground));
    let title = revisions.map_or_else(|| name.to_owned(), |pair| format!("{name} · {pair}"));
    let heading = div()
        .id("description-title")
        .role(Role::Heading)
        .aria_level(2)
        .aria_label(title)
        .px(TEXT_EDGE)
        .ty(Ty::Title)
        .text_color(ink)
        .whitespace_normal()
        .child(super::wrapping_arrows(name, ink));
    if let Some(revisions) = revisions {
        heading.child(
            super::with_arrows(revisions, ink)
                .id("description-revisions")
                .test_support(),
        )
    } else {
        heading
    }
}

/// A panel's status and explanation, followed by shortcuts to its other views.
pub fn panel_summary(
    status: &'static str,
    sentence: impl Into<SharedString>,
    cells: impl IntoIterator<Item = Stateful<Div>>,
    scroll: &ScrollHandle,
    skin: Skin,
    ground: Ground,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(SPACE_2)
        .flex_shrink_0()
        .child(
            div()
                .id("summary-status")
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(status)
                .test_support()
                .px(TEXT_EDGE)
                .ty(Ty::Heading)
                .text_color(skin.ink(Ink::Text, skin.ground(ground)))
                .child(status),
        )
        .child(note("summary-detail", sentence, skin, ground))
        .child(
            div().flex().mt(SPACE_6).gap(SPACE_6).children(
                cells
                    .into_iter()
                    .map(|cell| NavigationKeys(navigation_row(cell, scroll, || true))),
            ),
        )
}

// GPUI remembers focus across a press, but scrolling can hide the row and
// bring it back without moving focus. A cancelled key stays held until up.
#[derive(Default)]
pub(crate) struct PanelPress {
    held: Cell<Option<KeyboardButton>>,
    armed: Cell<bool>,
    layout: std::cell::RefCell<Option<PressLayout>>,
}

struct PressLayout {
    bounds: Bounds<Pixels>,
    offset: Point<Pixels>,
    tip: Rc<super::TipBounds>,
}

impl PressLayout {
    fn covered(&self) -> bool {
        self.tip
            .get()
            .is_some_and(|tip| tip.intersects(&self.bounds))
    }
}

fn activation_key(key: &str) -> Option<KeyboardButton> {
    match key {
        "enter" => Some(KeyboardButton::Enter),
        "space" => Some(KeyboardButton::Space),
        _ => None,
    }
}

impl PanelPress {
    // Rebuilding the size from intersected corners can round a fractional edge.
    fn fits(bounds: Bounds<Pixels>, viewport: Bounds<Pixels>) -> bool {
        bounds.left() >= viewport.left()
            && bounds.top() >= viewport.top()
            && bounds.right() <= viewport.right()
            && bounds.bottom() <= viewport.bottom()
    }

    pub(crate) fn observe(
        state: &Entity<Self>,
        control: Bounds<Pixels>,
        scroll: &ScrollHandle,
        window: &Window,
        cx: &mut App,
    ) {
        let bounds = control.dilate(SPACE_4);
        let tip = super::watch_tip(window, cx);
        let press = state.read(cx);
        let previous = press.layout.replace(Some(PressLayout {
            bounds,
            offset: scroll.offset(),
            tip,
        }));
        // The tooltip paints after the controls. Check the previous frame
        // before replacing it, even if the tip disappears before key-up.
        if !Self::fits(bounds, scroll.bounds()) || previous.is_some_and(|p| p.covered()) {
            press.armed.set(false);
        }
    }

    fn visible(&self, scroll: &ScrollHandle, window: &mut Window) -> bool {
        let layout = self.layout.borrow();
        let Some(layout) = layout.as_ref() else {
            return false;
        };
        let PressLayout { bounds, offset, .. } = *layout;
        if scroll.offset() == offset && Self::fits(bounds, scroll.bounds()) {
            return !layout.covered();
        }
        scroll.set_offset(offset + point(px(0.), scroll.bounds().top() - bounds.top() + SPACE_8));
        window.refresh();
        false
    }

    pub(crate) fn guard<E: InteractiveElement>(
        row: E,
        scroll: &ScrollHandle,
        state: &Entity<Self>,
    ) -> E {
        let down = state.clone();
        let up = state.clone();
        let down_scroll = scroll.clone();
        let up_scroll = scroll.clone();
        row.capture_key_down(move |event, window, cx| {
            let press = down.read(cx);
            let key = activation_key(&event.keystroke.key);
            if key.is_none() || event.keystroke.modifiers.modified() {
                press.armed.set(false);
                press.held.set(None);
            } else if event.is_held || press.held.replace(key) == key {
                window.prevent_default();
            } else {
                press
                    .armed
                    .set(!window.default_prevented() && press.visible(&down_scroll, window));
                if !press.armed.get() {
                    window.prevent_default();
                }
            }
        })
        .capture_key_up(move |event, window, cx| {
            let press = up.read(cx);
            let key = activation_key(&event.keystroke.key);
            let accepted = press.held.take() == key && press.armed.take();
            if key.is_some() && (!press.visible(&up_scroll, window) || !accepted) {
                window.prevent_default();
            }
        })
    }
}

#[derive(IntoElement)]
pub(crate) struct NavigationKeys(pub Stateful<Div>);

impl RenderOnce for NavigationKeys {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        match_navigation_key(self.0, window, cx).test_support()
    }
}

/// GPUI checks focus generation, but either activation key can complete
/// the other one's press. Keep the key with the row across redraws.
pub(crate) fn match_navigation_key(
    row: Stateful<Div>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = Element::id(&row).expect("navigation rows have an id");
    let state = window.use_keyed_state(id, cx, |_, _| Cell::new(None));
    let down = state.clone();
    row.capture_key_down(move |event, window, cx| {
        let key = activation_key(&event.keystroke.key);
        if event.is_held && key.is_some() {
            window.prevent_default();
        } else {
            down.read(cx).set(
                key.filter(|_| {
                    !event.keystroke.modifiers.modified() && !window.default_prevented()
                }),
            );
        }
    })
    .capture_key_up(move |event, window, cx| {
        let key = activation_key(&event.keystroke.key);
        if state.read(cx).take() != key && key.is_some() {
            window.prevent_default();
        }
    })
}

/// Local navigation follows focus. Geometry helps scroll the target into
/// view, but never decides whether GPUI can complete the click.
pub(crate) fn navigation_row(
    row: Stateful<Div>,
    scroll: &ScrollHandle,
    same_page: impl Fn() -> bool + 'static,
) -> Stateful<Div> {
    let layout = Rc::new(Cell::new(None));
    let measured = layout.clone();
    let pane = scroll.clone();
    let scroll = scroll.clone();
    let reveal = move |window: &mut Window| {
        if let Some((bounds, offset)) = layout.get()
            && (offset != scroll.offset() || !PanelPress::fits(bounds, scroll.bounds()))
        {
            scroll
                .set_offset(offset + point(px(0.), scroll.bounds().top() - bounds.top() + SPACE_8));
            window.refresh();
        }
    };
    let down = reveal.clone();
    row.on_prepaint(move |bounds, _, _| measured.set(Some((bounds.dilate(SPACE_4), pane.offset()))))
        .capture_key_down(move |event, window, _| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space")
                && !event.keystroke.modifiers.modified()
                && !event.is_held
            {
                down(window);
            }
        })
        .on_click(move |_, window, _| {
            // A child pager can reset the scroll before the click bubbles here.
            if same_page() {
                reveal(window);
            }
        })
}

struct SummaryColors {
    fill: Hsla,
    count: Hsla,
    caption: Hsla,
}

fn summary_colors(skin: Skin, ground: Ground, hovered: bool) -> SummaryColors {
    let fill = if hovered {
        skin.control_hover(ground)
    } else {
        skin.control(ground)
    };
    SummaryColors {
        fill,
        count: skin.ink(Ink::Text, fill),
        caption: skin.ink(Ink::Muted, fill),
    }
}

const SUMMARY_GROUP: &str = "summary-cell";

fn summary_line(id: &'static str, role: Ty, rest: Hsla, hover: Hsla) -> Stateful<Div> {
    // Text takes its ink at layout time, before the group's hitbox exists.
    // A stable ID lets GPUI carry the hover state into that pass.
    div()
        .id(id)
        .ty(role)
        .text_color(rest)
        .group_hover(SUMMARY_GROUP, move |s| s.text_color(hover))
}

/// Stack a count or setting over its label so three buttons fit a narrow panel.
pub fn summary_cell(
    id: impl Into<ElementId>,
    label: &'static str,
    value: impl std::fmt::Display,
    skin: Skin,
    ground: Ground,
    click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let rest = summary_colors(skin, ground, false);
    let hover = summary_colors(skin, ground, true);
    let cell = div()
        .group(SUMMARY_GROUP)
        .id(id)
        .role(Role::Button)
        .aria_label(format!("{label}: {value}"))
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .min_h(ROW_HEIGHT_TWO_LINE)
        .rounded(RADIUS_MD)
        .bg(rest.fill)
        .hover(move |s| s.bg(hover.fill))
        .cursor_pointer()
        .on_click(click)
        .child(
            summary_line("count", Ty::Heading, rest.count, hover.count)
                .max_w_full()
                .px(SPACE_4)
                .whitespace_nowrap()
                .text_ellipsis()
                .overflow_hidden()
                .child(value.to_string()),
        )
        .child(summary_line("caption", Ty::Caption, rest.caption, hover.caption).child(label));
    with_ring(tab_stop(cell, None), focus_ring(skin, ground), Shown::Live)
}

/// The horizontal padding inside a title selector, which gives its hover fill room around
/// the label.
const SELECTOR_INSET: Pixels = SPACE_8;

/// The bar at the top of a panel or overlay: a title or a title selector, actions and a
/// close button.
#[derive(IntoElement)]
pub struct PanelHeader {
    id: ElementId,
    title: SharedString,
    selector: Option<AnyElement>,
    actions: Vec<AnyElement>,
    on_close: Option<DismissHandler>,
    close_tip: Option<SharedString>,
    inset: Pixels,
    skin: Skin,
    ground: Ground,
}

pub fn panel_header(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    skin: Skin,
) -> PanelHeader {
    PanelHeader {
        id: id.into(),
        title: title.into(),
        selector: None,
        actions: Vec::new(),
        on_close: None,
        close_tip: None,
        inset: SPACE_12,
        skin,
        ground: Ground::Surface,
    }
}

impl PanelHeader {
    /// The padding of the body below, so the title starts on the same text edge.
    pub fn inset(mut self, inset: Pixels) -> Self {
        self.inset = inset;
        self
    }

    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    /// Shows `selector` in place of the title, such as a control that switches the panel's
    /// kind. The title still names the header for assistive technology.
    pub fn selector(mut self, selector: impl IntoElement) -> Self {
        self.selector = Some(selector.into_any_element());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn on_close(mut self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(close));
        self
    }

    /// What the Close button's tooltip says, for a panel that a key other than Esc closes.
    pub fn close_tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.close_tip = Some(tip.into());
        self
    }

    /// The title, read as a heading named by the title.
    pub fn heading(&self) -> Stateful<Div> {
        self.title_slot().role(Role::Heading).aria_level(1)
    }

    fn title_slot(&self) -> Stateful<Div> {
        div()
            .id("panel-title")
            .aria_label(self.title.clone())
            .flex_1()
            .min_w_0()
    }

    pub fn bar(&self) -> Stateful<Div> {
        div()
            .id(self.id.clone())
            .h(BAR_HEIGHT)
            .flex_shrink_0()
            .pl(self.inset + TEXT_EDGE)
            .pr(SPACE_6)
            .flex()
            .items_center()
            .gap(SPACE_8)
            .border_b_1()
            .border_color(self.skin.border)
    }
}

impl RenderOnce for PanelHeader {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let fill = self.skin.ground(self.ground);
        let actions = std::mem::take(&mut self.actions);
        let title = match self.selector.take() {
            // A heading holds text only, so the selector is a group the title names.
            // The selector's own padding is pulled back out, so the title text starts where
            // the plain title and the panel's content below it start.
            Some(selector) => self
                .title_slot()
                .role(Role::Group)
                .ml(-SELECTOR_INSET)
                .child(selector),
            None => self
                .heading()
                .ty(Ty::Title)
                .text_color(self.skin.ink(Ink::Text, fill))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(self.title.clone()),
        };
        let tip = self.close_tip.take().unwrap_or("Close · Esc".into());
        let close = self.on_close.clone().map(|close| {
            icon_button("close", IconName::Close, "Close", self.skin)
                .style(ButtonStyle::Quiet)
                .on(self.ground)
                .tooltip(tip)
                .on_click(move |_, window, cx| close(window, cx))
        });
        self.bar()
            .child(title.test_support())
            .children(actions)
            .children(close)
    }
}

/// The title of a panel as a control that opens a menu: the current kind in the Title role
/// and a chevron. A panel with more kinds than fit side by side still names the one it
/// shows at any width. Put it in `PanelHeader::selector`, and open a `menu` anchored to it.
#[derive(IntoElement)]
pub struct TitleSelector {
    id: ElementId,
    label: SharedString,
    skin: Skin,
    ground: Ground,
    open: bool,
    anchor: Option<AnchorSlot>,
    on_click: Option<ClickHandler>,
    focus: Option<FocusHandle>,
    shown: Shown,
}

pub fn title_selector(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    skin: Skin,
) -> TitleSelector {
    TitleSelector {
        id: id.into(),
        label: label.into(),
        skin,
        ground: Ground::Surface,
        open: false,
        anchor: None,
        on_click: None,
        focus: None,
        shown: Shown::Live,
    }
}

impl TitleSelector {
    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    /// Whether its menu is open, which keeps the hover fill and tells assistive technology.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Reports where the selector is, so the menu opens beside it.
    pub fn anchor(mut self, anchor: &AnchorSlot) -> Self {
        self.anchor = Some(anchor.clone());
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }

    /// Tracks focus with `handle`, so the menu can give focus back to the selector.
    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }

    /// The control, as assistive technology sees it.
    pub fn control(&self) -> Stateful<Div> {
        let skin = self.skin;
        let hover = skin.control_hover(self.ground);
        let lit = self.open || self.shown == Shown::Hover;
        div()
            .id(self.id.clone())
            .role(Role::Button)
            .aria_label(self.label.clone())
            .aria_description("Choose what this panel shows")
            .aria_expanded(self.open)
            .h(CONTROL_HEIGHT)
            .min_w_0()
            .px(SELECTOR_INSET)
            .flex()
            .items_center()
            .gap(SPACE_4)
            .rounded(RADIUS_MD)
            .bg(if lit { hover } else { transparent_black() })
            .ty(Ty::Title)
            .text_color(skin.ink(Ink::Text, hover))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(self.label.clone()),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(ICON_SIZE_SMALL)
                    .flex_shrink_0()
                    .text_color(skin.ink(Ink::Muted, hover)),
            )
    }
}

impl RenderOnce for TitleSelector {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let hover = self.skin.control_hover(self.ground);
        let ring = focus_ring(self.skin, self.ground);
        let mut control = tab_stop(self.control(), self.focus.as_ref())
            .cursor_pointer()
            // A press must not take focus from the menu that is about to open.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .hover(move |s| s.bg(hover));
        if let Some(on_click) = self.on_click.clone() {
            control = control.on_click(move |event, window, cx| on_click(event, window, cx));
        }
        div()
            .relative()
            .flex()
            .min_w_0()
            .child(with_ring(control, ring, self.shown).test_support())
            .children(self.anchor.as_ref().map(AnchorSlot::probe))
    }
}

/// The two widths of a modal overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modal {
    /// A list to pick from, such as the command palette.
    Picker,
    /// A form or a sheet of information.
    Sheet,
}

impl Modal {
    pub fn width(self) -> Pixels {
        match self {
            Modal::Picker => PICKER_WIDTH,
            Modal::Sheet => SHEET_WIDTH,
        }
    }
}

/// Where an anchor was drawn, for an overlay that opens beside it. The anchor reports its
/// bounds each frame through `AnchorSlot::probe`; an anchored overlay that finds no report
/// for a frame closes, since its anchor has gone.
#[derive(Clone, Default)]
pub struct AnchorSlot(Rc<AnchorState>);

#[derive(Default)]
struct AnchorState {
    bounds: Cell<Option<Bounds<Pixels>>>,
    seen: Cell<bool>,
}

impl AnchorSlot {
    pub fn new() -> Self {
        Self::default()
    }

    /// The bounds the anchor last had.
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.0.bounds.get()
    }

    /// Report a measured canvas region in window coordinates during prepaint.
    pub fn report(&self, bounds: Bounds<Pixels>) {
        self.0.bounds.set(Some(bounds));
        self.0.seen.set(true);
    }

    /// Put this inside the anchor, which must be `relative`, to report where it is.
    pub fn probe(&self) -> impl IntoElement {
        let slot = self.clone();
        canvas(move |bounds, _, _| slot.report(bounds), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }

    fn take_bounds(&self) -> Option<Bounds<Pixels>> {
        self.take_seen().then(|| self.bounds()).flatten()
    }

    /// Whether the anchor reported since the last call.
    fn take_seen(&self) -> bool {
        self.0.seen.replace(false)
    }
}

enum Mode {
    Modal(Modal),
    Docked {
        width: Pixels,
        bottom: Pixels,
    },
    /// The whole window less [`FILL_MARGIN`] on every side.
    Fill,
    Anchored(AnchorSlot),
    Floating {
        pane: AnchorSlot,
        row: AnchorSlot,
    },
}

/// One frame for floating content. A modal overlay dims the window and closes on Esc or a
/// click on the dimmed part. An anchored overlay opens beside its anchor, flips or shifts
/// to stay inside the window, and closes on Esc, on a click outside and when its anchor
/// goes away. A press on the anchor is left to the anchor, whose click should close the
/// overlay. Both keep Tab inside once they have a focus handle, and give focus back on
/// closing. In a menu, Up and Down move between the rows.
#[derive(IntoElement)]
pub struct Overlay {
    id: ElementId,
    title: SharedString,
    mode: Mode,
    role: Role,
    skin: Skin,
    focus: Option<FocusHandle>,
    return_to: Option<FocusHandle>,
    on_dismiss: Option<DismissHandler>,
    esc: bool,
    header: bool,
    start: bool,
    modal_gap: Pixels,
    scroll: Option<ScrollHandle>,
    heading: Option<AnyElement>,
    shortcuts: Option<AnyElement>,
    max_height: Option<Pixels>,
    min_height: Option<Pixels>,
    measure: Option<AnchorSlot>,
    toolbar_menu: Option<AnyElement>,
    contained: bool,
    children: Vec<AnyElement>,
    footer: Option<AnyElement>,
}

/// A modal overlay of the given width. `title` names it and heads it.
pub fn modal(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    width: Modal,
    skin: Skin,
) -> Overlay {
    Overlay::new(id.into(), title.into(), Mode::Modal(width), skin)
}

/// Include Files in the dock only if the diff alone cannot hold the controls.
pub(crate) fn floating_span(files: Pixels, right: Pixels) -> std::ops::Range<Pixels> {
    let left = if floating_width(right - files) < FLOATING_MIN_WIDTH {
        px(0.)
    } else {
        files
    };
    left..right
}

pub(crate) fn floating_width(pane_width: Pixels) -> Pixels {
    (pane_width - ANCHORED_MARGIN * 2.).min(SHEET_WIDTH)
}

/// A form beside a measured row, or docked inside the pane when the row is absent.
/// Both slots report during prepaint, before the overlay, in window coordinates.
pub fn floating(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    pane: &AnchorSlot,
    row: &AnchorSlot,
    skin: Skin,
) -> Overlay {
    Overlay::new(
        id.into(),
        title.into(),
        Mode::Floating {
            pane: pane.clone(),
            row: row.clone(),
        },
        skin,
    )
}

/// A modal overlay that fills the window less a margin, for content that wants all the
/// room it can get, such as an image viewer. `title` names it and heads it.
pub fn fill_overlay(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    skin: Skin,
) -> Overlay {
    Overlay::new(id.into(), title.into(), Mode::Fill, skin)
}

/// An overlay beside `anchor`, 240 to 360 px wide by its content.
pub fn anchored_overlay(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    anchor: &AnchorSlot,
    skin: Skin,
) -> Overlay {
    let mut overlay = Overlay::new(
        id.into(),
        title.into(),
        Mode::Anchored(anchor.clone()),
        skin,
    );
    overlay.header = false;
    overlay
}

impl Overlay {
    fn new(id: ElementId, title: SharedString, mode: Mode, skin: Skin) -> Self {
        Self {
            id,
            title,
            mode,
            role: Role::Dialog,
            skin,
            focus: None,
            return_to: None,
            on_dismiss: None,
            esc: true,
            header: true,
            start: false,
            modal_gap: SPACE_8,
            scroll: None,
            heading: None,
            shortcuts: None,
            max_height: None,
            min_height: None,
            measure: None,
            toolbar_menu: None,
            contained: false,
            children: Vec::new(),
            footer: None,
        }
    }

    /// Shows `heading` in the header of a modal where the title would be, such as a path.
    /// The title still names the overlay for assistive technology.
    pub fn heading(mut self, heading: impl IntoElement) -> Self {
        self.heading = Some(heading.into_any_element());
        self
    }

    /// The handle the overlay's card tracks. Tab stays among the stops inside it, through
    /// the window root's focus trap: the root takes Tab before any key listener sees it.
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Where focus goes when the overlay closes: what had it before, or the anchor.
    pub fn return_focus(mut self, to: Option<FocusHandle>) -> Self {
        self.return_to = to;
        self
    }

    pub fn on_dismiss(mut self, dismiss: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(dismiss));
        self
    }

    /// For a host whose key bindings already turn Esc into its own cancel action.
    pub fn esc_handled_elsewhere(mut self) -> Self {
        self.esc = false;
        self
    }

    /// Opens a modal overlay at the window's left edge instead of centred, under the
    /// toolbar control that opened it.
    pub fn at_start(mut self) -> Self {
        self.start = true;
        self
    }

    pub fn without_header(mut self) -> Self {
        self.header = false;
        self
    }

    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// Lets an anchored overlay with a long form grow past the menu height, to the room the
    /// window has. Content that does not fit scrolls.
    pub fn max_height(mut self, height: Pixels) -> Self {
        self.max_height = Some(height);
        self
    }

    /// Keeps a modal at least this tall, for a surface whose own menu opens inside it.
    pub fn min_height(mut self, height: Pixels) -> Self {
        self.min_height = Some(height);
        self
    }

    /// Reports the card's bounds into `slot` each frame, for a menu inside a modal that needs
    /// to know how far down the card reaches.
    pub fn measured_by(mut self, slot: &AnchorSlot) -> Self {
        self.measure = Some(slot.clone());
        self
    }

    /// Lay the anchored menu out after its toolbar, outside the scrolling body but
    /// inside the form's focus trap.
    pub fn toolbar_menu(mut self, mut menu: Overlay) -> Self {
        menu.contained = true;
        // Leave space around a nested form's action when the toolbar wraps.
        self.min_height = Some(if menu.role == Role::Dialog {
            SHEET_WITH_MENU_HEIGHT + SPACE_20
        } else {
            SHEET_WITH_MENU_HEIGHT
        });
        self.toolbar_menu = Some(menu.into_any_element());
        self
    }

    /// Index the next child will have in the body's scroll handle.
    pub(crate) fn next_body_index(&self) -> usize {
        self.children.len()
    }

    /// Give direct children list spacing so the modal can scroll to individual rows.
    pub(crate) fn list_body(mut self) -> Self {
        self.modal_gap = SPACE_2;
        self
    }

    pub fn track_scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    fn dismiss(&self) -> Option<DismissHandler> {
        let dismiss = self.on_dismiss.clone()?;
        let to = self.return_to.clone();
        Some(Rc::new(move |window: &mut Window, cx: &mut App| {
            if let Some(to) = &to {
                to.focus(window, cx);
            }
            dismiss(window, cx);
        }))
    }

    /// Keep section shortcuts within reach even at the end of a long list.
    pub(crate) fn shortcuts(mut self, shortcuts: impl IntoElement) -> Self {
        self.shortcuts = Some(shortcuts.into_any_element());
        self
    }

    /// Share a workspace edge with the source while retaining modal focus
    /// and outside-click dismissal. The owner reserves the same width.
    pub(crate) fn docked(mut self, width: Pixels, bottom: Pixels) -> Self {
        self.mode = Mode::Docked { width, bottom };
        self
    }

    /// The card, as assistive technology sees it.
    pub fn card(&self) -> Stateful<Div> {
        self.entering_card(1.)
    }

    fn entering_card(&self, progress: f32) -> Stateful<Div> {
        let skin = self.skin;
        let sheet = || super::motion::shadows(sheet_shadow(), progress);
        let floating = || super::motion::shadows(floating_card_shadow(), progress);
        let base = div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .role(self.role)
            .aria_label(self.title.clone())
            .occlude()
            .flex()
            .flex_col()
            .bg(skin.ground(Ground::Raised))
            .when(!matches!(self.mode, Mode::Docked { .. }), |d| d.border_1())
            .border_color(skin.border);
        match &self.mode {
            Mode::Docked { width, .. } => {
                base.w(*width).h_full().border_l_1().rounded_br(RADIUS_LG)
            }
            Mode::Modal(width) => base
                .w_full()
                .max_w(width.width())
                .max_h_full()
                .when_some(self.min_height, |d, height| d.min_h(height))
                .rounded(RADIUS_XL)
                .shadow(sheet()),
            Mode::Floating { .. } => base.rounded(RADIUS_LG).shadow(floating()),
            Mode::Fill => base.size_full().rounded(RADIUS_XL).shadow(sheet()),
            Mode::Anchored(_) => base
                .min_w(ANCHORED_MIN_WIDTH)
                .max_w(ANCHORED_MAX_WIDTH)
                .max_h(self.max_height.unwrap_or(ANCHORED_MAX_HEIGHT))
                .p(SPACE_4)
                .rounded(RADIUS_LG)
                .shadow(floating()),
        }
    }
}

impl ParentElement for Overlay {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Overlay {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dismiss = self.dismiss();
        let visible = !matches!(&self.mode, Mode::Anchored(anchor) if !self.contained && anchor.bounds().is_none());
        let progress = super::motion::entry(self.id.clone(), visible, window, cx);
        let mut dim = backdrop();
        dim.a *= 0.8 + 0.2 * progress;
        let mut card = self.entering_card(progress);
        if let Some(focus) = &self.focus {
            card = card.track_focus(focus).tab_group();
        }
        let esc = self.esc;
        let scope = self.focus.clone();
        let modal = matches!(self.mode, Mode::Modal(_) | Mode::Fill | Mode::Docked { .. });
        let floating = matches!(self.mode, Mode::Floating { .. });
        let inset = if floating || matches!(self.mode, Mode::Docked { .. }) {
            SPACE_12
        } else {
            SPACE_16
        };
        if floating && let Some(focus) = self.focus.clone() {
            // A multiline field binds Tab more specifically than the window root.
            let back = focus.clone();
            card = card
                .capture_action(move |_: &gpui_kit::component::input::IndentInline, w, c| {
                    cycle_focus(&focus, false, w, c);
                    c.stop_propagation();
                })
                .capture_action(move |_: &gpui_kit::component::input::OutdentInline, w, c| {
                    cycle_focus(&back, true, w, c);
                    c.stop_propagation();
                });
        }
        if floating
            && esc
            && let Some(close) = dismiss.clone()
        {
            card = card.capture_action(move |_: &gpui_kit::component::input::Escape, w, c| {
                close(w, c);
                c.stop_propagation();
            });
        }
        let fill = matches!(self.mode, Mode::Fill);
        let menu = self.role == Role::Menu;
        let keys = dismiss.clone();
        card = card.on_key_down(move |event, window, cx| {
            if menu
                && let Some(scope) = &scope
                && !event.keystroke.modifiers.modified()
                && let Some(backwards) = match event.keystroke.key.as_str() {
                    "down" => Some(false),
                    "up" => Some(true),
                    _ => None,
                }
            {
                cycle_focus(scope, backwards, window, cx);
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if esc
                && event.keystroke.key == "escape"
                && !event.keystroke.modifiers.modified()
                && let Some(dismiss) = &keys
            {
                dismiss(window, cx);
                cx.stop_propagation();
            }
        });
        let children = std::mem::take(&mut self.children);
        let heading = self.heading.take();
        let body = div()
            .id("overlay-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when_some(self.scroll.clone(), |d, scroll| d.track_scroll(&scroll))
            .flex()
            .flex_col()
            .when(modal, |d| d.p(inset).gap(self.modal_gap))
            .when(floating, |d| d.px(SPACE_12).py(SPACE_8).gap(SPACE_8))
            .children(children);
        if self.header && (modal || floating) {
            let mut header = super::panel_header("overlay-header", self.title.clone(), self.skin)
                .on(Ground::Raised)
                .inset(inset);
            if let Some(heading) = heading {
                header = header.selector(heading);
            }
            card = card.child(match dismiss.clone() {
                Some(dismiss) => header.on_close(move |window, cx| dismiss(window, cx)),
                None => header,
            });
        }
        if let Some(shortcuts) = self.shortcuts.take() {
            card = card.child(
                div()
                    .flex_shrink_0()
                    .px(SPACE_16)
                    .py(SPACE_8)
                    .border_b_1()
                    .border_color(self.skin.border)
                    .child(shortcuts),
            );
        }
        card = card.child(body);
        if let Some(slot) = self.measure.take() {
            card = card.relative().child(slot.probe());
        }
        // A covered action must not remain in the focus or accessibility tree.
        if self.toolbar_menu.is_none()
            && let Some(footer) = self.footer.take()
        {
            card = card.child(
                div()
                    .flex_shrink_0()
                    .px(inset)
                    .py(if floating { SPACE_6 } else { SPACE_8 })
                    .border_t_1()
                    .border_color(self.skin.border)
                    .child(footer),
            );
        }
        if let Some(menu) = self.toolbar_menu {
            card = card.relative().child(menu);
        }
        let trap = self.focus.clone();
        let card_id = self.id.clone();
        let trapped = move |card: Stateful<Div>| match &trap {
            // The trap reports the card's own id, so the card keeps its element state.
            Some(focus) => card.focus_trap(card_id.clone(), focus).into_any_element(),
            None => card.into_any_element(),
        };
        match self.mode {
            Mode::Docked { width: _, bottom } => div()
                .debug_selector(|| "review-dock".into())
                .size_full()
                .absolute()
                .inset_0()
                .block_mouse_except_scroll()
                .flex()
                .justify_end()
                // Leave the workspace's own outer border visible.
                .pr(SPACE_8 + px(1.))
                .pb(bottom + px(1.))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    if let Some(dismiss) = &dismiss {
                        dismiss(w, cx);
                    }
                    cx.stop_propagation();
                })
                .child(trapped(
                    card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                ))
                .into_any_element(),
            Mode::Modal(_) | Mode::Fill => div()
                .id(ElementId::NamedChild(
                    std::sync::Arc::new(self.id.clone()),
                    "backdrop".into(),
                ))
                .absolute()
                .inset_0()
                .occlude()
                .bg(dim)
                .flex()
                .items_start()
                .when(!self.start, |d| d.justify_center())
                .when(fill, |d| d.p(FILL_MARGIN))
                .when(!fill, |d| d.px(SPACE_20).pt(MODAL_TOP).pb(SPACE_20))
                .on_mouse_down(MouseButton::Left, {
                    let dismiss = dismiss.clone();
                    move |_, window, cx| {
                        if let Some(dismiss) = &dismiss {
                            dismiss(window, cx);
                        }
                        cx.stop_propagation();
                    }
                })
                .child(trapped(
                    card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                ))
                .into_any_element(),
            Mode::Floating { pane, row } => {
                floating::form(pane, row, card, self.min_height, dismiss, trapped)
            }
            Mode::Anchored(anchor) if self.contained => floating::menu(anchor, card, dismiss),
            Mode::Anchored(anchor) => {
                let Some(target) = anchor.bounds() else {
                    return div().into_any_element();
                };
                let outside = dismiss.clone();
                let gone = dismiss.clone();
                let card = card
                    .on_mouse_down_out(move |event, window, cx| {
                        if !target.contains(&event.position)
                            && let Some(dismiss) = &outside
                        {
                            dismiss(window, cx);
                        }
                    })
                    .child(
                        canvas(
                            move |_, window, cx| {
                                if !anchor.take_seen()
                                    && let Some(dismiss) = gone.clone()
                                {
                                    window.defer(cx, move |window, cx| dismiss(window, cx));
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_0(),
                    );
                deferred(
                    anchored()
                        .attach(target, Anchor::BottomLeft)
                        .anchor(Anchor::TopLeft)
                        .offset(point(px(0.), ANCHORED_GAP))
                        .snap_to_window_with_margin(ANCHORED_MARGIN)
                        .child(trapped(card)),
                )
                .with_priority(1)
                .into_any_element()
            }
        }
    }
}

/// Preferred room below a toolbar. A floating sheet supplies its own origin;
/// only a modal without a measurement starts at the window's modal inset.
pub fn menu_room_in_sheet(anchor_bottom: Pixels, sheet: Option<Bounds<Pixels>>) -> Pixels {
    let bottom = sheet.map_or(MODAL_TOP + SHEET_WITH_MENU_HEIGHT, |sheet| {
        sheet.top() + sheet.size.height.max(SHEET_WITH_MENU_HEIGHT)
    });
    (bottom - anchor_bottom - ANCHORED_GAP - ANCHORED_MARGIN).max(MENU_MIN_ROOM)
}

/// How wide one monospace character is at Body size, rounded up, and one of the proportional
/// characters beside it. A heading cannot measure its text before it is laid out, so it
/// budgets characters instead.
const HEADING_MONO_WIDTH: f32 = 8.;
const HEADING_TEXT_WIDTH: f32 = 7.;

/// Cuts `text` to at most `max` characters by dropping its start, which for a path is the
/// part that says least. A cut text begins with an ellipsis.
pub fn cut_left(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let tail: String = text.chars().skip(count - (max - 1)).collect();
    format!("…{tail}")
}

/// How many characters of a path fit in a modal's header beside `detail`, in a window
/// `window_width` wide. The modal is as wide as its kind allows, less the window's margins.
pub fn heading_path_chars(window_width: f32, modal: Modal, detail: &str) -> usize {
    let card = modal
        .width()
        .min(px(window_width - 2. * f32::from(SPACE_20)));
    path_room(card, detail)
}

pub(crate) fn path_room(card: Pixels, detail: &str) -> usize {
    let beside = f32::from(SPACE_12 + SPACE_6 + SPACE_8 + CONTROL_HEIGHT + SPACE_8)
        + 2.
        + detail.chars().count() as f32 * HEADING_TEXT_WIDTH;
    ((f32::from(card) - beside) / HEADING_MONO_WIDTH)
        .floor()
        .max(8.) as usize
}

/// A header's title that is a path: the path in the code font, cut from the left to
/// `path_chars`, then what it points at. Both are Muted, so the header reads as an address
/// and not as a heading.
pub fn path_heading(
    path: &str,
    detail: impl Into<SharedString>,
    path_chars: usize,
    skin: Skin,
    ground: Ground,
) -> Div {
    let ink = skin.ink(Ink::Muted, skin.ground(ground));
    div()
        .flex()
        .items_center()
        .gap(SPACE_8)
        .min_w_0()
        .child(
            div()
                .debug_selector(|| "heading-path".into())
                .min_w_0()
                .ty(Ty::Body)
                .mono()
                .text_color(ink)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(cut_left(path, path_chars)),
        )
        .child(
            div()
                .flex_shrink_0()
                .ty(Ty::Body)
                .text_color(ink)
                .whitespace_nowrap()
                .child(detail.into()),
        )
}

/// An anchored overlay of rows, read as a menu.
pub fn menu(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    anchor: &AnchorSlot,
    skin: Skin,
) -> Overlay {
    anchored_overlay(id, title, anchor, skin).role(Role::Menu)
}

/// A row for a menu: a list row on the raised ground, read as a menu item.
pub fn menu_row(row: ListRow) -> ListRow {
    row.on(Ground::Raised).role(Role::MenuItem)
}

/// What a notice is about. Neutral says a fact; the others carry their tone's meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeTone {
    Neutral,
    Accent,
    Ok,
    Warning,
    Danger,
}

impl NoticeTone {
    pub const ALL: [NoticeTone; 5] = [
        NoticeTone::Neutral,
        NoticeTone::Accent,
        NoticeTone::Ok,
        NoticeTone::Warning,
        NoticeTone::Danger,
    ];

    fn tone(self) -> Option<Tone> {
        match self {
            NoticeTone::Neutral => None,
            NoticeTone::Accent => Some(Tone::Accent),
            NoticeTone::Ok => Some(Tone::Ok),
            NoticeTone::Warning => Some(Tone::Warn),
            NoticeTone::Danger => Some(Tone::Danger),
        }
    }

    fn icon(self) -> IconName {
        match self {
            NoticeTone::Neutral | NoticeTone::Accent => IconName::Info,
            NoticeTone::Ok => IconName::CircleCheck,
            NoticeTone::Warning => IconName::TriangleAlert,
            NoticeTone::Danger => IconName::CircleX,
        }
    }
}

/// A notice whose text would get less than this puts its action on the next line.
const NOTICE_TEXT_MIN: Pixels = px(200.);

/// A sentence the reader should see, with an optional title and action. Warnings and
/// failures are announced as alerts.
#[derive(IntoElement)]
pub struct Notice {
    id: ElementId,
    tone: NoticeTone,
    text: SharedString,
    title: Option<SharedString>,
    action: Option<AnyElement>,
    skin: Skin,
    ground: Ground,
    test_support: bool,
}

pub fn notice(
    id: impl Into<ElementId>,
    tone: NoticeTone,
    text: impl Into<SharedString>,
    skin: Skin,
) -> Notice {
    Notice {
        id: id.into(),
        tone,
        text: text.into(),
        title: None,
        action: None,
        skin,
        ground: Ground::Surface,
        test_support: false,
    }
}

impl Notice {
    pub fn on(mut self, ground: Ground) -> Self {
        self.ground = ground;
        self
    }

    /// Opt this notice into element-id test queries without registering every
    /// notice in the application.
    pub fn test_support(mut self) -> Self {
        self.test_support = true;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.action = Some(action.into_any_element());
        self
    }

    /// The fill the notice paints, which its text and action are solved against.
    pub fn fill(&self) -> Hsla {
        match self.tone.tone() {
            Some(tone) => self.skin.tint(tone, self.ground),
            None => self.skin.control(self.ground),
        }
    }

    pub fn frame(&self) -> Stateful<Div> {
        let skin = self.skin;
        let line = match self.tone.tone() {
            Some(tone) => skin.tint_border(tone, self.ground),
            None => skin.border,
        };
        let role = match self.tone {
            NoticeTone::Warning | NoticeTone::Danger => Role::Alert,
            _ => Role::Status,
        };
        div()
            .id(self.id.clone())
            .debug_selector(|| self.id.to_string())
            .role(role)
            .aria_label(match &self.title {
                Some(title) => format!("{title}. {}", self.text),
                None => self.text.to_string(),
            })
            .flex()
            .items_start()
            .gap(SPACE_8)
            .px(SPACE_12)
            .py(SPACE_8)
            .rounded(RADIUS_MD)
            .bg(self.fill())
            .border_1()
            .border_color(line)
    }
}

impl RenderOnce for Notice {
    fn render(mut self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let fill = self.fill();
        let skin = self.skin;
        let mark = match self.tone.tone() {
            Some(tone) => skin.tone_ink(tone, fill),
            None => skin.ink(Ink::Muted, fill),
        };
        let action = self.action.take();
        let text_min = if action.is_some() {
            NOTICE_TEXT_MIN
        } else {
            px(0.)
        };
        let notice = self
            .frame()
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(Icon::new(self.tone.icon()).size(ICON_SIZE).text_color(mark)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(SPACE_8)
                    .child(
                        div()
                            .flex_1()
                            .min_w(text_min)
                            .flex()
                            .flex_col()
                            .when_some(self.title.clone(), |d, title| {
                                d.child(
                                    div()
                                        .ty(Ty::Heading)
                                        .text_color(skin.ink(Ink::Text, fill))
                                        .child(title),
                                )
                            })
                            .child(
                                div()
                                    .ty(Ty::Body)
                                    .text_color(skin.ink(Ink::Text, fill))
                                    .child(self.text.clone()),
                            ),
                    )
                    .when_some(action, |d, action| {
                        d.child(div().flex_shrink_0().child(action))
                    }),
            );
        if self.test_support {
            notice.test_support().into_any_element()
        } else {
            notice.into_any_element()
        }
    }
}

/// A passing status that floats over the content. It takes no room and no clicks.
pub fn floating_status(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
) -> Stateful<Div> {
    let text = text.into();
    let id = id.into();
    let selector = id.to_string();
    div()
        .id(id)
        .debug_selector(move || selector)
        .role(Role::Status)
        .aria_label(text.clone())
        .max_w_full()
        .px(SPACE_12)
        .py(SPACE_8)
        .rounded(RADIUS_LG)
        .bg(skin.raised)
        .border_1()
        .border_color(skin.border)
        .shadow(floating_card_shadow())
        .ty(Ty::Caption)
        .text_color(skin.ink(Ink::Text, skin.raised))
        .whitespace_normal()
        .child(text)
}

/// A grey sentence in Caption that says what the content around it is, such as when a list
/// was captured. It states a fact; a notice is for what needs attention.
pub fn note(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .px(TEXT_EDGE)
        .ty(Ty::Caption)
        .text_color(skin.ink(Ink::Muted, skin.ground(ground)))
        .whitespace_normal()
        .child(text)
}

/// `empty` for a panel whose lists are framed: it starts on the panel's text edge, where the
/// rows it stands in for would have their frame.
pub fn panel_empty(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    empty(id, text, skin, ground).px(TEXT_EDGE)
}

/// `loading` for a panel whose lists are framed, on the panel's text edge.
pub fn panel_loading(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    loading(id, text, skin, ground).px(TEXT_EDGE)
}

/// One sentence where rows would be, when there are none.
pub fn empty(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .px(SPACE_8)
        .py(SPACE_8)
        .ty(Ty::Body)
        .text_color(skin.ink(Ink::Muted, skin.ground(ground)))
        .child(text)
}

/// One line for live work outside the diff. The label remains readable at rest.
pub fn loading(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    loading_line(
        id.into(),
        text.into(),
        skin,
        ground,
        super::controls::activity(skin, ground),
    )
}

pub(crate) fn still_loading(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    skin: Skin,
    ground: Ground,
) -> Stateful<Div> {
    loading_line(
        id.into(),
        text.into(),
        skin,
        ground,
        super::status_mark("activity", super::Status::Working, skin, ground),
    )
}

fn loading_line(
    id: ElementId,
    text: SharedString,
    skin: Skin,
    ground: Ground,
    mark: Stateful<Div>,
) -> Stateful<Div> {
    let ink = skin.ink(Ink::Muted, skin.ground(ground));
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .px(SPACE_8)
        .py(SPACE_8)
        .flex()
        .items_center()
        .gap(SPACE_8)
        .ty(Ty::Caption)
        .text_color(ink)
        .child(mark)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn summary_inks_read_on_the_fill_inside_the_focus_ring_and_under_the_pointer() {
        use crate::theme::to_rgb;
        use diffz_core::theme::Theme;
        let theme = Theme::parse(
            "[skin]\nbase = \"#000000\"\nsurface = \"#666666\"\ntext = \"#ffffff\"\nmuted = \"#bebebe\"\n",
            std::path::Path::new("."),
        ).unwrap();
        let skin = Skin::from_theme(&theme);
        let on = Ground::Surface;
        for hovered in [false, true] {
            let colors = summary_colors(skin, on, hovered);
            for ink in [colors.count, colors.caption] {
                let ratio = to_rgb(ink).contrast_ratio(to_rgb(colors.fill));
                assert!(ratio >= 4.5, "hovered={hovered}: {ratio}");
            }
        }
        let ring = focus_ring(skin, on);
        assert!(to_rgb(ring[0].color).contrast_ratio(to_rgb(ring[1].color)) >= 3.0);
    }

    #[gpui_kit::test]
    fn a_narrow_notice_puts_its_action_below_the_text(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;

        struct Sample(Pixels);
        impl Render for Sample {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let skin = Skin::new(true);
                div().w(self.0).child(
                    notice("notice", NoticeTone::Danger, "Try again later.", skin)
                        .title("Could not open this source")
                        .action(div().id("action").test_support().w(px(200.)).h(px(26.)))
                        .test_support(),
                )
            }
        }
        for (width, below) in [(px(560.), false), (px(300.), true)] {
            let (_, visual) = cx.add_window_view(|_, _| Sample(width));
            visual.update(|w, cx| {
                w.render_frame(cx);
                let notice = w.find("notice").bounds();
                let action = w.find("action").bounds();
                assert_eq!(action.top() >= notice.top() + px(40.), below, "{width:?}");
                assert!(notice.size.height < px(120.), "{notice:?}");
            });
        }
    }

    #[gpui_kit::test]
    fn hovering_the_cell_changes_the_ink_during_text_layout(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;

        #[derive(IntoElement)]
        struct ReadInk(Rc<Cell<Hsla>>);
        impl RenderOnce for ReadInk {
            fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
                self.0.set(window.text_style().color);
                "Comments"
            }
        }
        struct Sample(Rc<Cell<Hsla>>);
        impl Render for Sample {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let skin = Skin::new(true);
                div().p(SPACE_12).child(
                    div().id("cell").group(SUMMARY_GROUP).test_support().child(
                        summary_line("caption", Ty::Caption, skin.text, skin.muted)
                            .child(ReadInk(self.0.clone())),
                    ),
                )
            }
        }
        let ink = Rc::new(Cell::new(Hsla::default()));
        let (_, visual) = cx.add_window_view(|_, _| Sample(ink.clone()));
        visual.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(ink.get(), Skin::new(true).text);
            window.hover("cell", cx);
            window.render_frame(cx);
            assert_eq!(ink.get(), Skin::new(true).muted);
        });
    }

    #[test]
    fn a_path_that_fits_is_left_alone() {
        assert_eq!(cut_left("src/lib.rs", 10), "src/lib.rs");
        assert_eq!(cut_left("src/lib.rs", 40), "src/lib.rs");
    }

    #[test]
    fn a_long_path_loses_its_start_and_keeps_its_end() {
        let cut = cut_left("crates/ui/src/review_panels/thread.rs", 16);
        assert_eq!(cut.chars().count(), 16);
        assert!(cut.starts_with('…'));
        assert!(cut.ends_with("els/thread.rs"));
        assert_eq!(cut_left("abc", 0), "");
        assert_eq!(cut_left("abcdef", 1), "…");
    }

    #[test]
    fn cutting_counts_characters_not_bytes() {
        assert_eq!(cut_left("src/é/ü.rs", 6), "…/ü.rs");
    }

    #[test]
    fn a_narrow_window_budgets_fewer_path_characters() {
        let wide = heading_path_chars(1360., Modal::Sheet, "Right · line 12");
        let narrow = heading_path_chars(900., Modal::Sheet, "Right · line 12");
        let small = heading_path_chars(600., Modal::Sheet, "Right · line 12");
        assert_eq!(wide, narrow, "the sheet is 680 px wide in both");
        assert!(small < narrow);
        assert!(heading_path_chars(300., Modal::Sheet, "Right · line 12") >= 8);
        assert!(
            heading_path_chars(900., Modal::Sheet, "Right · lines 12–140")
                < heading_path_chars(900., Modal::Sheet, "Left · line 1")
        );
    }
}
