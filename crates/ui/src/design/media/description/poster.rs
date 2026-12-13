use super::*;
use diffz_core::review_details::description::VideoRoute;

/// The decoder already returns BGRA. Copy each row directly into its final
/// atlas buffer, extending the edges by one texel without a second canvas.
pub(crate) fn video_texture(bgra: &[u8]) -> Option<Arc<RenderImage>> {
    use diffz_core::media::video::{FRAME_BYTES, HEIGHT, WIDTH};
    if bgra.len() != FRAME_BYTES {
        return None;
    }
    let stride = WIDTH * 4;
    let mut out = Vec::with_capacity((WIDTH + 2) * (HEIGHT + 2) * 4);
    for y in 0..HEIGHT + 2 {
        let start = y.saturating_sub(1).min(HEIGHT - 1) * stride;
        let row = &bgra[start..start + stride];
        out.extend_from_slice(&row[..4]);
        out.extend_from_slice(row);
        out.extend_from_slice(&row[stride - 4..]);
    }
    let buffer = image::RgbaImage::from_raw((WIDTH + 2) as u32, (HEIGHT + 2) as u32, out)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

pub(crate) struct PosterActions {
    pub load: FocusHandle,
    pub open: FocusHandle,
    pub view: FocusHandle,
    view_press: PromptPress,
    load_press: PromptPress,
    open_press: PromptPress,
}

impl PosterActions {
    pub fn new(cx: &App) -> Self {
        Self {
            load: cx.focus_handle(),
            open: cx.focus_handle(),
            view: cx.focus_handle(),
            view_press: Default::default(),
            load_press: Default::default(),
            open_press: Default::default(),
        }
    }

    pub fn interrupt(&self) {
        self.load_press.interrupt();
        self.open_press.interrupt();
        self.view_press.interrupt();
    }
}

pub(crate) enum PosterMat {
    Load(VideoRoute),
    Pending,
    Failed(SharedString),
    Ready {
        image: Arc<RenderImage>,
        preview: PreviewSize,
        presentation: Presentation,
        duration: Option<u32>,
    },
}

pub(crate) struct PosterCard<'a> {
    pub offset: usize,
    pub number: usize,
    pub name: &'a str,
    pub actions: &'a PosterActions,
    pub mat: PosterMat,
}

#[derive(Clone, Copy)]
pub(crate) enum PosterAction {
    Load,
    Open,
    View,
}

fn duration_label(ms: u32) -> String {
    let seconds = format!("{}.{:03}", ms / 1000, ms % 1000);
    format!("{} s", seconds.trim_end_matches('0').trim_end_matches('.'))
}

impl PosterCard<'_> {
    pub fn draw(
        self,
        scroll: &ScrollHandle,
        skin: Skin,
        press: impl Fn(&FocusHandle, &mut Window, &mut App) + 'static,
        activate: impl Fn(PosterAction, &ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let id = self.offset;
        let on = Ground::Raised;
        let title = format!("Video {}: {}", self.number, self.name);
        let load = Prompt::new(
            scroll.clone(),
            Some(&self.actions.load),
            self.actions.load_press.clone(),
        );
        let open = Prompt::new(
            scroll.clone(),
            Some(&self.actions.open),
            self.actions.open_press.clone(),
        );
        let press = Rc::new(press);
        let activate = Rc::new(activate);
        let action =
            |which, key: &'static str, label: &'static str, accessible: String, prompt: &Prompt| {
                let press = press.clone();
                let handle = prompt.focus.clone().expect("video action");
                let activate = activate.clone();
                let control = button((key, id), label, skin)
                    .on(on)
                    .style(crate::design::ButtonStyle::Quiet)
                    .a11y_label(accessible)
                    .control(false)
                    .into_enabled()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| press(&handle, w, cx))
                    .on_click(prompt.click(move |event, w, cx| activate(which, event, w, cx)));
                prompt
                    .guard(control)
                    .test_support()
                    .track_focus(&prompt.focus.clone().unwrap().tab_stop(true))
            };
        let mut card = card(("video-card", id), title.clone(), skin)
            .frame()
            .w_full()
            .flex_shrink_0()
            .p(SPACE_8)
            .gap(SPACE_8)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(SPACE_8)
                    .child(
                        chip(
                            ("video-chip", id),
                            format!("Video {}", self.number),
                            None,
                            skin,
                            on,
                        )
                        .test_support(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Ty::Heading)
                            .text_color(skin.ink(Ink::Text, skin.raised))
                            .truncate()
                            .child(self.name.to_owned()),
                    ),
            );
        let mut row = div().flex().items_center().justify_between().gap(SPACE_4);
        let note = |text: String| {
            div()
                .ty(Ty::Caption)
                .whitespace_normal()
                .text_color(skin.ink(Ink::Muted, skin.raised))
                .child(text)
        };
        match self.mat {
            PosterMat::Load(route) => {
                let mut disclosure = format!("Load from {}.", route.host);
                if !route.redirects.is_empty() {
                    disclosure.push_str(&format!(
                        " May redirect to {}.",
                        route.redirects.join(" or ")
                    ));
                }
                // Put each possible destination on its own line. Wrap at a DNS
                // label boundary only when the font needs the extra room.
                let host = |name: &str| {
                    let (first, rest) = name.split_at(name.find('.').map_or(name.len(), |i| i + 1));
                    div()
                        .flex()
                        .flex_wrap()
                        .child(note(first.into()))
                        .child(note(rest.into()))
                };
                let labels = div()
                    .id(("video-host", id))
                    .aria_label(disclosure.clone())
                    .flex()
                    .flex_col();
                card = card.child(
                    if route.redirects.is_empty() {
                        labels
                            .child(note("Load from".into()))
                            .child(host(route.host))
                    } else {
                        labels
                            .child(note(format!("Load from {}.", route.host)))
                            .child(note("May redirect to:".into()))
                            .children(route.redirects.iter().map(|name| host(name)))
                    }
                    .test_support(),
                );
                row = row.child(action(
                    PosterAction::Load,
                    "video-load",
                    "Load",
                    format!("{title}. {disclosure}"),
                    &load,
                ));
            }
            PosterMat::Pending => card = card.child(note("Loading video preview…".into())),
            PosterMat::Failed(why) => {
                card = card.child(
                    note(why.to_string())
                        .id(("video-error", id))
                        .aria_label(why)
                        .test_support(),
                )
            }
            PosterMat::Ready {
                image,
                preview,
                presentation,
                duration,
            } => {
                let mat = div()
                    .id(("video-poster", id))
                    .role(Role::Image)
                    .aria_label(format!("First frame of {title}"))
                    .w_full()
                    .aspect_ratio(16. / 9.)
                    .max_h(ROW_HEIGHT_TWO_LINE * 4.)
                    .flex()
                    .bg(skin.base)
                    .child(image_fill(image, preview, skin, Some(presentation)))
                    .test_support();
                if let Some(ms) = duration {
                    let label = duration_label(ms);
                    let handle = self.actions.view.clone();
                    let press = press.clone();
                    let activate = activate.clone();
                    let down = self.actions.view_press.clone();
                    let keys = down.clone();
                    let click = down.clone();
                    let fill = skin.control(on);
                    card = card.child(
                        div()
                            .id(("video-view", id))
                            .role(Role::Button)
                            .aria_label(format!("Open Video: {title}, {label}"))
                            .cursor_pointer()
                            .w_full()
                            .flex()
                            .flex_col()
                            .flex_shrink_0()
                            .rounded(RADIUS_MD)
                            .bg(fill)
                            .focus_visible(move |s| s.shadow(focus_ring(skin, on)))
                            .child(mat)
                            .child(
                                div()
                                    .h(CONTROL_HEIGHT)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .ty(Ty::Control)
                                    .text_color(skin.ink(Ink::Text, fill))
                                    .child("Open Video"),
                            )
                            .on_mouse_down(MouseButton::Left, move |_, w, c| {
                                down.pointer_down();
                                press(&handle, w, c);
                            })
                            .capture_key_down(move |event, w, _| {
                                if !w.default_prevented() {
                                    keys.key_down(event);
                                }
                            })
                            .on_click(move |event, w, c| {
                                if click.accepts(event) {
                                    activate(PosterAction::View, event, w, c);
                                }
                            })
                            .test_support()
                            .track_focus(&self.actions.view.clone().tab_stop(true)),
                    );
                    row = row.child(
                        note(label.clone())
                            .id(("video-duration", id))
                            .aria_label(label)
                            .test_support(),
                    );
                } else {
                    card = card.child(mat);
                }
            }
        }
        card.child(row.child(div().flex_1()).child(action(
            PosterAction::Open,
            "video-open",
            "Open in Browser",
            format!("Open in Browser: pull request for {title}"),
            &open,
        )))
        .on_prepaint(move |bounds, window, cx| {
            for prompt in [&open, &load] {
                prompt.measure_video(bounds, window, cx);
            }
        })
    }
}
