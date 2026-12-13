use super::*;
use gpui_kit::component::ElementExt;
mod poster;
pub(crate) use poster::*;

/// The action opens the review. Neither the card nor its callback takes a media URL.
pub(crate) fn description_video(
    id: usize,
    name: &str,
    (focus, shown): (&FocusHandle, Shown),
    scroll: &ScrollHandle,
    skin: Skin,
    press: PromptPress,
    open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let prompt = Prompt::new(scroll.clone(), Some(focus), press);
    let on = Ground::Raised;
    let action = button(("video-open", id), "Open in Browser", skin)
        .shown(shown)
        .on(on)
        .style(crate::design::ButtonStyle::Quiet)
        .a11y_label(format!("Open in Browser: pull request for {name}"))
        .control(false)
        .into_enabled()
        .on_click(prompt.click(open));
    let action = prompt
        .guard(action)
        .test_support()
        .track_focus(&focus.clone().tab_stop(true));
    card(("video-card", id), format!("Video: {name}"), skin)
        .frame()
        .w_full()
        .flex_shrink_0()
        .p(SPACE_8)
        .gap(SPACE_4)
        .child(
            div()
                .ty(Ty::Heading)
                .text_color(skin.ink(Ink::Text, skin.ground(on)))
                .truncate()
                .child(name.to_owned()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(SPACE_8)
                .child(chip(("video-chip", id), "Video", None, skin, on).test_support())
                .child(action),
        )
        .on_prepaint(move |bounds, window, cx| prompt.measure_video(bounds, window, cx))
}

pub(crate) enum ImageMat {
    Pending,
    Load(ScrollHandle, PromptPress),
    Failed(String),
    Ready(PicturePreview),
}

pub(crate) struct PicturePreview {
    pub image: Arc<RenderImage>,
    pub facts: ImageFacts,
    pub preview: PreviewSize,
    pub note: PreviewNote,
    pub presentation: Option<Presentation>,
}

impl PicturePreview {
    fn surface(self, skin: Skin) -> ImageSurface {
        image_fill(self.image, self.preview, skin, self.presentation)
    }

    fn label(&self, name: &str) -> String {
        match self.note.chip() {
            Some(detail) => format!("{name}, {detail}"),
            None => name.to_owned(),
        }
    }
}

pub(crate) struct DescriptionImage<'a> {
    pub index: usize,
    pub name: &'a str,
    /// A short occurrence and side label that fits even a tall, narrow mat.
    pub identity: Option<&'a str>,
    pub dimensions: Option<(u32, u32)>,
    pub host: Option<&'a str>,
    pub mat: ImageMat,
    pub focus: Option<&'a FocusHandle>,
    pub shown: Shown,
    pub on: Ground,
}

// A minimum for readable notices and a ceiling for very tall captures. The
// inner frame takes its ratio from the actual width after the outer clamp.
const MIN_WIDTH: Pixels = px(216.);
const MAX_HEIGHT: Pixels = px(440.);

// The adapter supplies an ASCII host of at most 253 characters. Even a
// single DNS label can exceed the mat width, so break without elision.
const HOST_COLUMNS: usize = 18;

fn wrap_host(host: &str) -> String {
    let mut label = String::new();
    for (i, ch) in host.chars().enumerate() {
        if i > 0 && i % HOST_COLUMNS == 0 {
            label.push('\n');
        }
        label.push(ch);
    }
    label
}

struct PromptLayout {
    tip: Rc<crate::design::tooltip::TipBounds>,
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    offset: Point<Pixels>,
    window_size: Size<Pixels>,
}

impl PromptLayout {
    fn visible(&self, scroll: &ScrollHandle, window: &Window) -> bool {
        !self
            .tip
            .get()
            .is_some_and(|tip| tip.intersects(&self.bounds))
            && self.offset == scroll.offset()
            && self.window_size == window.viewport_size()
            && self.bounds.size.width > px(0.)
            && self.bounds.size.height > px(0.)
            && self.clip.intersect(&self.bounds) == self.bounds
    }
}

/// The occurrence outlives each frame's layout. Prepaint must be able to
/// cancel a press even if the same bounds return before GPUI delivers a click.
#[derive(Clone, Default)]
pub(crate) struct PromptPress(Rc<Exposure>);

type VideoGeometry = (Bounds<Pixels>, Bounds<Pixels>, Size<Pixels>, Point<Pixels>);

#[derive(Default)]
struct Exposure {
    pointer: std::cell::Cell<bool>,
    keyboard: std::cell::Cell<bool>,
    video_layout: std::cell::Cell<Option<VideoGeometry>>,
}

impl PromptPress {
    pub fn interrupt(&self) {
        self.0.pointer.set(false);
        self.0.keyboard.set(false);
    }

    pub fn pointer_down(&self) {
        self.0.pointer.set(true);
    }

    pub fn key_down(&self, event: &KeyDownEvent) {
        if activation(event) && !event.is_held {
            self.0.keyboard.set(true);
        }
    }

    pub fn accepts(&self, event: &ClickEvent) -> bool {
        match event {
            ClickEvent::Keyboard(_) => self.0.keyboard.take(),
            _ => self.0.pointer.take(),
        }
    }
}

/// A clipped press reveals the prompt without arming GPUI.
#[derive(Clone)]
pub(super) struct Prompt {
    layout: Rc<std::cell::RefCell<Option<PromptLayout>>>,
    scroll: ScrollHandle,
    focus: Option<FocusHandle>,
    press: PromptPress,
}

impl Prompt {
    pub(super) fn new(
        scroll: ScrollHandle,
        focus: Option<&FocusHandle>,
        press: PromptPress,
    ) -> Self {
        Self {
            layout: Default::default(),
            scroll,
            focus: focus.cloned(),
            press,
        }
    }

    fn measure_video(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let geometry = (
            bounds,
            self.scroll.bounds(),
            window.viewport_size(),
            self.scroll.offset(),
        );
        if self.press.0.video_layout.replace(Some(geometry)) != Some(geometry)
            || !window.is_window_active()
            || !window.is_visible()
        {
            self.press.interrupt();
        }
        self.measure(bounds, window, cx);
    }

    pub(super) fn measure(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let layout = PromptLayout {
            tip: crate::design::tooltip::watch_tip(window, cx),
            bounds,
            clip: window
                .content_mask()
                .bounds
                .intersect(&self.scroll.bounds()),
            offset: self.scroll.offset(),
            window_size: window.viewport_size(),
        };
        if !layout.visible(&self.scroll, window) {
            self.press.interrupt();
        }
        self.layout.replace(Some(layout));
    }

    fn disclosed(&self, window: &mut Window, cx: &mut App) -> bool {
        let measured = self.layout.borrow();
        let Some(layout) = measured.as_ref() else {
            return false;
        };
        if layout.visible(&self.scroll, window) {
            return true;
        }
        if let Some(handle) = &self.focus {
            handle.focus(window, cx);
        }
        let mut target = layout.offset;
        target.y += layout.clip.center().y - layout.bounds.center().y;
        self.scroll.set_offset(target);
        window.refresh();
        false
    }

    pub(super) fn guard(&self, action: Stateful<Div>) -> Stateful<Div> {
        let keyboard = self.clone();
        let pointer = self.clone();
        action
            .capture_key_down(move |event, window, cx| {
                if activation(event) && !window.default_prevented() {
                    if event.is_held || !keyboard.disclosed(window, cx) {
                        window.prevent_default();
                    } else {
                        keyboard.press.key_down(event);
                    }
                }
            })
            .capture_any_mouse_down(move |event, window, cx| {
                if event.button == MouseButton::Left {
                    if pointer.disclosed(window, cx) {
                        pointer.press.pointer_down();
                    } else {
                        cx.stop_propagation();
                    }
                }
            })
    }

    pub(super) fn click(
        &self,
        activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let prompt = self.clone();
        move |event, window, cx| {
            if prompt.disclosed(window, cx) && prompt.press.accepts(event) {
                activate(event, window, cx);
            }
        }
    }
}

fn activation(event: &KeyDownEvent) -> bool {
    !event.keystroke.modifiers.modified()
        && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

impl DescriptionImage<'_> {
    pub fn draw(
        self,
        skin: Skin,
        activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        let mut slot = div().w_full().flex_shrink_0();
        if let Some((w, _)) = self.dimensions {
            slot = slot.max_w(px(w as f32).max(MIN_WIDTH));
        }
        let opens = matches!(self.mat, ImageMat::Ready(..));
        let focus = self
            .focus
            .filter(|_| !matches!(self.mat, ImageMat::Load(..)));
        slot.capture_key_down(|event, window, _| {
            if event.is_held && activation(event) {
                window.prevent_default();
            }
        })
        .child(
            self.frame(skin, activate)
                .test_support()
                .when_some(focus, |d, f| d.track_focus(&f.clone().tab_stop(opens))),
        )
    }

    fn frame(
        self,
        skin: Skin,
        activate: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let i = self.index;
        let name = self.name;
        let base = skin.ground(Ground::Base);
        let with_focus =
            |frame| crate::design::with_ring(frame, focus_ring(skin, self.on), self.shown);
        let caption = |text: String| {
            div()
                .px(SPACE_8)
                .ty(Ty::Caption)
                .whitespace_normal()
                .text_color(skin.ink(Ink::Muted, base))
                .child(text)
        };
        // Expiring permission must not move later pictures into the viewport.
        // Reserve the disclosure in every state; the ratio still uses the live width.
        let lines = self
            .host
            .map_or(0, |host| host.len().div_ceil(HOST_COLUMNS));
        let identity = self.identity.map(|text| {
            caption(text.into())
                .id(("description-identity", i))
                .aria_label(text.to_owned())
                .flex_shrink_0()
                .test_support()
        });
        let mut disclosure = ROW_HEIGHT_TWO_LINE + px(Ty::Caption.line_height() * lines as f32);
        if identity.is_some() && self.host.is_some() {
            disclosure += px(Ty::Caption.line_height()) + SPACE_4;
        }
        let mut frame = card(("description-image", i), name.to_owned(), skin)
            .frame()
            // A ratio transfers the height limits back to width unless both
            // width limits are definite. Pin it to the already constrained slot.
            .w_full()
            .min_w_full()
            .max_w_full()
            .bg(base)
            .items_center()
            .justify_center()
            .gap(SPACE_4)
            .min_h(disclosure.max(ROW_HEIGHT_TWO_LINE * 2.))
            .max_h(MAX_HEIGHT);
        if let Some((w, h)) = self.dimensions {
            frame = frame.aspect_ratio(w as f32 / h as f32);
        }
        match self.mat {
            ImageMat::Pending => with_focus(frame)
                .aria_label(format!("Loading {name}"))
                .children(identity)
                .child(caption("Loading image…".into())),
            ImageMat::Failed(why) => with_focus(frame)
                .aria_label(format!("{name}: {why}"))
                .children(identity)
                .child(caption(why)),
            ImageMat::Load(scroll, press) => {
                let host = self.host.expect("Load requires a disclosed host");
                let label = wrap_host(host);
                let prompt = Prompt::new(scroll, self.focus, press);
                let load = button(("description-load", i), "Load", skin)
                    .shown(self.shown)
                    .style(crate::design::ButtonStyle::Quiet)
                    .on(Ground::Base)
                    .a11y_label(format!("Load {name} from {host}"))
                    .when_some(self.focus, |b, f| b.focus_handle(f))
                    .on_click(prompt.click(activate));
                frame
                    .aria_label(format!("{name} from {host}"))
                    // Require the identity, full host and action to be visible together.
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .flex_shrink_0()
                            .gap(SPACE_4)
                            .children(identity)
                            .child(
                                caption(label)
                                    .whitespace_nowrap()
                                    .id(("description-host", i))
                                    .test_support(),
                            )
                            .child(
                                prompt
                                    .guard(div().id(("description-action", i)))
                                    .test_support()
                                    .child(load),
                            )
                            .on_children_prepainted(move |children, window, cx| {
                                let (action, labels) = children.split_last().unwrap();
                                let mut bounds = action.dilate(SPACE_4);
                                for label in labels {
                                    bounds = bounds.union(label);
                                }
                                prompt.measure(bounds, window, cx);
                            }),
                    )
            }
            ImageMat::Ready(picture) => {
                let detail = picture.note.chip();
                with_focus(frame)
                    .role(Role::Button)
                    .aria_label(format!("Open {}", picture.label(name)))
                    .cursor_pointer()
                    .on_click(activate)
                    .relative()
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .p(SPACE_6)
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(SPACE_4)
                            .children(identity)
                            .child(
                                div()
                                    .w_full()
                                    .flex_1()
                                    .min_h_0()
                                    .child(picture.surface(skin)),
                            )
                            .when_some(detail, |d, text| {
                                d.child(
                                    crate::design::note(
                                        ("description-note", i),
                                        text,
                                        skin,
                                        Ground::Base,
                                    )
                                    .flex_shrink_0()
                                    .test_support(),
                                )
                            }),
                    )
            }
        }
    }
}

/// Evidence compares two independent occurrences. Each keeps its own fit,
/// accessible name and preview caveat, even at the minimum window width.
pub(crate) fn picture_pair_overlay(
    pictures: [(&str, Result<PicturePreview, String>); 2],
    skin: Skin,
) -> Overlay {
    let columns = ["Before", "After"]
        .into_iter()
        .zip(pictures)
        .enumerate()
        .map(|(index, (side, (name, picture)))| {
            let (label, detail, surface) = match picture {
                Ok(picture) => {
                    let facts = picture.facts;
                    (
                        picture.label(&format!(
                            "{side}: {name}, {} by {} pixels",
                            facts.width, facts.height
                        )),
                        picture.label(&format!("{} × {}", facts.width, facts.height)),
                        picture.surface(skin).into_any_element(),
                    )
                }
                Err(message) => (
                    format!("{side}: {name}, {message}"),
                    message,
                    div().into_any_element(),
                ),
            };
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(SPACE_8)
                .child(
                    div()
                        .ty(Ty::Heading)
                        .text_color(skin.ink(Ink::Text, skin.raised))
                        .child(side),
                )
                .child(
                    div()
                        .id(("pair-picture", index))
                        .role(Role::Image)
                        .aria_label(label)
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .p(SPACE_12)
                        .rounded(RADIUS_MD)
                        .bg(skin.base)
                        .border_1()
                        .border_color(skin.border)
                        .child(surface)
                        .test_support(),
                )
                .child(crate::design::note(
                    ("pair-detail", index),
                    detail,
                    skin,
                    Ground::Raised,
                ))
        });
    fill_overlay("picture-pair", "Before and after", skin)
        .child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .gap(SPACE_12)
                .children(columns),
        )
        .footer(crate::design::key_hints_without_enter(
            "picture-keys",
            &[("Esc", "Close")],
            skin,
            Ground::Raised,
        ))
}

/// A standalone picture has no comparison side or side-switching shortcut.
pub(crate) fn picture_overlay(name: &str, picture: PicturePreview, skin: Skin) -> Overlay {
    let facts = picture.facts;
    let detail = picture.note.chip().map(|label| match picture.note {
        PreviewNote::Reduced { .. } => format!("{label} · {} × {}", facts.width, facts.height),
        _ => label.to_owned(),
    });
    let keys = crate::design::key_hints_without_enter(
        "picture-keys",
        &[("Esc", "Close")],
        skin,
        Ground::Raised,
    );
    fill_overlay("picture-viewer", name.to_owned(), skin)
        .child(
            div()
                .id("viewer-image")
                .role(Role::Image)
                .aria_label(picture.label(&format!(
                    "{name}, {} by {} pixels",
                    facts.width, facts.height
                )))
                .flex_1()
                .min_h_0()
                .flex()
                .p(SPACE_12)
                .rounded(RADIUS_MD)
                .bg(skin.ground(Ground::Base))
                .border_1()
                .border_color(skin.border)
                .child(picture.surface(skin))
                .test_support(),
        )
        .footer(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(SPACE_12)
                .when_some(detail, |d, text| {
                    d.child(
                        crate::design::note("picture-detail", text, skin, Ground::Raised)
                            .test_support(),
                    )
                })
                .child(keys),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn disclose_every_character_of_a_maximum_length_host() {
        let host = format!("{}{}", ("w".repeat(63) + ".").repeat(3), "z".repeat(61));
        let label = wrap_host(&host);
        assert_eq!(label.lines().collect::<String>(), host);
        assert!(label.lines().all(|line| line.len() <= 18));
        assert_eq!(label.lines().count(), 15);
    }

    #[gpui_kit::test]
    fn description_opener_is_named_for_assistive_technology(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let focus = cx.focus_handle();
            let texture = Arc::new(RenderImage::new([image::Frame::new(
                image::RgbaImage::new(3, 3),
            )]));
            let image = DescriptionImage {
                index: 2,
                name: "Settings",
                identity: None,
                dimensions: None,
                host: None,
                mat: ImageMat::Ready(PicturePreview {
                    image: texture,
                    facts: ImageFacts {
                        width: 1,
                        height: 1,
                        format: ImageFormat::Png,
                    },
                    preview: PreviewSize {
                        width: 1,
                        height: 1,
                    },
                    note: PreviewNote::None,
                    presentation: None,
                }),
                focus: Some(&focus),
                shown: Shown::Live,
                on: Ground::Surface,
            };
            let frame = image.frame(Skin::new(true), |_, _, _| {});
            assert_eq!(frame.a11y_role(), Some(Role::Button));
            let mut node = accesskit::Node::new(Role::Button);
            frame.write_a11y_info(&mut node);
            assert_eq!(node.label(), Some("Open Settings"));
        });
    }
}
