//! Every shared block in every state, in one window: `diffz --gallery`. It is the
//! reference for how a block looks, and the place a new look is added and checked first.
use super::Role;
use super::*;
use crate::icons::AppIcon;
use crate::theme::{Ground, Ink, Skin, Tone, code_font, ui_font};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::{
    IconName,
    input::{InputEvent, InputState, TextareaState},
};
use gpui_kit::{Role as A11yRole, prelude::*, *};

mod marker;
mod media;
mod playback;
mod range;

/// The candidates the weight specimen draws. The interface family comes first; the rest are
/// the families the Linux choice was made between.
const SPECIMEN_FAMILIES: [&str; 4] = [".SystemUIFont", "DejaVu Sans", "Noto Sans", "Adwaita Sans"];
const SPECIMEN_WEIGHTS: [(&str, FontWeight); 4] = [
    ("Regular", FontWeight::NORMAL),
    ("Medium", FontWeight::MEDIUM),
    ("Semibold", FontWeight::SEMIBOLD),
    ("Bold", FontWeight::BOLD),
];
const LABEL_WIDTH: Pixels = px(176.);
const PAGE_WIDTH: Pixels = px(1040.);
const SAMPLE_ROW_WIDTH: Pixels = px(440.);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Controls,
    Rows,
    Frames,
    Media,
    Lenses,
    Type,
}

impl Page {
    const ALL: [Page; 6] = [
        Page::Controls,
        Page::Rows,
        Page::Frames,
        Page::Media,
        Page::Lenses,
        Page::Type,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Controls => "Controls",
            Page::Rows => "Rows",
            Page::Frames => "Frames",
            Page::Media => "Media",
            Page::Lenses => "Lenses",
            Page::Type => "Type",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MenuAt {
    Inline,
    Edge,
    Title,
}

/// The kinds a context panel can show, with the count it holds for each where it has one.
const PANEL_KINDS: [(&str, Option<usize>); 7] = [
    ("Description", None),
    ("Comments", Some(12)),
    ("Checks", Some(3)),
    ("Annotations", Some(0)),
    ("Lenses", None),
    ("Evidence", None),
    ("Sessions", Some(2)),
];

pub struct Gallery {
    excerpts: super::ExcerptCache,
    dark: bool,
    page: Page,
    focus: FocusHandle,
    scroll: ScrollHandle,
    smooth_scroll: crate::scrolling::SmoothScroll,
    filter: usize,
    panel_kind: usize,
    switch_on: bool,
    expanded: bool,
    current: usize,
    search: Entity<InputState>,
    find: Entity<InputState>,
    long: Entity<InputState>,
    picker_query: Entity<InputState>,
    picker_cursor: usize,
    decision: usize,
    draft: Entity<TextareaState>,
    draft_focus: Entity<TextareaState>,
    draft_read_only: Entity<TextareaState>,
    count: Entity<InputState>,
    grid_size: (usize, usize),
    floating: bool,
    form_button: FocusHandle,
    modal: Option<Modal>,
    modal_focus: FocusHandle,
    modal_return: Option<FocusHandle>,
    menu: Option<MenuAt>,
    menu_focus: FocusHandle,
    inline_anchor: AnchorSlot,
    edge_anchor: AnchorSlot,
    inline_button: FocusHandle,
    edge_button: FocusHandle,
    title_anchor: AnchorSlot,
    title_button: FocusHandle,
    motion_index: usize,
    motion_focus: FocusHandle,
    motion_anchor: AnchorSlot,
    splitter_focus: FocusHandle,
    splitter_anchor: AnchorSlot,
    panel_width: Pixels,
    reason: Option<SharedString>,
    range: range::Sample,
    pictures: media::Pictures,
    still_focus: [FocusHandle; 3],
    still_anchors: [AnchorSlot; 3],
    copy_focus: [FocusHandle; 3],
    copy_anchors: [AnchorSlot; 3],
    description_focus: [FocusHandle; 2],
    video_focus: FocusHandle,
    video_anchor: AnchorSlot,
    video_pressed: bool,
    posters: [(PosterActions, AnchorSlot); 3],
    poster_loaded: bool,
    poster_opened: bool,
    video_controls: [FocusHandle; 4],
    video_time: u32,
    video_playing: bool,
    video_press: PromptPress,
    load_press: PromptPress,
    description_anchor: AnchorSlot,
    description_loaded: bool,
    animation_focus: [FocusHandle; 2],
    animation_pane: AnchorSlot,
    reduced_focus: FocusHandle,
    reduced_pane: AnchorSlot,
    transport: Transport,
    playback_focus: [FocusHandle; 3],
    playback_anchor: AnchorSlot,
    viewport: Size<Pixels>,
    viewer: Option<(media::Pair, MediaSide)>,
    viewer_focus: FocusHandle,
    viewer_return: Option<FocusHandle>,
}

/// Opens the gallery window and runs until it closes.
pub fn launch_gallery(activation_token: Option<String>) {
    crate::app::application_with_activation_token(activation_token)
        .with_assets(crate::icons::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            crate::theme::configure_typography(cx, None);
            crate::app::apply_appearance(true, None, None, cx);
            cx.activate(true);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1360.), px(900.)),
                    cx,
                ))),
                window_min_size: Some(size(px(780.), px(520.))),
                #[cfg(target_os = "linux")]
                app_id: Some("io.github.zzwong.Diffz".to_string()),
                ..Default::default()
            };
            cx.spawn(async move |cx| {
                let opened = cx
                    .update(|cx| {
                        gpui_kit::open_window(options, cx, |window, cx| {
                            window.set_window_title("diffz gallery");
                            let view = cx.new(|cx| Gallery::new(window, cx));
                            view.read(cx).focus.clone().focus(window, cx);
                            view
                        })
                    })
                    .await;
                if let Err(e) = opened {
                    eprintln!("could not create native window: {e}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
}

impl Gallery {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &'static str,
                     value: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        cx.spawn(async move |this, cx| {
            let pictures = cx.background_spawn(async { media::pictures() }).await;
            let _ = this.update(cx, |gallery, cx| {
                gallery.pictures = pictures.map_or(media::Pictures::Failed, media::Pictures::Ready);
                cx.notify();
            });
        })
        .detach();
        let picker_query = input("Search pages…", "", window, cx);
        cx.subscribe(&picker_query, |g, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                g.picker_cursor = 0;
                cx.notify();
            }
        })
        .detach();
        let still_focus = std::array::from_fn(|_| cx.focus_handle());
        let copy_focus = std::array::from_fn(|_| cx.focus_handle());
        let posters = std::array::from_fn(|index| {
            let actions = PosterActions::new(cx);
            for handle in [&actions.open, &actions.load, &actions.view] {
                cx.on_focus(handle, window, move |g, _, cx| {
                    g.reveal_sample(&g.posters[index].1, cx)
                })
                .detach();
            }
            (actions, AnchorSlot::new())
        });
        let video_focus = cx.focus_handle();
        cx.on_focus(&video_focus, window, |g, _, cx| {
            g.reveal_sample(&g.video_anchor, cx)
        })
        .detach();
        let description_focus = [cx.focus_handle(), cx.focus_handle()];
        for handle in &description_focus {
            cx.on_focus(handle, window, |g, _, cx| {
                g.reveal_sample(&g.description_anchor, cx)
            })
            .detach();
        }
        let animation_focus = [cx.focus_handle(), cx.focus_handle()];
        let reduced_focus = cx.focus_handle();
        let playback_focus = std::array::from_fn(|_| cx.focus_handle());
        for handle in animation_focus
            .iter()
            .chain([&reduced_focus])
            .chain(&still_focus)
            .chain(&copy_focus)
            .chain(&playback_focus)
        {
            cx.on_focus(handle, window, Self::reveal_media).detach();
        }
        cx.observe_window_activation(window, |_, window, cx| {
            motion::activated(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe_window_visibility(window, |_, _, _, cx| cx.notify())
            .detach();
        let motion_focus = cx.focus_handle();
        cx.on_focus(&motion_focus, window, |gallery, _, cx| {
            gallery.reveal_sample(&gallery.motion_anchor, cx);
        })
        .detach();
        let splitter_focus = cx.focus_handle();
        cx.on_focus(&splitter_focus, window, |gallery, _, cx| {
            gallery.reveal_sample(&gallery.splitter_anchor, cx);
        })
        .detach();
        Self {
            dark: true,
            excerpts: Default::default(),
            page: Page::Controls,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            smooth_scroll: Default::default(),
            filter: 1,
            panel_kind: 0,
            switch_on: true,
            expanded: true,
            current: 1,
            search: input("Filter files…", "", window, cx),
            find: input("Find in diff", "Show", window, cx),
            long: input(
                "Path",
                "crates/ui/src/review_panels/conversation/thread_summary_with_a_long_name.rs",
                window,
                cx,
            ),
            picker_query,
            picker_cursor: 0,
            decision: 1,
            draft: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(4)
                    .placeholder("Leave a comment…")
            }),
            draft_focus: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(4)
                    .default_value("This branch reads the cache twice.")
            }),
            draft_read_only: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .rows(4)
                    .default_value("Published on GitHub. It cannot be edited here.")
            }),
            count: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value("3")
                    .min(1.)
                    .max(20.)
            }),
            grid_size: (3, 2),
            floating: false,
            form_button: cx.focus_handle(),
            modal: None,
            modal_focus: cx.focus_handle(),
            modal_return: None,
            menu: None,
            menu_focus: cx.focus_handle(),
            inline_anchor: AnchorSlot::new(),
            edge_anchor: AnchorSlot::new(),
            inline_button: cx.focus_handle(),
            edge_button: cx.focus_handle(),
            title_anchor: AnchorSlot::new(),
            title_button: cx.focus_handle(),
            motion_index: 0,
            motion_focus,
            motion_anchor: AnchorSlot::new(),
            splitter_focus,
            splitter_anchor: AnchorSlot::new(),
            panel_width: SAMPLE_ROW_WIDTH / 2.,
            reason: None,
            range: range::Sample::new(window, cx),
            pictures: media::Pictures::Pending,
            still_focus,
            still_anchors: Default::default(),
            copy_focus,
            copy_anchors: Default::default(),
            description_focus,
            description_anchor: AnchorSlot::new(),
            video_focus,
            video_anchor: AnchorSlot::new(),
            video_pressed: false,
            posters,
            poster_loaded: false,
            poster_opened: false,
            video_controls: std::array::from_fn(|_| cx.focus_handle()),
            video_time: 0,
            video_playing: false,
            video_press: PromptPress::default(),
            load_press: PromptPress::default(),
            description_loaded: false,
            animation_focus,
            animation_pane: AnchorSlot::new(),
            reduced_focus,
            reduced_pane: AnchorSlot::new(),
            transport: Transport::Ready,
            playback_focus,
            playback_anchor: AnchorSlot::new(),
            viewport: window.viewport_size(),
            viewer: None,
            viewer_focus: cx.focus_handle(),
            viewer_return: None,
        }
    }

    fn skin(&self) -> Skin {
        Skin::new(self.dark)
    }

    /// A handler for a block that runs `f` on the gallery.
    fn act<A: 'static>(
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, A, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(A, &mut Window, &mut App) + 'static {
        let this = cx.entity().downgrade();
        move |arg, window, cx| {
            let _ = this.update(cx, |gallery, cx| {
                f(gallery, arg, window, cx);
                cx.notify();
            });
        }
    }

    fn open_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.modal_return = window.focused(cx);
        self.modal = Some(modal);
        match modal {
            Modal::Picker => {
                self.picker_cursor = 0;
                self.picker_query
                    .update(cx, |q, c| q.set_value("", window, c));
                self.picker_query
                    .read(cx)
                    .focus_handle(cx)
                    .focus(window, cx);
            }
            Modal::Sheet => self.modal_focus.focus(window, cx),
        }
        cx.notify();
    }

    /// A click on the button whose menu is open closes it; the menu leaves that press to
    /// the button.
    fn open_menu(&mut self, at: MenuAt, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu == Some(at) {
            self.menu = None;
            match at {
                MenuAt::Inline => &self.inline_button,
                MenuAt::Edge => &self.edge_button,
                MenuAt::Title => &self.title_button,
            }
            .focus(window, cx);
        } else {
            self.menu = Some(at);
            self.menu_focus.focus(window, cx);
        }
        cx.notify();
    }
}

/// Move the specimen below its label before even a paired media sample gets squeezed.
fn specimen(
    label: impl Into<SharedString>,
    note: Option<&str>,
    skin: Skin,
    content: impl IntoElement,
) -> Div {
    let label = label.into();
    let note = note.map(|note| SharedString::from(note.to_string()));
    let fill = skin.ground(Ground::Raised);
    div()
        .px(SPACE_12)
        .py(SPACE_12)
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(SPACE_16)
        .gap_y(SPACE_8)
        .child(
            div()
                .w(LABEL_WIDTH)
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(SPACE_2)
                .child(
                    div()
                        .ty(Role::Body)
                        .text_color(skin.ink(Ink::Text, fill))
                        .child(label),
                )
                .when_some(note, |d, note| {
                    d.child(
                        div()
                            .ty(Role::Caption)
                            .text_color(skin.ink(Ink::Muted, fill))
                            .child(note),
                    )
                }),
        )
        .child(
            div()
                .flex_1()
                .flex_basis(MEDIA_STACK_BELOW)
                .max_w_full()
                .min_w_0()
                .min_h(CONTROL_HEIGHT)
                .flex()
                .flex_wrap()
                .items_center()
                .gap(SPACE_8)
                .child(content),
        )
}

/// A block's heading and the card of its states.
fn block(
    id: &'static str,
    title: &'static str,
    count: Option<String>,
    skin: Skin,
    states: Vec<Div>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .child(
            section_heading(SharedString::from(format!("{id}-heading")), title, skin)
                .when_some(count, |h, count| h.count(count)),
        )
        .child(card(SharedString::from(format!("{id}-card")), title, skin).rows(states))
}

fn wrap(children: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(SPACE_8)
        .children(children)
}

fn sample_list(skin: Skin, rows: impl IntoIterator<Item = impl IntoElement>) -> Div {
    div()
        .w(SAMPLE_ROW_WIDTH)
        .max_w_full()
        .flex()
        .flex_col()
        .gap(SPACE_2)
        .children(rows)
        .text_color(skin.ink(Ink::Text, skin.ground(Ground::Raised)))
}

impl Gallery {
    fn live_block(
        &self,
        id: &'static str,
        title: &'static str,
        count: Option<String>,
        skin: Skin,
        rows: Vec<Div>,
    ) -> Div {
        let rows = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| div().child(reveal_row((id, index), &self.scroll, row)))
            .collect();
        block(id, title, count, skin, rows)
    }

    fn controls(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let skin = self.skin();
        let on = Ground::Raised;
        let styles = |shown: Shown, prefix: &'static str| {
            wrap(
                ButtonStyle::ALL
                    .into_iter()
                    .enumerate()
                    .map(move |(ix, style)| {
                        button(
                            SharedString::from(format!("{prefix}-{ix}")),
                            format!("{style:?}"),
                            skin,
                        )
                        .style(style)
                        .on(on)
                        .shown(shown)
                    }),
            )
        };
        let reason_to_status = Self::act(cx, |g, reason: Option<SharedString>, _, _| {
            g.reason = reason;
        });
        let buttons = self.live_block(
            "buttons",
            "Button",
            Some("5 styles".into()),
            skin,
            vec![
                specimen(
                    "Idle",
                    Some("Quiet sits in bars; Primary is the one main action."),
                    skin,
                    styles(Shown::Live, "idle"),
                ),
                specimen("Hover target", None, skin, styles(Shown::Hover, "hover")),
                specimen(
                    "Focused",
                    Some("2 px ring, 1 px gap. It takes no space."),
                    skin,
                    styles(Shown::Focus, "focus"),
                ),
                specimen(
                    "With an icon",
                    None,
                    skin,
                    wrap([
                        button("icon-find", "Find", skin)
                            .icon(IconName::Search)
                            .on(on)
                            .into_any_element(),
                        icon_button("icon-only", IconName::Search, "Find in diff", skin)
                            .style(ButtonStyle::Quiet)
                            .on(on)
                            .into_any_element(),
                        button("icon-approve", "Approve", skin)
                            .style(ButtonStyle::Primary)
                            .icon(IconName::Check)
                            .on(on)
                            .into_any_element(),
                    ]),
                ),
                specimen(
                    "Chosen toggle",
                    Some("A bar button that is on keeps its tint under the pointer."),
                    skin,
                    wrap([
                        icon_button("toggle-on", IconName::PanelLeft, "Toggle file tree", skin)
                            .style(ButtonStyle::Quiet)
                            .selected(true)
                            .on(on)
                            .into_any_element(),
                        icon_button(
                            "toggle-on-hover",
                            IconName::PanelLeft,
                            "Toggle file tree",
                            skin,
                        )
                        .style(ButtonStyle::Quiet)
                        .selected(true)
                        .shown(Shown::Hover)
                        .on(on)
                        .into_any_element(),
                        icon_button("toggle-off", IconName::PanelLeft, "Toggle file tree", skin)
                            .style(ButtonStyle::Quiet)
                            .selected(false)
                            .on(on)
                            .into_any_element(),
                        button("toggle-wrap", "Wrap", skin)
                            .selected(true)
                            .on(on)
                            .into_any_element(),
                    ]),
                ),
                specimen(
                    "Command",
                    Some("The tooltip names the key."),
                    skin,
                    button("command-find", "Find…", skin).on(on).command(
                        "Find in diff",
                        crate::commands::Command::Find,
                        |_, _, _| {},
                    ),
                ),
                specimen(
                    "Copies",
                    Some("Says Copied for two seconds after a click."),
                    skin,
                    wrap([
                        button("copy-sha", "Copy SHA", skin)
                            .icon(IconName::Copy)
                            .copies("e720152")
                            .on(on)
                            .into_any_element(),
                        button("copy-after", "Copy SHA", skin)
                            .icon(IconName::Copy)
                            .on(on)
                            .control(true)
                            .into_any_element(),
                    ]),
                ),
                specimen(
                    "Disabled",
                    Some("Faint ink on the neutral fill, with its reason as text."),
                    skin,
                    wrap([
                        button("disabled-below", "Publish", skin)
                            .style(ButtonStyle::Primary)
                            .disabled("Sign in to GitHub to publish.")
                            .on(on)
                            .into_any_element(),
                        button("disabled-beside", "Delete draft", skin)
                            .style(ButtonStyle::Danger)
                            .disabled("Nothing to delete.")
                            .reason_beside()
                            .on(on)
                            .into_any_element(),
                    ]),
                ),
                specimen(
                    "Disabled in a bar",
                    Some("No room beside it: the reason shows in the status bar on hover."),
                    skin,
                    wrap([
                        icon_button("disabled-bar", IconName::Search, "Find in diff", skin)
                            .style(ButtonStyle::Quiet)
                            .disabled("Open a review to search it.")
                            .reason_elsewhere(reason_to_status)
                            .on(on)
                            .into_any_element(),
                        div()
                            .ty(Role::Caption)
                            .text_color(skin.ink(Ink::Muted, skin.ground(on)))
                            .child("Status bar on hover: Open a review to search it.")
                            .into_any_element(),
                    ]),
                ),
                specimen(
                    "Long label",
                    None,
                    skin,
                    button("long", "Open the release page for v1.24.0 on GitHub", skin)
                        .max_width(px(220.))
                        .on(on),
                ),
            ],
        );

        let pick = Self::act(cx, |g, ix: usize, _, _| g.filter = ix);
        let filters = || {
            [
                Segment::new("All"),
                Segment::new("Open"),
                Segment::new("Resolved"),
            ]
        };
        let segments = self.live_block(
            "segmented",
            "Segmented",
            None,
            skin,
            vec![
                specimen(
                    "Live",
                    Some("Click, or focus it and use the arrow keys."),
                    skin,
                    segmented("seg-live", "Filter threads", skin)
                        .segments(filters())
                        .chosen(self.filter)
                        .on(on)
                        .on_pick(pick),
                ),
                specimen(
                    "Focused",
                    None,
                    skin,
                    segmented("seg-focus", "Filter threads", skin)
                        .segments(filters())
                        .chosen(0)
                        .on(on)
                        .shown(Shown::Focus),
                ),
                specimen(
                    "Icons and counts",
                    None,
                    skin,
                    segmented("seg-counts", "Panel", skin)
                        .segments([
                            Segment::new("Comments").icon(IconName::Info).count(12),
                            Segment::new("Findings")
                                .icon(IconName::TriangleAlert)
                                .count(3),
                            Segment::new("Checks").icon(IconName::CircleCheck).count(0),
                        ])
                        .chosen(1)
                        .on(on),
                ),
            ],
        );

        let flip = Self::act(cx, |g, on: bool, _, _| g.switch_on = on);
        let toggles = self.live_block(
            "toggle",
            "Toggle",
            None,
            skin,
            vec![
                specimen(
                    "Live",
                    None,
                    skin,
                    toggle("toggle-live", "Open Home on launch", self.switch_on, skin)
                        .on(on)
                        .on_toggle(flip),
                ),
                specimen(
                    "On and off",
                    None,
                    skin,
                    wrap([
                        toggle("toggle-a", "On", true, skin)
                            .on(on)
                            .into_any_element(),
                        toggle("toggle-b", "Off", false, skin)
                            .on(on)
                            .into_any_element(),
                    ]),
                ),
                specimen(
                    "Focused",
                    None,
                    skin,
                    toggle("toggle-focus", "Soft wrap", true, skin)
                        .on(on)
                        .shown(Shown::Focus),
                ),
                specimen(
                    "Disabled",
                    None,
                    skin,
                    toggle("toggle-disabled", "Show window on launch", false, skin)
                        .disabled("Not available on Linux yet.")
                        .on(on),
                ),
            ],
        );

        let keys = self.live_block(
            "keys",
            "Keycap and key hints",
            None,
            skin,
            vec![
                specimen(
                    "Keycaps",
                    None,
                    skin,
                    wrap(["Esc", "↑", "↓", "Ctrl", "K", "?"].map(|k| keycap(k, skin, on))),
                ),
                specimen(
                    "Key hints",
                    Some("The words are each overlay's own; the last names Enter."),
                    skin,
                    key_hints(
                        "hints",
                        &[("↑↓", "Move"), ("Esc", "Close")],
                        "Run command",
                        skin,
                        on,
                    ),
                ),
                specimen(
                    "Key hints without Enter",
                    Some(
                        "For a dialog whose focus is in a text box, where Enter starts a new line.",
                    ),
                    skin,
                    key_hints_without_enter(
                        "hints-without-enter",
                        &[("Tab", "Move"), ("Esc", "Close")],
                        skin,
                        on,
                    ),
                ),
                specimen(
                    "Key hint",
                    Some(
                        "One key and its words in a status bar; pressable when it runs something.",
                    ),
                    skin,
                    wrap([
                        key_hint("hint-plain", "n", "Next hunk", skin)
                            .on(on)
                            .into_any_element(),
                        key_hint("hint-press", "c", "Comment", skin)
                            .on(on)
                            .on_click(|_, _, _| {})
                            .into_any_element(),
                        key_hint("hint-hover", "c", "Comment", skin)
                            .on(on)
                            .on_click(|_, _, _| {})
                            .shown(Shown::Hover)
                            .into_any_element(),
                        key_hint("hint-focus", "c", "Comment", skin)
                            .on(on)
                            .on_click(|_, _, _| {})
                            .shown(Shown::Focus)
                            .into_any_element(),
                    ]),
                ),
            ],
        );

        let chips = block(
            "chips",
            "Chip",
            None,
            skin,
            vec![
                specimen(
                    "Tones",
                    Some("A source, a type or a state."),
                    skin,
                    wrap([
                        chip("chip-entire", "Entire", None, skin, on),
                        chip("chip-lens", "Lens", None, skin, on),
                        chip("chip-draft", "Draft", Some(Tone::Accent), skin, on),
                        chip("chip-passed", "Passed", Some(Tone::Ok), skin, on),
                        chip("chip-stale", "Stale", Some(Tone::Warn), skin, on),
                        chip("chip-failed", "Failed", Some(Tone::Danger), skin, on),
                    ]),
                ),
                specimen(
                    "With an icon",
                    Some("A count that needs its unit: comments on a file."),
                    skin,
                    wrap([
                        icon_chip(
                            "chip-comments",
                            AppIcon::MessageSquare,
                            "3",
                            "3 comments",
                            Some(Tone::Accent),
                            skin,
                            on,
                        ),
                        icon_chip(
                            "chip-comments-plain",
                            AppIcon::MessageSquare,
                            "12",
                            "12 comments",
                            None,
                            skin,
                            on,
                        ),
                    ]),
                ),
            ],
        );

        let fill = skin.ground(on);
        let marks = block(
            "marks",
            "Status mark",
            None,
            skin,
            vec![specimen(
                "States",
                Some("A shape each, so it reads without colour."),
                skin,
                wrap(Status::ALL.into_iter().map(|status| {
                    div()
                        .flex()
                        .items_center()
                        .gap(SPACE_6)
                        .pr(SPACE_8)
                        .child(status_mark(
                            SharedString::from(format!("mark-{status:?}")),
                            status,
                            skin,
                            on,
                        ))
                        .child(
                            div()
                                .ty(Role::Caption)
                                .text_color(skin.ink(Ink::Muted, fill))
                                .child(status.label()),
                        )
                })),
            )],
        );

        let fields = self.live_block(
            "fields",
            "Field",
            None,
            skin,
            vec![
                specimen(
                    "Idle",
                    None,
                    skin,
                    div().w(px(320.)).child(
                        field("field-search", "Filter files", &self.search, skin)
                            .icon(IconName::Search)
                            .on(on),
                    ),
                ),
                specimen(
                    "Focused",
                    None,
                    skin,
                    div().w(px(320.)).child(
                        field("field-find", "Find in diff", &self.find, skin)
                            .icon(IconName::Search)
                            .trailing("3 of 12")
                            .shown(Shown::Focus)
                            .on(on),
                    ),
                ),
                specimen(
                    "Long text",
                    None,
                    skin,
                    div()
                        .w(px(320.))
                        .child(field("field-long", "Path", &self.long, skin).on(on)),
                ),
            ],
        );

        let areas = self.live_block(
            "text-area",
            "Text area and pane",
            None,
            skin,
            vec![
                specimen(
                    "Empty",
                    Some("Four lines of Body text."),
                    skin,
                    div().w(px(440.)).max_w_full().child(
                        text_area("area-empty", "Comment", &self.draft, skin).on(on),
                    ),
                ),
                specimen(
                    "Focused",
                    None,
                    skin,
                    div().w(px(440.)).max_w_full().child(
                        text_area("area-focus", "Comment", &self.draft_focus, skin)
                            .shown(Shown::Focus)
                            .on(on),
                    ),
                ),
                specimen(
                    "Read-only",
                    None,
                    skin,
                    div().w(px(440.)).max_w_full().child(
                        text_area("area-readonly", "Comment", &self.draft_read_only, skin)
                            .readonly(true)
                            .on(on),
                    ),
                ),
                specimen(
                    "Pane",
                    Some("Holds the rendered text. No fill, so Markdown reads on the ground."),
                    skin,
                    div().w(px(440.)).max_w_full().child(
                        text_pane("area-pane", "Preview", skin).child(
                            gpui_kit::base::text::TextView::markdown(
                                "area-pane-body",
                                "**Heads up.** This branch reads the cache twice; see `cache::read`.",
                            )
                            .style(markdown_style(skin, on)),
                        ),
                    ),
                ),
            ],
        );

        let pick_size = Self::act(cx, |g, (columns, rows): (usize, usize), _, _| {
            g.grid_size = (columns, rows)
        });
        let grids = self.live_block(
            "size-grid",
            "Size grid and number field",
            None,
            skin,
            vec![
                specimen(
                    "Live",
                    Some("Point at the far corner. The corner is the cursor."),
                    skin,
                    size_grid(
                        "grid-live",
                        "Table size",
                        self.grid_size.0,
                        self.grid_size.1,
                        skin,
                    )
                    .on(on)
                    .on_pick(move |columns, rows, window, cx| {
                        pick_size((columns, rows), window, cx)
                    }),
                ),
                specimen(
                    "Number field",
                    Some("Type a count, or step it with Up and Down."),
                    skin,
                    div().w(px(72.)).child(
                        field("field-count", "Columns", &self.count, skin)
                            .number()
                            .on(on),
                    ),
                ),
            ],
        );

        let open = Self::act(cx, |g, open: bool, _, _| g.expanded = open);
        let disclosures = self.live_block(
            "disclosure",
            "Disclosure",
            None,
            skin,
            vec![
                specimen(
                    "Live",
                    Some("Left closes, Right opens."),
                    skin,
                    div().w(SAMPLE_ROW_WIDTH).max_w_full().child(
                        disclosure("disclosure-live", "Approval history", self.expanded, skin)
                            .count(4)
                            .on(on)
                            .on_toggle(open),
                    ),
                ),
                specimen(
                    "Collapsed, hover",
                    None,
                    skin,
                    div().w(SAMPLE_ROW_WIDTH).max_w_full().child(
                        disclosure("disclosure-hover", "Sessions", false, skin)
                            .count(2)
                            .on(on)
                            .shown(Shown::Hover),
                    ),
                ),
                specimen(
                    "Focused",
                    None,
                    skin,
                    div().w(SAMPLE_ROW_WIDTH).max_w_full().child(
                        disclosure("disclosure-focus", "Checks", true, skin)
                            .on(on)
                            .shown(Shown::Focus),
                    ),
                ),
            ],
        );

        vec![
            buttons,
            segments,
            toggles,
            keys,
            chips,
            marks,
            fields,
            areas,
            grids,
            disclosures,
        ]
    }

    fn rows(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let skin = self.skin();
        let on = Ground::Raised;
        let fill = skin.ground(on);
        let icons = |mode| {
            let mut examples = div().flex().flex_col().flex_1().min_w_0();
            for (path, current, cursor) in [
                ("parse.py", true, false),
                ("lib.rs", false, false),
                ("index.ts", false, true),
            ] {
                let colors = row_colors(cursor, current, true, Role::Body, skin, on);
                let icon = FileIcon::new(mode, current, cursor);
                examples = examples.child(
                    icon.row(
                        div()
                            .id(SharedString::from(format!("{mode:?}-{path}")))
                            .flex()
                            .items_center()
                            .h(ROW_HEIGHT)
                            .gap(SPACE_8)
                            .px(SPACE_8)
                            .rounded(RADIUS_MD)
                            .when_some(colors.fill, |d, fill| d.bg(fill))
                            .when_some(colors.hover, |d, fill| d.hover(move |s| s.bg(fill)))
                            .ty(if current { Role::Heading } else { Role::Body })
                            .mono()
                            .text_color(colors.title)
                            .child(icon.draw(AppIcon::for_path(path), colors.detail, skin))
                            .child(path),
                    ),
                );
            }
            examples
        };
        let lrow = |id: &'static str, title: &'static str| {
            list_row(id, title, skin).on(on).on_click(|_, _, _| {})
        };
        let states = vec![
            specimen(
                "Idle",
                None,
                skin,
                sample_list(
                    skin,
                    [lrow("row-idle", "Open source")
                        .detail("GitHub, GitLab, Entire, a patch or a repository")
                        .key("Ctrl O")],
                ),
            ),
            specimen(
                "Hover target",
                None,
                skin,
                sample_list(
                    skin,
                    [lrow("row-hover", "Open source")
                        .shown(Shown::Hover)
                        .key("Ctrl O")],
                ),
            ),
            specimen(
                "Focused",
                None,
                skin,
                sample_list(
                    skin,
                    [lrow("row-focus", "Open source")
                        .shown(Shown::Focus)
                        .key("Ctrl O")],
                ),
            ),
            specimen(
                "Cursor",
                Some("Where the keyboard acts."),
                skin,
                sample_list(
                    skin,
                    [lrow("row-cursor", "Toggle file tree")
                        .pickable()
                        .cursor(true)
                        .key("Ctrl+B")],
                ),
            ),
            specimen(
                "Current",
                Some("What the main view shows."),
                skin,
                sample_list(
                    skin,
                    [lrow("row-current", "crates/ui/src/design/controls.rs")
                        .current(true)
                        .tail("+412")],
                ),
            ),
            specimen(
                "Cursor and current",
                Some("The cursor look wins; the row stays Semibold."),
                skin,
                sample_list(
                    skin,
                    [lrow("row-both", "crates/ui/src/design/controls.rs")
                        .current(true)
                        .cursor(true)
                        .tail("+412")],
                ),
            ),
            specimen(
                "In use",
                Some("A check ends the row that is applied. The cursor can be on another row."),
                skin,
                sample_list(
                    skin,
                    [
                        lrow("row-in-use", "Built-in dark")
                            .pickable()
                            .current(true)
                            .checked(true),
                        lrow("row-in-use-cursor", "Built-in light")
                            .pickable()
                            .cursor(true),
                    ],
                ),
            ),
            specimen(
                "Badge",
                Some("A chip that stays whole while the title truncates."),
                skin,
                sample_list(
                    skin,
                    [lrow("row-badge", "Keep public CI on Linux")
                        .detail("owner/repo#442")
                        .badge(chip("row-badge-draft", "Draft", None, skin, on))
                        .tail("2h")],
                ),
            ),
            specimen(
                "Matches",
                None,
                skin,
                sample_list(
                    skin,
                    [
                        lrow("row-match", "Toggle file tree")
                            .pickable()
                            .matches(vec![0..1, 12..16])
                            .key("Ctrl+B"),
                        lrow("row-match-cursor", "Toggle split layout")
                            .pickable()
                            .matches(vec![0..1, 7..12])
                            .cursor(true)
                            .key("Ctrl+\\"),
                    ],
                ),
            ),
            specimen(
                "File icons",
                Some("Always, Selected and Never. Hover over lib.rs in each group."),
                skin,
                div().flex().flex_wrap().gap(SPACE_8).w_full().children(
                    [
                        diffz_core::domain::FileIconColor::Always,
                        diffz_core::domain::FileIconColor::Selected,
                        diffz_core::domain::FileIconColor::Never,
                    ]
                    .map(icons),
                ),
            ),
            specimen(
                "Leading, detail, tail",
                None,
                skin,
                sample_list(
                    skin,
                    [lrow("row-anatomy", "review_panels.rs")
                        .leading(FileIcon::Mask.draw(
                            AppIcon::for_path("review_panels.rs"),
                            skin.ink(Ink::Muted, fill),
                            skin,
                        ))
                        .detail("crates/ui/src · Modified")
                        .tail("+18 −4")],
                ),
            ),
            specimen(
                "Code in the tail",
                None,
                skin,
                sample_list(
                    skin,
                    [lrow("row-code-tail", "Rust")
                        .pickable()
                        .tail("```rust")
                        .tail_mono()],
                ),
            ),
            specimen(
                "Opens a second step",
                None,
                skin,
                sample_list(skin, [lrow("row-opens", "Appearance…").pickable().opens()]),
            ),
            specimen(
                "With an accessory",
                Some("A second tab stop beside the row, never inside it."),
                skin,
                sample_list(
                    skin,
                    [lrow("row-accessory", "Session 7f3a91c")
                        .detail("Started 2 hours ago")
                        .accessory(
                            button("row-accessory-copy", "Copy ID", skin)
                                .style(ButtonStyle::Quiet)
                                .icon(IconName::Copy)
                                .copies("7f3a91c")
                                .on(on),
                        )],
                ),
            ),
            specimen(
                "Code, chips and tooltip",
                Some("A commit: short SHA, subject, trailers and a quiet Open beside it."),
                skin,
                sample_list(
                    skin,
                    [lrow(
                        "row-commit",
                        "Read the trailer before opening the checkpoint",
                    )
                    .code("7da582c")
                    .chips([chip("row-commit-chip", "Entire checkpoint", None, skin, on)])
                    .tooltip("Narrow the file tree to the files this commit touched")
                    .accessory(
                        button("row-commit-open", "Open", skin)
                            .style(ButtonStyle::Quiet)
                            .on(on),
                    )],
                ),
            ),
            specimen(
                "Chip leading",
                Some("An annotation: its severity first, then the title and where it is."),
                skin,
                sample_list(
                    skin,
                    [lrow("row-severity", "Unchecked input reaches the parser")
                        .leading(chip(
                            "row-severity-chip",
                            "Warning",
                            Some(Tone::Warn),
                            skin,
                            on,
                        ))
                        .detail("crates/core/src/patch.rs:218 · Entire")],
                ),
            ),
            specimen(
                "Disabled",
                Some("The reason takes the detail line."),
                skin,
                sample_list(
                    skin,
                    [lrow("row-disabled", "Publish review")
                        .disabled("Sign in to GitHub to publish.")],
                ),
            ),
            specimen(
                "Long text",
                None,
                skin,
                sample_list(
                    skin,
                    [lrow(
                        "row-long",
                        "crates/adapters/src/entire/trail_session_transcript_with_a_long_name.rs",
                    )
                    .detail("A detail line long enough to need an ellipsis at the end of the row")
                    .tail("+1204 −387")],
                ),
            ),
        ];
        let pick = std::rc::Rc::new(Self::act(cx, |g, ix: usize, _, _| g.current = ix));
        let files = [
            "README.md",
            "crates/core/src/palette.rs",
            "crates/ui/src/theme.rs",
            "docs/design.md",
        ];
        let live = specimen(
            "Live",
            Some("Click a row to make it current."),
            skin,
            sample_list(
                skin,
                files.into_iter().enumerate().map(|(ix, path)| {
                    let pick = pick.clone();
                    list_row(SharedString::from(format!("row-live-{ix}")), path, skin)
                        .path()
                        .on(on)
                        .current(ix == self.current)
                        .on_click(move |_, window, cx| pick(ix, window, cx))
                }),
            ),
        );
        let mut list = states;
        list.push(live);
        let rows = self.live_block("list-row", "List row", None, skin, list);

        let flip = Self::act(cx, |g, on: bool, _, _| g.switch_on = on);
        let containers = self.live_block(
            "containers",
            "Section label, section heading, card and row",
            None,
            skin,
            vec![
                specimen(
                    "Section label",
                    None,
                    skin,
                    section_label("label-recent", "Recent", skin, on),
                ),
                specimen(
                    "Section heading",
                    Some("With a count and an action."),
                    skin,
                    div().w(SAMPLE_ROW_WIDTH).max_w_full().child(
                        section_heading("heading-comments", "Comments", skin)
                            .on(on)
                            .count("12")
                            .first()
                            .action(
                                button("heading-action", "Resolve All", skin)
                                    .style(ButtonStyle::Quiet)
                                    .on(on),
                            ),
                    ),
                ),
                specimen(
                    "Card of rows",
                    Some("Raised fill, 1 px line, rows split by inset lines."),
                    skin,
                    div().w(px(520.)).max_w_full().child(
                        card("settings-card", "Launch", skin)
                            .row(
                                row("row-home", "Open Home on launch", skin)
                                    .subtitle(
                                        "Shows the reviews waiting for you when diffz starts.",
                                    )
                                    .control(
                                        toggle(
                                            "row-home-toggle",
                                            "Open Home on launch",
                                            self.switch_on,
                                            skin,
                                        )
                                        .hide_label()
                                        .on(on)
                                        .on_toggle(flip),
                                    ),
                            )
                            .row(
                                row("row-version", "Version", skin).control(
                                    div()
                                        .ty(Role::Body)
                                        .text_color(skin.ink(Ink::Muted, fill))
                                        .child("diffz 0.1.0"),
                                ),
                            )
                            .row(
                                row("row-clear", "Clear recent history", skin)
                                    .subtitle(
                                        "Forgets the list of reviews you opened. Drafts stay.",
                                    )
                                    .control(
                                        button("row-clear-button", "Clear…", skin)
                                            .style(ButtonStyle::Danger)
                                            .on(on),
                                    ),
                            ),
                    ),
                ),
                specimen(
                    "Flat card of rows",
                    Some("No frame of its own, for a surface that already is a card."),
                    skin,
                    div()
                        .w(px(360.))
                        .max_w_full()
                        .p(SPACE_4)
                        .rounded(RADIUS_LG)
                        .border_1()
                        .border_color(skin.border)
                        .bg(skin.ground(Ground::Raised))
                        .child(div().px(SPACE_4).child(section_label(
                            "flat-label",
                            "Sidebar",
                            skin,
                            on,
                        )))
                        .child(
                            card("flat-card", "Sidebar", skin)
                                .flat()
                                .row(
                                    row("flat-saved", "Saved repos", skin)
                                        .subtitle("Repos you keep on Home")
                                        .control(chip(
                                            "flat-saved-chip",
                                            "On",
                                            Some(Tone::Ok),
                                            skin,
                                            on,
                                        )),
                                )
                                .row(
                                    row("flat-starred", "Starred repos", skin)
                                        .subtitle("From gh; hide if you star a lot")
                                        .control(chip("flat-starred-chip", "Off", None, skin, on)),
                                ),
                        ),
                ),
                specimen(
                    "Card of list rows",
                    Some("How a panel lists things: a heading, a note above the rows, one card of list rows with the state mark first and a Quiet action last, then an empty sentence on the heading's edge."),
                    skin,
                    div()
                        .w(px(280.))
                        .max_w_full()
                        .flex()
                        .flex_col()
                        .gap(SPACE_8)
                        .p(SPACE_12)
                        .bg(skin.ground(Ground::Surface))
                        .child(
                            section_heading("list-card-heading", "Checks", skin)
                                .first()
                                .count("2/2 completed"),
                        )
                        .child(note(
                            "list-card-note",
                            "Saved with this review. Reload it from the provider for current status.",
                            skin,
                            Ground::Surface,
                        ))
                        .child(card("list-card", "Checks", skin).rows([
                            list_row("list-card-build", "build", skin)
                                .on(Ground::Raised)
                                .leading(status_mark(
                                    "list-card-build-mark",
                                    Status::Done,
                                    skin,
                                    Ground::Raised,
                                ))
                                .detail("success")
                                .accessory(
                                    button("list-card-build-open", "Details", skin)
                                        .style(ButtonStyle::Quiet)
                                        .on(Ground::Raised),
                                ),
                            list_row("list-card-lint", "lint", skin)
                                .on(Ground::Raised)
                                .leading(status_mark(
                                    "list-card-lint-mark",
                                    Status::Failed,
                                    skin,
                                    Ground::Raised,
                                ))
                                .detail("failure"),
                        ]))
                        .child(panel_empty(
                            "list-card-empty",
                            "No annotations for this review.",
                            skin,
                            Ground::Surface,
                        )),
                ),
            ],
        );
        use diffz_core::{
            domain::{Side, Snapshot},
            patch::parse_patch,
            registry::Registry,
        };
        use std::sync::Arc;
        let patch = parse_patch(b"diff --git a/options.rs b/options.rs\n--- a/options.rs\n+++ b/options.rs\n@@ -9,3 +9,3 @@\n fn limit() -> usize {\n-\tlet max = 8;\n+\tlet max = 16;\n     max\n", Default::default()).unwrap();
        let snapshot = Arc::new(Snapshot::new("Options".into(), patch, None, vec![]));
        let registry = Arc::new(Registry::builtin());
        let sample = |id, side, line| {
            div().w(SAMPLE_ROW_WIDTH).max_w_full().child(excerpt(
                id,
                Some(Excerpt::new(
                    &self.excerpts,
                    &snapshot,
                    &registry,
                    &snapshot.patch.files[0].id,
                    side,
                    line,
                    line,
                )),
                skin,
            ))
        };
        let excerpts = block(
            "excerpts",
            "Code excerpt",
            None,
            skin,
            vec![
                specimen(
                    "Before",
                    Some("Removed line and context."),
                    skin,
                    sample("old-code", Side::Left, 10),
                ),
                specimen(
                    "After",
                    Some("Added line and context."),
                    skin,
                    sample("new-code", Side::Right, 10),
                ),
                specimen(
                    "Outside the hunk",
                    None,
                    skin,
                    sample("missing-code", Side::Right, 20),
                ),
            ],
        );
        let reader = Suggestions::new(&self.excerpts, &registry, skin);
        let change = |id: &'static str, start, end, replacement: &'static str| {
            let source = Excerpt::new(
                &self.excerpts,
                &snapshot,
                &registry,
                &snapshot.patch.files[0].id,
                Side::Right,
                start,
                end,
            );
            div()
                .w(SAMPLE_ROW_WIDTH)
                .max_w_full()
                .children(reader.change(id, Some(source), "options.rs", replacement.into()))
        };
        let suggestions = block(
            "suggestions",
            "Suggested changes",
            None,
            skin,
            vec![
                specimen(
                    "Single line",
                    None,
                    skin,
                    change("single", 10, 10, "\tlet max = 32;\n"),
                ),
                specimen(
                    "Multiple lines",
                    None,
                    skin,
                    change(
                        "multiple",
                        10,
                        11,
                        "\tlet max = 32;\n\tmax.min(available())\n",
                    ),
                ),
                specimen("Deletion", None, skin, change("deletion", 10, 10, "")),
                specimen(
                    "Outside the hunk",
                    None,
                    skin,
                    change("outside", 20, 20, "\treturn None;\n"),
                ),
            ],
        );
        vec![
            marker::sample(skin),
            rows,
            containers,
            excerpts,
            suggestions,
        ]
    }

    fn lenses_page(&self) -> Vec<Div> {
        let skin = self.skin();
        let on = Ground::Raised;
        let fill = skin.ground(on);
        let muted = skin.ink(Ink::Muted, fill);
        let lrow = |id: &'static str, title: &'static str| {
            list_row(id, title, skin).on(on).on_click(|_, _, _| {})
        };
        let overview = self.live_block(
            "lens-overview",
            "Lens overview",
            None,
            skin,
            vec![
                specimen(
                    "Rest",
                    Some(
                        "The overview and Manage Lenses entries have no detail. Each lens row carries its summary.",
                    ),
                    skin,
                    sample_list(
                        skin,
                        [
                            lrow("lens-nav-overview", "Review overview"),
                            lrow("lens-nav-permissions", "Permissions")
                                .lens_summary("1 line widens what an agent or workflow may do"),
                            lrow("lens-nav-noise", "Noise").lens_summary("2 folded"),
                            lrow("lens-nav-settings", "Manage Lenses"),
                        ],
                    ),
                ),
                specimen(
                    "Hover target",
                    Some("Hover is a separate fill from the current tint."),
                    skin,
                    sample_list(
                        skin,
                        [lrow("lens-nav-hover", "Moved code")
                            .lens_summary("3 moved lines")
                            .shown(Shown::Hover)],
                    ),
                ),
                specimen(
                    "Current and cursor",
                    Some("The cursor look wins across the row; the row keeps Semibold."),
                    skin,
                    sample_list(
                        skin,
                        [lrow("lens-nav-current-cursor", "Dependencies")
                            .lens_summary("2 added, 1 changed, 0 removed")
                            .current(true)
                            .cursor(true)],
                    ),
                ),
                specimen(
                    "Zero change",
                    Some("A completed comparison with no findings stays available and says so."),
                    skin,
                    sample_list(
                        skin,
                        [lrow("lens-nav-zero", "Permissions")
                            .lens_summary("No line widens what an agent or workflow may do")],
                    ),
                ),
                specimen(
                    "Incomplete or failed",
                    Some(
                        "An unavailable comparison says what it could not read. A failed lens stays local and never reads as zero changes.",
                    ),
                    skin,
                    sample_list(
                        skin,
                        [
                            lrow("lens-nav-incomplete", "Dependencies")
                                .lens_summary("Cargo.lock: Both revisions are needed."),
                            lrow("lens-nav-failed", "Public API")
                                .lens_summary("src/lib.rs: The file is binary."),
                        ],
                    ),
                ),
            ],
        );
        let manage = self.live_block(
            "lens-manage",
            "Manage Lenses",
            None,
            skin,
            vec![
                specimen(
                    "Rows",
                    Some("An enabled lens ends in a check and says On. A disabled lens says Off."),
                    skin,
                    sample_list(
                        skin,
                        [
                            lrow("lens-settings-permissions", "Permissions")
                                .wrapped_detail(
                                    "Only changed lines are checked. Repository settings may restrict access.",
                                )
                                .checked(true)
                                .tail("On"),
                            lrow("lens-settings-noise", "Noise")
                                .wrapped_detail(
                                    "Generated files, lockfiles and whitespace changes. Text rules can miss meaningful spacing.",
                                )
                                .checked(false)
                                .tail("Off"),
                        ],
                    ),
                ),
                specimen(
                    "Limit caption",
                    Some("The panel's caption says where the setting applies."),
                    skin,
                    div()
                        .id("lens-limit-caption")
                        .test_support()
                        .child(note(
                            "lens-limit-caption-note",
                            "Changes apply across reviews.",
                            skin,
                            on,
                        )),
                ),
            ],
        );
        let permissions = block(
            "lens-permissions",
            "Permissions",
            None,
            skin,
            vec![specimen(
                "Before and Requested",
                Some(
                    "Resource, side and state name the change. The arrow is the shared icon, centred between the pair.",
                ),
                skin,
                div()
                    .w(SAMPLE_ROW_WIDTH)
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(SPACE_8)
                    .child(
                        div()
                            .ty(Role::Heading)
                            .text_color(skin.ink(Ink::Text, fill))
                            .child("contents · New · Changed"),
                    )
                    .child(
                        div()
                            .id("lens-permissions-pair")
                            .test_support()
                            .flex()
                            .items_center()
                            .gap(SPACE_8)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .bg(skin.removed)
                                    .p(SPACE_8)
                                    .rounded(RADIUS_MD)
                                    .ty(Role::Body)
                                    .text_color(skin.ink(Ink::Text, skin.removed))
                                    .child("Before    read"),
                            )
                            .child(arrow(muted).flex_shrink_0().test_alt_text("→"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .bg(skin.added)
                                    .p(SPACE_8)
                                    .rounded(RADIUS_MD)
                                    .ty(Role::Body)
                                    .text_color(skin.ink(Ink::Text, skin.added))
                                    .child("Requested    write"),
                            ),
                    ),
            )],
        );
        let unavailable = self.live_block(
            "lens-unavailable",
            "Unavailable comparison",
            None,
            skin,
            vec![
                specimen(
                    "Unavailable",
                    Some("The diff still shows the patch. Explain why the lens cannot compare it and offer the patch view."),
                    skin,
                    div()
                        .w(SAMPLE_ROW_WIDTH)
                        .max_w_full()
                        .flex()
                        .flex_col()
                        .gap(SPACE_8)
                        .child(sample_list(
                            skin,
                            [lrow("lens-result-unavailable", "Cargo.lock")
                                .detail("Cargo.lock: Both revisions are needed.")
                                .path()],
                        ))
                        .child(div().flex().gap_2().child(
                            button("lens-view-patch", "View Patch", skin).on(on),
                        )),
                ),
                specimen(
                    "Incomplete input",
                    Some("A file one lens could not read leaves the other lens results and the patch available."),
                    skin,
                    div().w(SAMPLE_ROW_WIDTH).max_w_full().child(
                        notice(
                            "lens-incomplete-notice",
                            NoticeTone::Neutral,
                            "Cargo.lock is binary, so changed version lines are the only evidence shown.",
                            skin,
                        )
                        .title("Dependencies incomplete")
                        .on(on)
                        .action(button("lens-view-patch-incomplete", "View Patch", skin).on(on)),
                    ),
                ),
            ],
        );
        let signature =
            "pub fn open_with_options(path: &Path, options: OpenOptions) -> Result<File, Error>";
        let api = self.live_block(
            "lens-api",
            "Public API",
            None,
            skin,
            vec![specimen(
                "Added function",
                Some("At the narrowest panel width the full signature wraps and Comment uses an icon."),
                skin,
                div()
                    .w_full()
                    .max_w(px(280.))
                    .flex()
                    .flex_col()
                    .gap(SPACE_8)
                    .bg(skin.surface)
                    .px(SPACE_16)
                    .py(SPACE_8)
                    .rounded(RADIUS_MD)
                    .child(signature_card(
                        "lens-signature",
                        format!("New signature: {signature}"),
                        vec![(signature.into(), true)],
                        skin.added,
                        skin,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(SPACE_4)
                            .ty(Role::Caption)
                            .child(step_button("lens-prev", false, "Previous result", skin))
                            .child(step_button("lens-next", true, "Next result", skin))
                            .child("New 1500")
                            .child(lens_comment_button(280., skin))
                            .child(
                                button("lens-open", "Open File", skin).style(ButtonStyle::Quiet),
                            ),
                    ),
            )],
        );
        vec![overview, manage, permissions, unavailable, api]
    }

    fn reveal_sample(&self, anchor: &AnchorSlot, cx: &mut Context<Self>) {
        let Some(sample) = anchor.bounds() else {
            return;
        };
        let viewport = self.scroll.bounds();
        let dy = if sample.bottom() > viewport.bottom() {
            viewport.bottom() - sample.bottom() - SPACE_8
        } else if sample.top() < viewport.top() {
            viewport.top() - sample.top() + SPACE_8
        } else {
            return;
        };
        self.scroll
            .set_offset(self.scroll.offset() + point(px(0.), dy));
        cx.notify();
    }

    fn splitter_sample(&self, skin: Skin, cx: &mut Context<Self>) -> Div {
        struct SampleResize;
        let resize = |g: &mut Gallery, width: Pixels, cx: &mut Context<Gallery>| {
            let min = SAMPLE_ROW_WIDTH / 4.;
            g.panel_width = width.clamp(min, SAMPLE_ROW_WIDTH - min);
            cx.notify();
        };
        let width = self.panel_width;
        div()
            .relative()
            .w(SAMPLE_ROW_WIDTH)
            .max_w_full()
            .h(BAR_HEIGHT)
            .bg(skin.base)
            .child(self.splitter_anchor.probe())
            .on_drag_move(
                cx.listener(move |g, event: &DragMoveEvent<SampleResize>, _, cx| {
                    resize(g, event.event.position.x - event.bounds.left(), cx);
                }),
            )
            .child(
                div()
                    .w(width)
                    .h_full()
                    .bg(skin.surface)
                    .border_r_1()
                    .border_color(skin.border),
            )
            .child(
                panel_splitter(
                    "bar-splitter",
                    "Sample panel width",
                    &self.splitter_focus,
                    skin,
                    true,
                )
                .absolute()
                .top_0()
                .debug_selector(|| "sample-divider".into())
                .left(width - SPACE_6 / 2.)
                .on_drag(SampleResize, |_, _, _, cx| cx.new(|_| Empty))
                .on_key_down(cx.listener(move |g, event: &KeyDownEvent, _, cx| {
                    if let Some(step) = splitter_step(&event.keystroke.key) {
                        resize(g, g.panel_width + step, cx);
                        cx.stop_propagation();
                    }
                })),
            )
    }

    fn frames(&mut self, form_anchor: &AnchorSlot, cx: &mut Context<Self>) -> Vec<Div> {
        let skin = self.skin();
        let on = Ground::Raised;
        let open_title = Self::act(cx, |g, _: (), window, cx| {
            g.open_menu(MenuAt::Title, window, cx)
        });
        let ink = skin.ink(Ink::Text, skin.ground(on));
        let bar = || div().flex().items_center().gap(SPACE_8).h(BAR_HEIGHT);
        let review_bars = div()
            .flex()
            .flex_col()
            .w(SAMPLE_ROW_WIDTH)
            .max_w_full()
            .child(
                bar()
                    .child(
                        button("bar-review", "Review", skin)
                            .on(on)
                            .tooltip("Review summary and local drafts")
                            .tooltip_below_next_bar(),
                    )
                    .child(
                        review_title(
                            "bar-range",
                            ReviewTitle::Text("projects/example/reader · main…HEAD"),
                            ink,
                        )
                        .flex_1(),
                    ),
            )
            .child(
                bar()
                    .child(
                        button("bar-find", "Find", skin)
                            .on(on)
                            .tooltip("Find in diff · Ctrl+F"),
                    )
                    .child(
                        div()
                            .ty(Role::Body)
                            .mono()
                            .text_color(ink)
                            .child("src/main.rs"),
                    ),
            );
        let cells = [1, 2, 3].map(|ix| {
            let (label, count) = PANEL_KINDS[ix];
            let pick = Self::act(cx, move |g, (), window, cx| {
                g.panel_kind = ix;
                g.title_button.focus(window, cx);
            });
            summary_cell(
                ("gallery-summary", ix),
                label,
                count.unwrap(),
                skin,
                on,
                move |_, window, cx| pick((), window, cx),
            )
        });
        let reset = Self::act(cx, |g, (), window, cx| {
            g.panel_kind = 0;
            g.title_button.focus(window, cx);
        });
        let headers = self.live_block(
            "panel-header",
            "Panel header",
            None,
            skin,
            vec![
                specimen(
                    "Title",
                    None,
                    skin,
                    div().w(px(360.)).child(
                        panel_header("header-title", "Review preview", skin)
                            .on(on)
                            .on_close(|_, _| {}),
                    ),
                ),
                specimen(
                    "Title selector",
                    Some(
                        "The title names the kind on show and opens a menu of the others, so it fits any panel width. With an action and Close.",
                    ),
                    skin,
                    div().w(px(440.)).max_w_full().child(
                        panel_header("header-selector", PANEL_KINDS[self.panel_kind].0, skin)
                            .on(on)
                            .selector(
                                title_selector("header-kind", PANEL_KINDS[self.panel_kind].0, skin)
                                    .on(on)
                                    .open(self.menu == Some(MenuAt::Title))
                                    .anchor(&self.title_anchor)
                                    .focus_handle(&self.title_button)
                                    .on_click(move |_, window, cx| open_title((), window, cx)),
                            )
                            .action(
                                icon_button("header-refresh", IconName::RotateCw, "Refresh", skin)
                                    .style(ButtonStyle::Quiet)
                                    .on(on),
                            )
                            .on_close(|_, _| {}),
                    ),
                ),
                specimen(
                    "Panel summary",
                    Some(
                        "Choose a count to change the title above. The Quiet action lines up with the text.",
                    ),
                    skin,
                    div()
                        .w(px(280.))
                        .p(SPACE_12)
                        .flex()
                        .flex_col()
                        .gap(SPACE_8)
                        .child(panel_summary(
                            "Local review",
                            "This review covers 4 files.",
                            cells,
                            &self.scroll,
                            skin,
                            on,
                        ))
                        .child(description_title(
                            "greeting · main…shorter-greeting",
                            Some("f07109fd1b3c → 1d968710fb72"),
                            skin,
                            on,
                        ))
                        .child(
                            div().flex().child(
                                button("gallery-show-description", "Show Description", skin)
                                    .quiet_at_text_edge()
                                    .on(on)
                                    .on_click(move |_, window, cx| reset((), window, cx)),
                            ),
                        ),
                ),
                specimen(
                    "Setting shortcuts",
                    Some("Appearance keeps the saved values above the scrolling choices."),
                    skin,
                    div().flex().gap(SPACE_8).w_full().children(
                        [("File icons", "Selected"), ("Motion", "Snappy"), ("Themes", "Built-in dark")]
                            .map(|(label, value)| summary_cell(label, label, value, skin, on, |_, _, _| {})),
                    ),
                ),
                specimen(
                    "Hosted title",
                    Some("The title wraps around the arrow and keeps the review number."),
                    skin,
                    div().id("hosted-title").w(px(280.)).p(SPACE_12).child(description_title(
                        "Move local caches → shared storage with automatic retries · team/repo !7",
                        None,
                        skin,
                        on,
                    )),
                ),
                specimen(
                    "Path title",
                    Some("A path cut from the left, then what it points at."),
                    skin,
                    div().w(px(440.)).max_w_full().child(
                        panel_header("header-path", "Line comment", skin)
                            .on(on)
                            .selector(path_heading(
                                "crates/ui/src/review_panels/thread.rs",
                                "Right · line 164",
                                28,
                                skin,
                                on,
                            ))
                            .on_close(|_, _| {}),
                    ),
                ),
                specimen(
                    "Review bars",
                    Some("Hover Review. Its tooltip clears Find and the file name below."),
                    skin,
                    review_bars,
                ),
                specimen(
                    "Narrow range",
                    Some("Both ends keep the part that distinguishes them."),
                    skin,
                    review_title(
                        "narrow-range",
                        ReviewTitle::Range {
                            prefix: "",
                            from: "releases/stable/old",
                            to: "releases/stable/new",
                        },
                        ink,
                    )
                    .w(LABEL_WIDTH),
                ),
                specimen(
                    "Panel divider",
                    Some("Drag or use Left and Right."),
                    skin,
                    self.splitter_sample(skin, cx),
                ),
            ],
        );

        let open_picker = Self::act(cx, |g, _: (), window, cx| {
            g.open_modal(Modal::Picker, window, cx)
        });
        let open_sheet = Self::act(cx, |g, _: (), window, cx| {
            g.open_modal(Modal::Sheet, window, cx)
        });
        let open_menu = Self::act(cx, |g, _: (), window, cx| {
            g.open_menu(MenuAt::Inline, window, cx)
        });
        let overlays = self.live_block(
            "overlay",
            "Overlay and menu",
            None,
            skin,
            vec![
                specimen(
                    "Modal",
                    Some("Keeps Tab inside, closes on Esc, gives focus back."),
                    skin,
                    wrap([
                        button("open-picker", "Open Picker", skin)
                            .on(on)
                            .on_click(move |_, window, cx| open_picker((), window, cx))
                            .into_any_element(),
                        button("open-sheet", "Open Sheet", skin)
                            .on(on)
                            .on_click(move |_, window, cx| open_sheet((), window, cx))
                            .into_any_element(),
                    ]),
                ),
                specimen(
                    "Floating form",
                    Some("Follows its row and docks at the bottom when the row scrolls away."),
                    skin,
                    div()
                        .relative()
                        .child(
                            button("open-floating", "Open Form…", skin)
                                .on(on)
                                .focus_handle(&self.form_button)
                                .on_click(cx.listener(|g, _, window, cx| {
                                    g.floating = true;
                                    g.modal_focus.focus(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(form_anchor.probe()),
                ),
                specimen(
                    "Anchored menu",
                    Some(
                        "Up and Down move between rows. Closes on Esc, a click outside or when its anchor goes.",
                    ),
                    skin,
                    div()
                        .relative()
                        .child(
                            button("open-menu", "More", skin)
                                .icon(IconName::ChevronDown)
                                .focus_handle(&self.inline_button)
                                .on(on)
                                .on_click(move |_, window, cx| open_menu((), window, cx)),
                        )
                        .child(self.inline_anchor.probe()),
                ),
            ],
        );

        let notices = self.live_block(
            "notices",
            "Notice and empty",
            None,
            skin,
            vec![
                specimen(
                    "Tones",
                    None,
                    skin,
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(SPACE_8)
                        .child(notice("notice-neutral", NoticeTone::Neutral, "This review was opened from a patch file.", skin).on(on))
                        .child(notice("notice-accent", NoticeTone::Accent, "A newer revision is available.", skin)
                            .on(on)
                            .action(button("notice-reload", "Reload", skin).style(ButtonStyle::Accent).on(on)))
                        .child(div().w(px(300.)).child(notice("notice-narrow", NoticeTone::Accent, "A newer revision is available.", skin)
                            .on(on)
                            .action(button("notice-narrow-reload", "Reload Review", skin).style(ButtonStyle::Accent).on(on))))
                        .child(notice("notice-ok", NoticeTone::Ok, "All 14 checks passed.", skin).on(on))
                        .child(notice("notice-warn", NoticeTone::Warning, "3 files are too large to show.", skin)
                            .title("Some files are hidden")
                            .on(on))
                        .child(notice("notice-danger", NoticeTone::Danger, "gh could not reach GitHub. Check your connection, then press Refresh.", skin).on(on)),
                ),
                specimen(
                    "Floating status",
                    Some("A passing message over the diff. It never moves the layout."),
                    skin,
                    floating_status("floating-status", "Keep pulling for the next file", skin),
                ),
                specimen(
                    "Note",
                    Some("A grey fact that says what the content below it is."),
                    skin,
                    note(
                        "note-captured",
                        "Saved with this review. Reload it from the provider for current status.",
                        skin,
                        on,
                    ),
                ),
                specimen(
                    "Empty",
                    Some("One sentence where rows would be."),
                    skin,
                    empty("empty-comments", "No comments yet. Select lines and press C to start one.", skin, on),
                ),
                specimen(
                    "Loading",
                    Some("A Caption beside the working mark."),
                    skin,
                    loading("loading-inbox", "Syncing inbox…", skin, on),
                ),
            ],
        );
        let tooltips = self.live_block(
            "tooltip",
            "Tooltip",
            None,
            skin,
            vec![
                specimen(
                    "Words and key",
                    Some(
                        "Caption on the raised ground, with the overlay's border and shadow. The key is muted.",
                    ),
                    skin,
                    tooltip_card("tooltip-key", "Toggle file tree · Ctrl+B", skin),
                ),
                specimen(
                    "Words only",
                    None,
                    skin,
                    tooltip_card("tooltip-words", "Return to active review", skin),
                ),
                specimen(
                    "Full label",
                    None,
                    skin,
                    label_tooltip_card(
                        "tooltip-label",
                        &"release-engineering-and-continuous-integration-maintainers-team".into(),
                        skin,
                    ),
                ),
                specimen(
                    "Arrow",
                    Some("An arrow in a name is drawn as the icon."),
                    skin,
                    tooltip_card("tooltip-arrow", "docs/old.md → docs/new.md", skin),
                ),
                specimen(
                    "On a control",
                    Some(
                        "Rest the pointer on a button. The tooltip opens under it, so it clears the next button in the same bar.",
                    ),
                    skin,
                    wrap([
                        button("tooltip-find", "Find", skin)
                            .style(ButtonStyle::Quiet)
                            .tooltip("Find in diff · Ctrl+F")
                            .on(on),
                        button("tooltip-wrap", "Wrap", skin)
                            .style(ButtonStyle::Quiet)
                            .tooltip("Toggle soft wrap · Alt+Z")
                            .on(on),
                        button("tooltip-split", "Split", skin)
                            .style(ButtonStyle::Quiet)
                            .tooltip("Toggle split view · Ctrl+Alt+S")
                            .on(on),
                    ]),
                ),
            ],
        );
        let pick = Self::act(cx, |g, index: usize, _, cx| {
            if g.page != Page::Frames || g.overlay_open() {
                return;
            }
            g.reveal_sample(&g.motion_anchor, cx);
            g.motion_index = index;
            motion::choose(motion::CHOICES[index].0, cx);
        });
        let sample = specimen(
            "Pace and activity",
            Some("Change the pace, then open a menu or dialog. Reduced motion takes priority."),
            skin,
            wrap([
                div()
                    .relative()
                    .child(
                        segmented("motion", "Motion", skin)
                            .on(on)
                            .segments(motion::CHOICES.map(|(_, name)| Segment::new(name)))
                            .chosen(self.motion_index)
                            .focus_handle(&self.motion_focus)
                            .on_pick(pick),
                    )
                    .child(self.motion_anchor.probe()),
                div().child(loading(
                    ("motion-pass", self.motion_index),
                    "Reading checks…",
                    skin,
                    on,
                )),
            ]),
        );
        vec![
            block("motion-sample", "Motion", None, skin, vec![sample]),
            headers,
            overlays,
            notices,
            tooltips,
        ]
    }

    fn type_page(&mut self, _cx: &mut Context<Self>) -> Vec<Div> {
        let skin = self.skin();
        let fill = skin.ground(Ground::Raised);
        let roles = block(
            "roles",
            "Type roles",
            Some(format!("{} roles", Role::ALL.len())),
            skin,
            Role::ALL
                .into_iter()
                .map(|role| {
                    let weight = match role.weight() {
                        FontWeight::SEMIBOLD => "Semibold",
                        FontWeight::MEDIUM => "Medium",
                        _ => "Regular",
                    };
                    let note = format!("{} / {} {weight}", role.size(), role.line_height());
                    specimen(
                        format!("{role:?}"),
                        Some(&note),
                        skin,
                        div()
                            .ty(role)
                            .text_color(skin.ink(Ink::Text, fill))
                            .child("Decide whether this change should land"),
                    )
                })
                .chain([specimen(
                    "Inks",
                    Some("Text, Muted, Faint"),
                    skin,
                    wrap(Ink::ALL.map(|ink| {
                        div()
                            .ty(Role::Body)
                            .text_color(skin.ink(ink, fill))
                            .child(format!("{ink:?}"))
                    })),
                )])
                .collect(),
        );

        let text_system = _cx.text_system().clone();
        let interface = ui_font();
        let mut families = vec![interface];
        families.extend(SPECIMEN_FAMILIES.into_iter().filter(|f| *f != interface));
        let column = |family: &'static str, sample: &'static str| {
            div()
                .max_w_full()
                .flex()
                .flex_col()
                .gap(SPACE_2)
                .children(SPECIMEN_WEIGHTS.map(|(name, weight)| {
                    div()
                        .font_family(family)
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .font_weight(weight)
                        .text_color(skin.ink(Ink::Text, fill))
                        .child(format!("{name} — {sample}"))
                }))
        };
        let code = code_font();
        let code_report = weight_report(&text_system, code);
        let specimens = families
            .into_iter()
            .map(|family| {
                let report = weight_report(&text_system, family);
                let label = if family == interface {
                    format!("{family} (interface)")
                } else {
                    family.to_string()
                };
                specimen(
                    label,
                    Some(&report),
                    skin,
                    column(family, "The reviewer decides whether a change should land"),
                )
            })
            .chain([specimen(
                format!("{code} (code)"),
                Some(&code_report),
                skin,
                column(code, "src/chrome/files.rs <- a1b2c3d -> HEAD"),
            )])
            .collect();
        let weights = block("weights", "Weight specimen at 13 px", None, skin, specimens);

        let markdown = block(
            "markdown",
            "Rendered Markdown",
            None,
            skin,
            vec![specimen(
                "Style",
                Some("Body 13, h1 16, h2 14, h3 13; headings Semibold."),
                skin,
                div().w_full().child(markdown(
                    "markdown-sample",
                    MARKDOWN_SAMPLE,
                    skin,
                    Ground::Raised,
                )),
            )],
        );
        let arrows = block(
            "arrows",
            "Arrow in text",
            None,
            skin,
            vec![
                specimen(
                    "Title",
                    Some(
                        "Drawn as the icon the keycaps use, since the interface font has no arrow.",
                    ),
                    skin,
                    div()
                        .ty(Role::Title)
                        .text_color(skin.ink(Ink::Text, skin.ground(Ground::Raised)))
                        .child(with_arrows(
                            "Compare main → feature",
                            skin.ink(Ink::Text, skin.ground(Ground::Raised)),
                        )),
                ),
                specimen(
                    "Caption in the code font",
                    None,
                    skin,
                    div()
                        .ty(Role::Caption)
                        .mono()
                        .text_color(skin.ink(Ink::Muted, skin.ground(Ground::Raised)))
                        .child(with_arrows(
                            "e64a54f → e720152",
                            skin.ink(Ink::Muted, skin.ground(Ground::Raised)),
                        )),
                ),
            ],
        );
        vec![roles, weights, arrows, markdown]
    }
}

const MARKDOWN_SAMPLE: &str = "# Shared blocks\n\nThe gallery shows every block in every state. Run `diffz --gallery` to open it.\n\n## Why\n\n- One look per job\n- Contrast solved per fill\n\n### Checks\n\nSee [the design page](https://github.com/zzwong/diffz/blob/main/docs/design.md).\n\n```rust\nlet skin = Skin::new(true);\n```\n";

/// What the text system draws for `family` at the four specimen weights: the family it
/// resolves to, and how many distinct faces the four weights use.
fn weight_report(text_system: &std::sync::Arc<TextSystem>, family: &str) -> String {
    let ids: Vec<FontId> = SPECIMEN_WEIGHTS
        .iter()
        .map(|(_, weight)| {
            let mut request = font(SharedString::from(family.to_string()));
            request.weight = *weight;
            text_system.resolve_font(&request)
        })
        .collect();
    let drawn = text_system
        .get_font_for_id(ids[0])
        .map(|font| font.family.to_string())
        .unwrap_or_else(|| family.to_string());
    let mut distinct = ids.clone();
    distinct.sort_by_key(|id| id.0);
    distinct.dedup();
    let faces = match distinct.len() {
        1 => "one face for all four weights".to_string(),
        n => format!("{n} faces for four weights"),
    };
    // Weights that resolve to the same face as an earlier one, as "Medium looks like Regular".
    let shared = SPECIMEN_WEIGHTS
        .iter()
        .zip(&ids)
        .enumerate()
        .filter_map(|(ix, ((name, _), id))| {
            let first = ids.iter().position(|other| other == id)?;
            (first != ix).then(|| format!("{name} looks like {}", SPECIMEN_WEIGHTS[first].0))
        })
        .collect::<Vec<_>>();
    let mut report = if drawn == family {
        format!("Draws {drawn}: {faces}")
    } else {
        format!("Not found. Draws {drawn}: {faces}")
    };
    if !shared.is_empty() && distinct.len() > 1 {
        report.push_str(&format!(". {}", shared.join(", ")));
    }
    report
}

impl Gallery {
    fn overlay_open(&self) -> bool {
        self.modal.is_some() || self.menu.is_some() || self.floating || self.viewer.is_some()
    }

    fn pick_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        // The picker preserves focus on click. A hidden specimen must not scroll
        // its page back into position when the page mounts again.
        if self.range.focus.is_focused(window)
            || self.motion_focus.is_focused(window)
            || self.splitter_focus.is_focused(window)
            || self
                .animation_focus
                .iter()
                .chain(&self.description_focus)
                .chain([&self.video_focus])
                .chain(
                    self.posters
                        .iter()
                        .flat_map(|(a, _)| [&a.load, &a.open, &a.view]),
                )
                .chain(&self.still_focus)
                .chain(&self.copy_focus)
                .chain(&self.playback_focus)
                .chain([&self.reduced_focus])
                .any(|card| card.is_focused(window))
        {
            self.focus.focus(window, cx);
        }
        self.page = page;
        self.menu = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    fn header(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let skin = self.skin();
        let page = Self::act(cx, |g, ix: usize, window, cx| {
            g.pick_page(Page::ALL[ix], window, cx)
        });
        let dark = Self::act(cx, |g, ix: usize, _, cx| {
            g.dark = ix == 0;
            crate::app::apply_appearance(g.dark, None, None, cx);
        });
        div()
            .id("gallery-header")
            .role(A11yRole::Banner)
            .aria_label("Gallery")
            .h(BAR_HEIGHT + SPACE_12)
            .flex_shrink_0()
            .px(SPACE_20)
            .flex()
            .items_center()
            .gap(SPACE_16)
            .border_b_1()
            .border_color(skin.border)
            .bg(skin.surface)
            .child(
                div()
                    .ty(Role::Title)
                    .text_color(skin.ink(Ink::Text, skin.surface))
                    .child("Gallery"),
            )
            .child(
                segmented("gallery-page", "Page", skin)
                    .segments(Page::ALL.map(|p| Segment::new(p.label())))
                    .chosen(Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0))
                    .on_pick(page),
            )
            .child(div().flex_1())
            .child(
                segmented("gallery-skin", "Skin", skin)
                    .segments([Segment::new("Dark"), Segment::new("Light")])
                    .chosen(if self.dark { 0 } else { 1 })
                    .on_pick(dark),
            )
    }

    fn footer(&self, edge: Option<AnyElement>) -> Stateful<Div> {
        let skin = self.skin();
        div()
            .id("gallery-footer")
            .min_h(BAR_HEIGHT)
            .py(SPACE_4)
            .flex_shrink_0()
            .px(SPACE_20)
            .flex()
            .items_center()
            .gap(SPACE_16)
            .border_t_1()
            .border_color(skin.border)
            .bg(skin.surface)
            .child(
                key_hints(
                    "gallery-keys",
                    &[("Tab", "Next control"), ("←→", "Choose"), ("Esc", "Close")],
                    "Activate",
                    skin,
                    Ground::Surface,
                )
                .test_support(),
            )
            .child(div().flex_1())
            .when_some(self.reason.clone(), |d, reason| {
                d.child(
                    div()
                        .id("gallery-reason")
                        .role(A11yRole::Status)
                        .aria_label(reason.clone())
                        .ty(Role::Caption)
                        .text_color(skin.ink(Ink::Muted, skin.surface))
                        .child(reason),
                )
            })
            .children(edge)
    }

    fn page_matches(&self, cx: &App) -> Vec<(usize, diffz_core::fuzzy::Match)> {
        diffz_core::fuzzy::rank(
            &self.picker_query.read(cx).value(),
            Page::ALL.map(Page::label),
        )
    }

    fn choose_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = None;
        self.focus.focus(window, cx);
        self.pick_page(page, window, cx);
        cx.notify();
    }

    fn modal_overlay(&mut self, modal: Modal, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Raised;
        let close = Self::act(cx, |g, _: (), _, _| g.modal = None);
        let title = match modal {
            Modal::Picker => "Gallery pages",
            Modal::Sheet => "Review preview",
        };
        let overlay = super::modal("gallery-modal", title, modal, skin)
            .focus(&self.modal_focus)
            .return_focus(self.modal_return.clone())
            .on_dismiss(move |window, cx| close((), window, cx));
        match modal {
            Modal::Picker => {
                let hits = self.page_matches(cx);
                let query = div()
                    .child(
                        field("picker-field", "Search pages", &self.picker_query, skin)
                            .icon(IconName::Search)
                            .on(on),
                    )
                    .capture_key_down(cx.listener(|g, event: &KeyDownEvent, window, cx| {
                        let hits = g.page_matches(cx);
                        match event.keystroke.key.as_str() {
                            "up" => g.picker_cursor = g.picker_cursor.saturating_sub(1),
                            "down" => {
                                g.picker_cursor =
                                    (g.picker_cursor + 1).min(hits.len().saturating_sub(1))
                            }
                            "enter" => {
                                if let Some((index, _)) = hits.get(g.picker_cursor) {
                                    g.choose_page(Page::ALL[*index], window, cx);
                                }
                            }
                            _ => return,
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }));
                overlay
                    .child(query)
                    .when(hits.is_empty(), |o| {
                        o.child(empty("no-pages", "No matching pages.", skin, on))
                    })
                    .children(hits.into_iter().enumerate().map(|(i, (index, hit))| {
                        let page = Page::ALL[index];
                        list_row(("picker-page", index), page.label(), skin)
                            .on(on)
                            .pickable()
                            .matches(hit.ranges)
                            .checked(self.page == page)
                            .cursor(self.picker_cursor == i)
                            .arrow_driven()
                            .on_click(cx.listener(move |g, _, w, c| g.choose_page(page, w, c)))
                    }))
                    .footer(key_hints(
                        "picker-keys",
                        &[("↑↓", "Move"), ("Esc", "Close")],
                        "Open page",
                        skin,
                        on,
                    ))
                    .into_any_element()
            }
            Modal::Sheet => overlay
                .child(
                    notice(
                        "sheet-notice",
                        NoticeTone::Accent,
                        "This is a sample review. Nothing will be sent.",
                        skin,
                    )
                    .on(on),
                )
                .child(
                    card("sheet-card", "Review", skin)
                        .row(
                            row("sheet-row-1", "Comments", skin)
                                .subtitle("crates/ui/src/theme.rs, docs/design.md")
                                .control(chip(
                                    "sheet-chip",
                                    "2 drafts",
                                    Some(Tone::Accent),
                                    skin,
                                    on,
                                )),
                        )
                        .row(
                            row("sheet-row-2", "Decision", skin).control(
                                segmented("sheet-decision", "Decision", skin)
                                    .segments([
                                        Segment::new("Comment"),
                                        Segment::new("Approve"),
                                        Segment::new("Request Changes"),
                                    ])
                                    .chosen(self.decision)
                                    .on(on)
                                    .on_pick(Self::act(cx, |g, ix, _, _| g.decision = ix)),
                            ),
                        ),
                )
                .footer(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(SPACE_8)
                        .child(
                            button("sheet-done", "Done", skin)
                                .style(ButtonStyle::Primary)
                                .on(on)
                                .on_click(cx.listener(|g, _, w, c| {
                                    g.modal = None;
                                    if let Some(opener) = g.modal_return.take() {
                                        opener.focus(w, c);
                                    }
                                    c.notify();
                                })),
                        ),
                )
                .into_any_element(),
        }
    }

    fn menu_overlay(&mut self, at: MenuAt, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let close = std::rc::Rc::new(Self::act(cx, |g, _: (), _, _| g.menu = None));
        let (anchor, back) = match at {
            MenuAt::Inline => (&self.inline_anchor, &self.inline_button),
            MenuAt::Edge => (&self.edge_anchor, &self.edge_button),
            MenuAt::Title => (&self.title_anchor, &self.title_button),
        };
        if at == MenuAt::Title {
            let pick = std::rc::Rc::new(Self::act(cx, |g, ix: usize, window, cx| {
                g.panel_kind = ix;
                g.menu = None;
                g.title_button.focus(window, cx);
            }));
            let mut kinds = menu("gallery-title-menu", "Show in this panel", anchor, skin)
                .focus(&self.menu_focus)
                .return_focus(Some(back.clone()))
                .on_dismiss({
                    let close = close.clone();
                    move |window, cx| close((), window, cx)
                });
            for (ix, (label, count)) in PANEL_KINDS.into_iter().enumerate() {
                let pick = pick.clone();
                let mut row = list_row(("title-kind", ix), label, skin)
                    .current(ix == self.panel_kind)
                    .on_click(move |_, window, cx| pick(ix, window, cx));
                if let Some(count) = count {
                    row = row.tail(count.to_string());
                }
                kinds = kinds.child(menu_row(row));
            }
            return kinds.into_any_element();
        }
        let item = |id: &'static str, title: &'static str| {
            let close = close.clone();
            menu_row(list_row(id, title, skin)).on_click(move |_, window, cx| close((), window, cx))
        };
        menu("gallery-menu", "More", anchor, skin)
            .focus(&self.menu_focus)
            .return_focus(Some(back.clone()))
            .on_dismiss({
                let close = close.clone();
                move |window, cx| close((), window, cx)
            })
            .child(item("menu-copy-path", "Copy Path").key("Ctrl Shift C"))
            .child(item("menu-copy-sha", "Copy SHA"))
            .child(item("menu-open", "Open in Browser").opens())
            .child(
                menu_row(list_row("menu-publish", "Publish Review", skin))
                    .disabled("Sign in to GitHub to publish."),
            )
            .into_any_element()
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        motion::covered(self.overlay_open(), cx);
        if self.viewport != window.viewport_size() {
            self.viewport = window.viewport_size();
            // Read both the anchor and scroll bounds after the new layout. A wheel
            // scroll alone must still be able to move the specimen out of view.
            cx.defer_in(window, |g, window, cx| {
                if g.page == Page::Frames && g.motion_focus.is_focused(window) {
                    g.reveal_sample(&g.motion_anchor, cx);
                }
                if g.page == Page::Media {
                    g.reveal_media(window, cx);
                }
            });
        }
        let skin = self.skin();
        let form_anchor = AnchorSlot::new();
        let sections = match self.page {
            Page::Controls => self.controls(cx),
            Page::Rows => self.rows(cx),
            Page::Frames => self.frames(&form_anchor, cx),
            Page::Media => self.media_page(cx),
            Page::Lenses => self.lenses_page(),
            Page::Type => self.type_page(cx),
        };
        let pane = AnchorSlot::new();
        let form = self.floating.then(|| {
            let close = Self::act(cx, |g, _: (), _, _| g.floating = false);
            floating("gallery-form", "Line comment", &pane, &form_anchor, skin)
                .focus(&self.modal_focus)
                .return_focus(Some(self.form_button.clone()))
                .on_dismiss(move |window, cx| close((), window, cx))
                .child(
                    text_area("gallery-comment", "Comment", &self.draft, skin)
                        .flexible()
                        .on(Ground::Raised),
                )
        });
        let modal = self.modal.map(|m| self.modal_overlay(m, cx));
        let menu = self.menu.map(|at| self.menu_overlay(at, cx));
        let viewer = self
            .viewer
            .map(|(pair, side)| self.media_viewer(pair, side, window, cx));
        let open_edge = Self::act(cx, |g, _: (), window, cx| {
            g.open_menu(MenuAt::Edge, window, cx)
        });
        let header = self.header(cx);
        // The window's bottom-right corner, where an anchored menu has to open upward and
        // leftward to stay inside.
        let edge = (self.page == Page::Frames).then(|| {
            div()
                .relative()
                .child(
                    button("open-edge-menu", "Menu at the Edge", skin)
                        .style(ButtonStyle::Quiet)
                        .on(Ground::Surface)
                        .focus_handle(&self.edge_button)
                        .on_click(move |_, window, cx| open_edge((), window, cx)),
                )
                .child(self.edge_anchor.probe())
                .into_any_element()
        });
        div()
            .id("gallery")
            .role(A11yRole::Application)
            .aria_label("diffz gallery")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(skin.surface)
            .font_family(ui_font())
            .text_color(skin.ink(Ink::Text, skin.surface))
            .child(self.smooth_scroll.layer())
            .child(header)
            .child(
                div()
                    .id("gallery-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .w_full()
                            .max_w(PAGE_WIDTH)
                            .mx_auto()
                            .px(SPACE_20)
                            .pb(SPACE_20)
                            .flex()
                            .flex_col()
                            .children(sections),
                    ),
            )
            .child(self.footer(edge))
            .child(pane.probe())
            .children(form)
            .children(menu)
            .children(modal)
            .children(viewer)
    }
}

#[cfg(test)]
use core::prelude::v1::test;

#[cfg(test)]
#[gpui_kit::test]
fn rows_shows_replacements_deletion_and_an_unverified_suggestion(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(gpui_kit::init);
    let (view, visual) = cx.add_window_view(Gallery::new);
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.update(|w, cx| {
        view.update(cx, |g, cx| {
            g.page = Page::Rows;
            cx.notify();
        });
        w.render_frame(cx);
        let mut change = |id: &'static str, removed, added| {
            assert_eq!(w.within(id).try_find("removed").is_some(), removed);
            assert_eq!(w.within(id).try_find("added").is_some(), added);
        };
        change("single", true, true);
        change("multiple", true, true);
        change("deletion", true, false);
        change("outside", false, true);
    });
}

#[cfg(test)]
#[gpui_kit::test]
fn a_hidden_motion_choice_reveals_and_changes_on_the_first_press(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(Gallery::new);
    cx.simulate_resize(size(px(900.), px(620.)));
    cx.update(|w, c| {
        w.activate_window();
        view.update(c, |g, c| {
            g.pick_page(Page::Frames, w, c);
            c.notify();
        });
        w.render_frame(c);
        view.read(c).motion_focus.clone().focus(w, c);
    });
    cx.run_until_parked();
    cx.update(|w, c| {
        view.read(c).scroll.set_offset(point(px(0.), px(-350.)));
        w.render_frame(c);
        w.press("right", c);
        w.render_frame(c);
        let gallery = view.read(c);
        let bounds = gallery.motion_anchor.bounds().unwrap();
        assert_eq!(gallery.scroll.bounds().intersect(&bounds), bounds);
        assert_eq!(gallery.motion_index, 1);
        w.press("right", c);
        assert!(c.reduce_motion());
        w.press("left", c);
        assert!(!c.reduce_motion());
    });
}

#[cfg(test)]
#[gpui_kit::test]
fn gallery_dialogs_follow_their_controls_without_running_review_commands(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(gpui_kit::init);
    let (window, view) = crate::test_support::open_window(cx, WindowOptions::default(), |w, c| {
        c.new(|c| Gallery::new(w, c))
    });
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.update(|w, c| {
        w.activate_window();
        view.update(c, |g, c| {
            g.pick_page(Page::Frames, w, c);
            g.focus.focus(w, c);
            g.open_modal(Modal::Sheet, w, c);
        });
        w.render_frame(c);
        w.click("sheet-done", c);
        assert!(view.read(c).focus.is_focused(w));
        view.update(c, |g, c| g.open_modal(Modal::Picker, w, c));
        w.render_frame(c);
    });
    cx.simulate_keystrokes("down");
    cx.update(|_, c| assert_eq!(view.read(c).picker_cursor, 1));
    cx.simulate_input("lens");
    cx.simulate_keystrokes("enter");
    cx.update(|w, c| {
        let g = view.read(c);
        assert!(g.modal.is_none() && g.focus.is_focused(w));
        assert_eq!(g.page, Page::Lenses);
    });
}

#[cfg(test)]
#[gpui_kit::test]
fn tab_brings_the_next_gallery_specimen_into_view(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(gpui_kit::init);
    let (window, view) = crate::test_support::open_window(cx, WindowOptions::default(), |w, c| {
        c.new(|c| Gallery::new(w, c))
    });
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.simulate_resize(size(px(640.), px(560.)));
    cx.update(|w, c| {
        w.activate_window();
        view.update(c, |g, c| g.pick_page(Page::Frames, w, c));
        w.render_frame(c);
        view.read(c).splitter_focus.clone().focus(w, c);
    });
    for _ in 0..5 {
        cx.simulate_keystrokes("tab");
        if cx.update(|w, c| view.read(c).form_button.is_focused(w)) {
            break;
        }
    }
    cx.update(|w, c| {
        w.render_frame(c);
        let g = view.read(c);
        assert!(g.form_button.is_focused(w));
        let button = w.find("open-floating").bounds();
        assert_eq!(g.scroll.bounds().intersect(&button), button);
        g.scroll.set_offset(Default::default());
        w.render_frame(c);
        w.render_frame(c);
        assert_eq!(view.read(c).scroll.offset().y, px(0.));
    });
}

#[cfg(test)]
#[gpui_kit::test]
fn frames_divider_stays_visible_and_resizes_after_returning(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(gpui_kit::init);
    let (window, view) =
        crate::test_support::open_window(cx, WindowOptions::default(), |window, cx| {
            let view = cx.new(|cx| Gallery::new(window, cx));
            view.read(cx).focus.clone().focus(window, cx);
            view
        });
    let mut cx = VisualTestContext::from_window(window, cx);
    cx.simulate_resize(size(px(780.), px(520.)));
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.press("tab", cx);
        window.press("right", cx);
        window.press("right", cx);
    });
    for visit in 0..2 {
        let mut tabs = 0;
        let viewport = cx.update(|window, cx| {
            assert_eq!(view.read(cx).page, Page::Frames);
            while tabs < 20 {
                tabs += 1;
                window.press("tab", cx);
                if view.read(cx).splitter_focus.is_focused(window) {
                    break;
                }
            }
            window.render_frame(cx);
            let gallery = view.read(cx);
            assert!(gallery.splitter_focus.is_focused(window));
            gallery.scroll.bounds()
        });
        let strip = cx.debug_bounds("sample-divider").unwrap();
        assert!(
            strip.top() >= viewport.top() && strip.bottom() <= viewport.bottom(),
            "{strip:?} in {viewport:?}"
        );
        cx.update(|window, cx| {
            let start = view.read(cx).panel_width;
            window.press("right", cx);
            assert_eq!(view.read(cx).panel_width, start + SPACE_16);
            window.press("left", cx);
            assert_eq!(view.read(cx).panel_width, start);
            if visit == 0 {
                for _ in 0..tabs {
                    window.press("shift-tab", cx);
                }
                window.press("left", cx);
                assert_eq!(view.read(cx).page, Page::Rows);
                window.press("right", cx);
                assert_eq!(view.read(cx).scroll.offset().y, px(0.));
            } else {
                let from = strip.center();
                window.drag(from, from + point(px(90.), px(0.)), cx);
                assert_eq!(view.read(cx).panel_width, start + px(90.));
            }
        });
    }
    let moved = cx.debug_bounds("sample-divider").unwrap();
    cx.update(|window, cx| {
        let from = moved.center();
        window.drag(from, from - point(SAMPLE_ROW_WIDTH, px(0.)), cx);
        assert_eq!(view.read(cx).panel_width, SAMPLE_ROW_WIDTH / 4.);
    });
}

#[cfg(test)]
#[test]
fn panel_kinds_include_lenses_and_evidence_in_context_order() {
    let labels: Vec<&str> = PANEL_KINDS.iter().map(|(label, _)| *label).collect();
    let expected: Vec<&str> = crate::review_panels::kinds_for(false, true)
        .iter()
        .map(|kind| kind.label())
        .collect();
    assert_eq!(labels, expected);
}

#[cfg(test)]
#[gpui_kit::test]
fn narrow_gallery_keeps_the_footer_and_paired_notices_in_bounds(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(gpui_kit::init);
    let (view, visual) = cx.add_window_view(Gallery::new);
    visual.simulate_resize(size(px(640.), px(560.)));
    visual.update(|w, c| {
        view.update(c, |g, c| g.pick_page(Page::Frames, w, c));
        w.render_frame(c);
        let keys = w.find("gallery-keys").bounds();
        assert!(keys.top() >= view.read(c).scroll.bounds().bottom() && keys.bottom() <= px(560.));
        view.update(c, |g, c| g.pick_page(Page::Media, w, c));
    });
    visual.run_until_parked();
    visual.update(|w, c| {
        w.render_frame(c);
        let g = view.read(c);
        let left = g.copy_anchors[0].bounds().unwrap();
        let right = g.copy_anchors[1].bounds().unwrap();
        assert!(right.right() - left.left() >= MEDIA_STACK_BELOW - SPACE_16 * 2.);
        assert!(right.right() < px(640.));
    });
}

#[cfg(test)]
#[gpui_kit::test]
fn lens_gallery_states_render_in_both_skins(cx: &mut TestAppContext) {
    use gpui_kit::test::TestWindowExt;
    cx.update(gpui_kit::init);
    let (view, visual) = cx.add_window_view(Gallery::new);
    visual.simulate_resize(size(px(1040.), px(1800.)));
    for dark in [true, false] {
        visual.update(|w, cx| {
            view.update(cx, |g, cx| {
                g.dark = dark;
                g.page = Page::Lenses;
                cx.notify();
            });
            w.render_frame(cx);
            assert_eq!(view.read(cx).page, Page::Lenses);
            assert_eq!(view.read(cx).dark, dark);
            let signature = w.find("lens-signature").bounds();
            assert!(signature.size.height >= px(2. * Role::Body.line_height()));
            assert_eq!(
                w.find("lens-next").bounds().top(),
                w.find("lens-open").bounds().top()
            );
            for id in [
                "lens-nav-overview",
                "lens-nav-hover",
                "lens-nav-current-cursor",
                "lens-nav-zero",
                "lens-nav-incomplete",
                "lens-nav-failed",
                "lens-settings-permissions",
                "lens-settings-noise",
                "lens-limit-caption",
                "lens-permissions-pair",
                "lens-view-patch",
                "lens-view-patch-incomplete",
                "lens-signature",
                "lens-next",
            ] {
                assert!(
                    w.try_find(id).is_some(),
                    "{id} missing in {} skin",
                    if dark { "dark" } else { "light" }
                );
            }
        });
    }
}
