//! Images as the interface shows them: the card that holds one version of an image, the pair
//! of cards a changed image is compared in, and the surface that paints a decoded image.
//! Textures follow rex-ox's `images.rs` at 62522270: BGRA pixels with a replicated border.
mod description;
mod mat;
pub(crate) use description::*;

use super::controls::{ClickHandler, Shown, focus_ring, tab_stop};
use super::frames::{
    AnchorSlot, NoticeTone, Overlay, fill_overlay, notice, path_heading, path_room,
};
use super::glyphs::with_arrows;
use super::rows::card;
use super::tokens::{Role as Ty, *};
use super::type_style::TypeStyle;
use super::{button, chip};
use crate::theme::{Ground, Ink, Skin, Tone};
use diffz_core::media::{Decoded, ImageFacts, ImageFormat, PreviewSize};
use gpui_kit::component::{ElementExt, Sizable, spinner::Spinner};
use gpui_kit::{RenderImage, Role, prelude::*, *};
pub(crate) use mat::{Swipe, comparison_mat};
use std::{rc::Rc, sync::Arc};

/// Texels of replicated edge pixels around each texture. GPUI draws an image from a tile in a
/// shared atlas and samples it linearly, so a scaled image's outermost pixels would otherwise
/// mix with whatever tile is packed beside it.
pub const TEXTURE_BORDER: u32 = 1;

/// The texture GPUI draws `decoded` from: BGRA, alpha not premultiplied, with a
/// [`TEXTURE_BORDER`] of copied edge pixels. `None` when the buffer does not hold the
/// declared preview pixels. The original file can be much larger.
pub fn texture(decoded: &Decoded) -> Option<Arc<RenderImage>> {
    let (w, h) = (decoded.preview.width, decoded.preview.height);
    if w == 0 || h == 0 || decoded.rgba.len() != w as usize * h as usize * 4 {
        return None;
    }
    let (bw, bh) = (w + 2 * TEXTURE_BORDER, h + 2 * TEXTURE_BORDER);
    let mut out = Vec::with_capacity(bw as usize * bh as usize * 4);
    for y in 0..bh {
        let sy = y.saturating_sub(TEXTURE_BORDER).min(h - 1);
        for x in 0..bw {
            let sx = x.saturating_sub(TEXTURE_BORDER).min(w - 1);
            let at = (sy as usize * w as usize + sx as usize) * 4;
            let [r, g, b, a] = [
                decoded.rgba[at],
                decoded.rgba[at + 1],
                decoded.rgba[at + 2],
                decoded.rgba[at + 3],
            ];
            out.extend_from_slice(&[b, g, r, a]);
        }
    }
    let buffer = image::RgbaImage::from_raw(bw, bh, out)?;
    Some(Arc::new(RenderImage::new([image::Frame::new(buffer)])))
}

/// The bytes a texture of a `width` by `height` image holds, border included.
pub fn texture_bytes(width: u32, height: u32) -> u64 {
    let side = |n: u32| u64::from(n) + 2 * u64::from(TEXTURE_BORDER);
    side(width) * side(height) * 4
}

/// The size an image of `image` pixels is drawn at inside `area`: as large as fits, never
/// larger than the image itself.
pub fn fit(image: Size<f32>, area: Size<f32>) -> Size<f32> {
    if image.width <= 0. || image.height <= 0. || area.width <= 0. || area.height <= 0. {
        return size(0., 0.);
    }
    let scale = (area.width / image.width)
        .min(area.height / image.height)
        .min(1.);
    size(image.width * scale, image.height * scale)
}

/// A failed atlas insertion has no key to retire. Share the failure across
/// surfaces and derived textures rather than retrying on every new image ID.
#[derive(Clone, Default)]
pub(crate) struct Presentation(Rc<std::cell::Cell<bool>>);

impl Presentation {
    pub(crate) fn failed(&self) -> bool {
        self.0.get()
    }
}

#[cfg(test)]
pub(crate) struct RejectPaint(pub std::cell::RefCell<Vec<usize>>);
#[cfg(test)]
impl Global for RejectPaint {}

pub(crate) const DEVICE_NOTICE: &str = "This device couldn’t display the preview.";

pub(crate) fn paint_notice(skin: Skin) -> Div {
    div()
        .w_full()
        .debug_selector(|| "image-paint-notice".into())
        .child(
            notice(
                "image-paint-notice",
                NoticeTone::Neutral,
                DEVICE_NOTICE,
                skin,
            )
            .on(Ground::Base),
        )
}

type PaintResult = Box<dyn FnOnce(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct ImageSurface {
    presentation: Option<Presentation>,
    image: Arc<RenderImage>,
    preview: PreviewSize,
    skin: Skin,
    fill: bool,
    pair: Option<PairFit>,
    on_paint: Option<PaintResult>,
    checker: bool,
}

/// Paint the unpadded image fitted and centred in `bounds`.
fn paint_fitted(surface: ImageSurface, bounds: Bounds<Pixels>, window: &mut Window) -> bool {
    let placement = match surface.pair {
        Some(pair) => placed_bounds(surface.preview, pair.fit(bounds.size), bounds, window),
        None => fitted_bounds(surface.preview, bounds, window),
    };
    let Some((dest, whole)) = placement else {
        return true;
    };
    if surface.checker {
        mat::checker(dest, surface.skin, window);
    }
    paint_texture(surface.image, dest, whole, window)
}

/// The visible destination and the matching rectangle for the padded texture.
fn fitted_bounds(
    PreviewSize { width, height }: PreviewSize,
    bounds: Bounds<Pixels>,
    window: &Window,
) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
    let shown = fit(
        size(width as f32, height as f32),
        size(f32::from(bounds.size.width), f32::from(bounds.size.height)),
    );
    placed_bounds(PreviewSize { width, height }, shown, bounds, window)
}

fn placed_bounds(
    PreviewSize { width, height }: PreviewSize,
    shown: Size<f32>,
    bounds: Bounds<Pixels>,
    window: &Window,
) -> Option<(Bounds<Pixels>, Bounds<Pixels>)> {
    if shown.width <= 0. || shown.height <= 0. {
        return None;
    }
    // GPUI snaps both edges independently. If they coincide, centre one device pixel
    // instead. Scale the hidden border on each axis to keep the same source texels.
    let axis = |center: Pixels, length: f32, texels: u32| {
        let start = center - px(length / 2.);
        let (start, length) = if window.pixel_snap(start) == window.pixel_snap(start + px(length)) {
            let pixel = px(1. / window.scale_factor());
            (window.pixel_snap(center - pixel / 2.), pixel)
        } else {
            (start, px(length))
        };
        (
            start,
            length,
            length * (TEXTURE_BORDER as f32 / texels as f32),
        )
    };
    let center = bounds.center();
    let (x, w, dx) = axis(center.x, shown.width, width);
    let (y, h, dy) = axis(center.y, shown.height, height);
    let dest = Bounds::new(point(x, y), size(w, h));
    let whole = Bounds::new(point(x - dx, y - dy), size(w + dx * 2., h + dy * 2.));
    Some((dest, whole))
}

fn paint_texture(
    image: Arc<RenderImage>,
    dest: Bounds<Pixels>,
    whole: Bounds<Pixels>,
    window: &mut Window,
) -> bool {
    window
        .paint_image(dest, whole, Corners::default(), image, 0, false)
        .is_ok()
}

impl ImageSurface {
    /// Report an actual paint, not layout or an empty canvas, after GPUI finishes drawing.
    pub fn on_paint(mut self, report: impl FnOnce(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_paint = Some(Box::new(report));
        self
    }

    fn render_with(
        mut self,
        window: &mut Window,
        cx: &mut App,
        paint: impl FnOnce(Self, Bounds<Pixels>, &mut Window) -> bool + 'static,
    ) -> Div {
        let presentation = self.presentation.clone().unwrap_or_else(|| {
            window
                .use_keyed_state(("image-paint", self.image.id.0), cx, |_, _| {
                    Presentation::default()
                })
                .read(cx)
                .clone()
        });
        if presentation.failed() {
            return paint_notice(self.skin);
        }
        let PreviewSize { width, height } = self.preview;
        let fill = self.fill;
        let checker = self.checker;
        let surface = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                // The other card or the viewer can paint in this same frame.
                if presentation.failed()
                    || bounds.size.width <= px(0.)
                    || bounds.size.height <= px(0.)
                {
                    return;
                }
                #[cfg(test)]
                let paint = |surface: Self, bounds, window: &mut Window| {
                    if let Some(reject) = cx.try_global::<RejectPaint>() {
                        reject.0.borrow_mut().push(surface.image.id.0);
                        false
                    } else {
                        paint(surface, bounds, window)
                    }
                };
                let report = self.on_paint.take();
                let painted = paint(self, bounds, window);
                if let Some(report) = report {
                    window.defer(cx, move |window, cx| report(painted, window, cx));
                }
                if !painted {
                    presentation.0.set(true);
                    window.defer(cx, |window, _| window.refresh());
                }
            },
        )
        .size_full();
        if fill {
            return div().size_full().child(surface);
        }
        // Only the spacer has an aspect ratio. A minimum on that node would
        // expand its width to thousands of pixels for a single-row image.
        div()
            .relative()
            .w_full()
            .max_w(px(width as f32))
            .min_h(px(1. / window.scale_factor()))
            .when(checker, |d| d.debug_selector(|| "checker-image".into()))
            .child(div().w_full().aspect_ratio(width as f32 / height as f32))
            .child(surface.absolute().inset_0())
    }
}

#[cfg(test)]
pub(crate) struct ViewerAtlas(pub Rc<dyn Fn(&RenderImage) -> bool>);
#[cfg(test)]
impl Global for ViewerAtlas {}

impl RenderOnce for ImageSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        #[cfg(test)]
        if self.fill
            && let Some(atlas) = cx.try_global::<ViewerAtlas>()
        {
            let accepts = atlas.0.clone();
            return self.render_with(window, cx, move |surface, bounds, window| {
                accepts(&surface.image) && paint_fitted(surface, bounds, window)
            });
        }
        self.render_with(window, cx, paint_fitted)
    }
}

/// A decoded image fitted inside the viewer, centred and never enlarged.
pub(crate) fn image_fill(
    image: Arc<RenderImage>,
    preview: PreviewSize,
    skin: Skin,
    presentation: Option<Presentation>,
) -> ImageSurface {
    ImageSurface {
        presentation,
        image,
        preview,
        skin,
        fill: true,
        pair: None,
        on_paint: None,
        checker: false,
    }
}

/// The height a media card holds for an image that has not arrived yet.
pub const MEDIA_PLACEHOLDER_HEIGHT: Pixels = px(160.);
/// A reduced picture fits a single mat so its original dimensions stay in view.
const REDUCED_MAT_HEIGHT: Pixels = px(320.);
/// Below this width the two cards of a compare stack instead of standing side by side.
pub const MEDIA_STACK_BELOW: Pixels = px(520.);

/// Which version of a file a media card shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaSide {
    Before,
    After,
}

impl MediaSide {
    pub fn label(self) -> &'static str {
        match self {
            MediaSide::Before => "Before",
            MediaSide::After => "After",
        }
    }

    /// The diff's own meaning: the old version reads as removed, the new one as added.
    fn tone(self) -> Tone {
        match self {
            MediaSide::Before => Tone::Danger,
            MediaSide::After => Tone::Ok,
        }
    }
}

/// GIF and WebP previews show the first canvas. An APNG can have a separate poster.
pub const FIRST_FRAME: &str = "Animation · first frame only";

#[derive(Clone, Copy)]
pub enum PreviewNote {
    None,
    FirstFrame,
    DefaultImage,
    Animation,
    Reduced { facts: ImageFacts, animated: bool },
}

impl PreviewNote {
    pub fn new(facts: ImageFacts, preview: PreviewSize, animated: bool) -> Self {
        if preview != facts.full_size() {
            Self::Reduced { facts, animated }
        } else if animated && facts.format == ImageFormat::Png {
            Self::DefaultImage
        } else if animated {
            Self::FirstFrame
        } else {
            Self::None
        }
    }

    fn chip(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::FirstFrame => Some(FIRST_FRAME),
            Self::DefaultImage => Some("Animation · default image only"),
            Self::Animation => Some("Animation"),
            Self::Reduced { animated: true, .. } => Some("Reduced · APNG default image"),
            Self::Reduced { .. } => Some("Reduced"),
        }
    }
}

fn viewer_detail(side: MediaSide, note: PreviewNote) -> String {
    let side = side.label();
    let Some(label) = note.chip() else {
        return format!("· {side}");
    };
    if let PreviewNote::Reduced { facts, .. } = note {
        format!("· {side} · {label} · {} × {}", facts.width, facts.height)
    } else {
        format!("· {side} · {label}")
    }
}

/// Keep the full address for assistive technology. Only the path can shrink.
pub fn media_overlay(
    id: &'static str,
    path: &str,
    side: MediaSide,
    note: PreviewNote,
    skin: Skin,
    window: &Window,
) -> Overlay {
    let detail = viewer_detail(side, note);
    let width = window.viewport_size().width - FILL_MARGIN * 2.;
    let room = path_room(width, &detail);
    fill_overlay(id, format!("{path} {detail}"), skin).heading(path_heading(
        path,
        detail,
        room,
        skin,
        Ground::Raised,
    ))
}

/// What a media card holds under its heading.
pub enum MediaBody {
    /// A padded texture and its unpadded pixel dimensions, on a mat.
    Image {
        image: Arc<RenderImage>,
        preview: PreviewSize,
        note: PreviewNote,
    },
    /// The image is being read or decoded. The mat keeps a fixed height until it arrives.
    Loading,
    /// One sentence on why there is no image, and the path to copy when there is something
    /// to do with it elsewhere.
    Notice {
        text: SharedString,
        copy_path: Option<SharedString>,
    },
}

type CopyGuard = Box<dyn Fn(&Window, &App) -> bool>;

/// One version of an image: a heading, the image on a mat in the page's ground colour, and
/// what is known about the file. A card with an image is a tab stop that opens it.
#[derive(IntoElement)]
pub struct MediaCard {
    id: ElementId,
    side: MediaSide,
    skin: Skin,
    body: MediaBody,
    label: SharedString,
    facts: Option<SharedString>,
    kind: Option<SharedString>,
    on_open: Option<ClickHandler>,
    focus: Option<FocusHandle>,
    measure: Option<AnchorSlot>,
    scroll: Option<ScrollHandle>,
    copy_guard: Option<(PromptPress, CopyGuard)>,
    compact: bool,
    pair: Option<PairFit>,
    shown: Shown,
    presentation: Option<Presentation>,
}

pub fn media_card(
    id: impl Into<ElementId>,
    side: MediaSide,
    body: MediaBody,
    skin: Skin,
) -> MediaCard {
    MediaCard {
        id: id.into(),
        side,
        skin,
        body,
        label: side.label().into(),
        facts: None,
        kind: None,
        on_open: None,
        focus: None,
        measure: None,
        scroll: None,
        copy_guard: None,
        compact: false,
        pair: None,
        shown: Shown::Live,
        presentation: None,
    }
}

impl MediaCard {
    pub(crate) fn presentation(mut self, presentation: Presentation) -> Self {
        self.presentation = Some(presentation);
        self
    }

    /// What assistive technology reads for the card, such as
    /// "Before: logo.png, 800 by 600 pixels, 17.4 KB".
    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// The size line under the image, such as "1024 × 768 · 17.4 KB".
    pub fn facts(mut self, facts: impl Into<SharedString>) -> Self {
        self.facts = Some(facts.into());
        self
    }

    /// The file type the bytes turned out to be, drawn as a chip.
    pub fn kind(mut self, kind: impl Into<SharedString>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    /// Runs on a click, Enter or Space. Only a card with an image opens.
    pub fn on_open(mut self, open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(open));
        self
    }

    pub fn focus_handle(mut self, handle: &FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }

    pub fn measured_by(mut self, slot: &AnchorSlot) -> Self {
        self.measure = Some(slot.clone());
        self
    }

    pub(crate) fn in_scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self.measure.get_or_insert_default();
        self
    }

    /// The reader can interrupt a press even while the card is unmounted.
    pub(crate) fn guard_copy(
        mut self,
        press: PromptPress,
        active: impl Fn(&Window, &App) -> bool + 'static,
    ) -> Self {
        self.copy_guard = Some((press, Box::new(active)));
        self
    }

    /// Keep the explanation at full width and stack its action in a narrow card.
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    pub fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }
}

impl RenderOnce for MediaCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let skin = self.skin;
        let on = Ground::Raised;
        let fill = skin.ground(on);
        let opens = matches!(self.body, MediaBody::Image { .. }) && self.on_open.is_some();
        let note = match &self.body {
            MediaBody::Image { note, .. } => note.chip(),
            _ => None,
        };
        let side = self.side;
        let mat = move || {
            div()
                .debug_selector(|| format!("media-mat-{}", side.label().to_lowercase()))
                .overflow_hidden()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .p(SPACE_12)
                .rounded(RADIUS_MD)
                .bg(skin.ground(Ground::Base))
                .border_1()
                .border_color(skin.border)
        };
        let mut copy_prompt = None;
        let body = match self.body {
            MediaBody::Image {
                image,
                preview,
                note,
            } => {
                let fitted = self.pair.is_some() || matches!(note, PreviewNote::Reduced { .. });
                mat()
                    .when(fitted, |m| m.h(REDUCED_MAT_HEIGHT))
                    .child(ImageSurface {
                        presentation: self.presentation,
                        image,
                        preview,
                        skin,
                        fill: fitted,
                        pair: self.pair,
                        on_paint: None,
                        checker: !matches!(note, PreviewNote::FirstFrame | PreviewNote::Animation),
                    })
                    .into_any_element()
            }
            MediaBody::Loading => mat()
                .h(if self.compact {
                    MEDIA_PLACEHOLDER_HEIGHT / 2.
                } else {
                    MEDIA_PLACEHOLDER_HEIGHT
                })
                .child(
                    Spinner::new()
                        .with_size(ICON_SIZE)
                        .color(skin.ink(Ink::Muted, skin.ground(Ground::Base))),
                )
                .into_any_element(),
            MediaBody::Notice { text, copy_path } => {
                let id = Arc::new(self.id.clone());
                let explanation = notice(
                    ElementId::NamedChild(id.clone(), "notice".into()),
                    NoticeTone::Neutral,
                    text.clone(),
                    skin,
                )
                .on(on);
                let copy = copy_path.map(|path| {
                    let copy = button(
                        ElementId::NamedChild(id.clone(), "copy-path".into()),
                        "Copy Path",
                        skin,
                    )
                    .on(on)
                    .a11y_label(format!("Copy Path for {}: {path}", side.label()))
                    .when_some(self.focus.as_ref(), |b, focus| b.focus_handle(focus));
                    let Some(scroll) = self.scroll.as_ref() else {
                        return copy.copies(path).into_any_element();
                    };
                    // Gate the write itself, not just the confirmation. The notice
                    // and button must stay in view from press through release.
                    let (press, active) = self.copy_guard.unwrap_or_else(|| {
                        let press = window.use_keyed_state(
                            ElementId::NamedChild(id.clone(), "copy-press".into()),
                            cx,
                            |_, _| PromptPress::default(),
                        );
                        (press.read(cx).clone(), Box::new(|_, _| true))
                    });
                    let state = window.use_keyed_state(
                        ElementId::NamedChild(id, "copy-state".into()),
                        cx,
                        |_, _| super::controls::CopyFeedback::default(),
                    );
                    let prompt =
                        description::Prompt::new(scroll.clone(), self.focus.as_ref(), press);
                    let control = copy.control(state.read(cx).showing()).into_enabled();
                    let action =
                        prompt
                            .guard(control)
                            .on_click(prompt.click(move |_, window, cx| {
                                if !active(window, cx) {
                                    return;
                                }
                                cx.write_to_clipboard(ClipboardItem::new_string(path.to_string()));
                                state.update(cx, |feedback, cx| feedback.copied(cx));
                            }));
                    let target = AnchorSlot::new();
                    let action = action.relative().child(target.probe());
                    copy_prompt = Some((prompt, target));
                    action.test_support().into_any_element()
                });
                match copy {
                    Some(copy) if self.compact => div()
                        .flex()
                        .flex_col()
                        .gap(SPACE_8)
                        .child(
                            // The side heading already identifies this notice. Give
                            // the icon's column to the explanation at this width.
                            explanation
                                .frame()
                                .debug_selector(|| {
                                    format!("media-notice-{}", side.label().to_lowercase())
                                })
                                .px(SPACE_8)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .ty(Ty::Body)
                                        .text_color(skin.ink(Ink::Text, explanation.fill()))
                                        .child(text),
                                ),
                        )
                        .child(
                            div()
                                .debug_selector(|| {
                                    format!("media-copy-{}", side.label().to_lowercase())
                                })
                                .flex()
                                .child(copy),
                        )
                        .into_any_element(),
                    Some(copy) => explanation.action(copy).into_any_element(),
                    None => explanation.into_any_element(),
                }
            }
        };
        let facts = (self.facts.is_some() || self.kind.is_some()).then(|| {
            div()
                .flex()
                .items_center()
                .gap(SPACE_8)
                .debug_selector(|| format!("media-facts-{}", side.label().to_lowercase()))
                .when(self.compact, |d| d.flex_wrap())
                .when_some(self.facts.clone(), |d, facts| {
                    d.child(
                        div()
                            .min_w_0()
                            .ty(Ty::Caption)
                            .text_color(skin.ink(Ink::Muted, fill))
                            .when(!self.compact, |d| {
                                d.overflow_hidden().text_ellipsis().whitespace_nowrap()
                            })
                            .child(facts),
                    )
                })
                .when_some(self.kind.clone(), |d, kind| {
                    d.child(chip(
                        ElementId::NamedChild(Arc::new(self.id.clone()), "kind".into()),
                        kind,
                        None,
                        skin,
                        on,
                    ))
                })
        });
        let mut frame = card(self.id.clone(), self.label.clone(), skin)
            .frame()
            .debug_selector(|| format!("media-card-{}", side.label().to_lowercase()))
            .role(if opens { Role::Image } else { Role::Group })
            .aria_label(self.label.clone())
            .w_full()
            .min_w_0()
            .p(if self.compact && !opens {
                SPACE_8
            } else {
                SPACE_12
            })
            .gap(SPACE_8)
            .child(
                div()
                    .ty(Ty::Heading)
                    .text_color(skin.tone_ink(self.side.tone(), fill))
                    .child(self.side.label())
                    .when_some(note, |d, label| {
                        let note = chip(
                            ElementId::NamedChild(Arc::new(self.id.clone()), "preview-note".into()),
                            label,
                            None,
                            skin,
                            on,
                        )
                        .when(self.compact, |note| {
                            // Stretch the text across the chip so it wraps at the card edge.
                            note.flex_col()
                                .items_stretch()
                                .justify_center()
                                .max_w_full()
                                .h_auto()
                                .min_h(KEYCAP_HEIGHT)
                                .whitespace_normal()
                        });
                        d.flex()
                            .flex_wrap()
                            .items_center()
                            .gap(SPACE_8)
                            .child(note.test_support())
                    }),
            )
            .child(body)
            .children(facts)
            .when_some(copy_prompt, |frame, (prompt, target)| {
                frame.on_prepaint(move |bounds, window, cx| {
                    // A fixed-width button can overflow its card. Include the
                    // border and focus ring outside the probe's padding box.
                    let visible = target
                        .bounds()
                        .map(|button| bounds.union(&button.dilate(SPACE_4)));
                    prompt.measure(visible.unwrap_or_default(), window, cx);
                })
            })
            .when_some(self.measure.as_ref(), |frame, slot| {
                frame.relative().child(slot.probe())
            });
        if let (true, Some(open)) = (opens, self.on_open.clone()) {
            let ring = focus_ring(skin, Ground::Base);
            let tip = super::watch_tip(window, cx);
            let target = self.scroll.zip(self.measure);
            let visible = move |window: &Window| {
                let Some((scroll, slot)) = &target else {
                    return true;
                };
                let Some(card) = slot.bounds() else {
                    return false;
                };
                let pane = scroll.bounds();
                // A tall image cannot fit. Require its heading and as much of
                // the card as a normal focus reveal can bring into view.
                let height = card.size.height.min(pane.size.height - SPACE_8 * 2.);
                if height > px(0.)
                    && card.top() >= pane.top()
                    && card.top() + height <= pane.bottom()
                    && card.left() >= pane.left()
                    && card.right() <= pane.right()
                {
                    return !tip.get().is_some_and(|t| t.intersects(&card));
                }
                reveal_media_bounds(scroll, card.dilate(SPACE_8), window);
                false
            };
            let pressed = visible.clone();
            frame = tab_stop(frame, self.focus.as_ref())
                .cursor_pointer()
                // GPUI arms the click on key down and fires it on release. A
                // repeat after a reveal or viewer dismissal must not rearm it.
                .capture_key_down(move |event, window, _| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space")
                        && !event.keystroke.modifiers.modified()
                        && (event.is_held || !pressed(window))
                    {
                        window.prevent_default();
                    }
                })
                .on_click(move |event, window, cx| {
                    if !matches!(event, ClickEvent::Keyboard(_)) || visible(window) {
                        open(event, window, cx);
                    }
                });
            frame = if self.shown == Shown::Focus {
                frame.shadow(ring)
            } else {
                frame.focus_visible(move |s| s.shadow(ring))
            };
        }
        #[cfg(test)]
        if opens && self.focus.as_ref().is_some_and(|f| f.is_focused(window)) {
            // The test platform builds no accessibility tree. Inspect the actual
            // mounted focus target, not a separate model of its description.
            let mut node = accesskit::Node::new(frame.a11y_role().unwrap());
            frame.write_a11y_info(&mut node);
            assert_eq!(node.role(), Role::Image);
            assert_eq!(node.label(), Some(self.label.as_ref()));
            assert!(node.supports_action(accesskit::Action::Focus));
            assert!(node.supports_action(accesskit::Action::Click));
        }
        frame
            .test_support()
            .when_some(self.focus.filter(|_| opens), |frame, handle| {
                frame.track_focus(&handle.tab_stop(true))
            })
    }
}

/// Prefer the heading when the whole card cannot fit in the viewport.
pub(crate) fn reveal_media_bounds(scroll: &ScrollHandle, card: Bounds<Pixels>, window: &Window) {
    let viewport = scroll.bounds();
    let dy = if card.top() < viewport.top() || card.size.height > viewport.size.height {
        viewport.top() - card.top()
    } else if card.bottom() > viewport.bottom() {
        viewport.bottom() - card.bottom()
    } else {
        return;
    };
    scroll.set_offset(scroll.offset() + point(px(0.), dy));
    // The measured bounds still use the old offset until the next frame.
    window.on_next_frame(|window, _| window.refresh());
}

/// Both slots have the same inner area, even when stacked. Scale original
/// pixels together; rounding the sampled PNG to whole texels must not change
/// its proportions. Neither texture can supply more than its unpadded size.
#[derive(Clone, Copy)]
struct PairFit {
    source: Size<f32>,
    extent: Size<f32>,
    ceiling: f32,
}

impl PairFit {
    fn image(body: &MediaBody) -> Option<(Size<f32>, f32)> {
        let MediaBody::Image { preview, note, .. } = body else {
            return None;
        };
        let source = match note {
            PreviewNote::Reduced { facts, .. } => facts.full_size(),
            _ => *preview,
        };
        let source = size(source.width as f32, source.height as f32);
        let ceiling =
            (preview.width as f32 / source.width).min(preview.height as f32 / source.height);
        Some((source, ceiling))
    }

    fn fit(self, area: Size<Pixels>) -> Size<f32> {
        let scale = self
            .ceiling
            .min(f32::from(area.width) / self.extent.width)
            .min(f32::from(area.height) / self.extent.height);
        size(self.source.width * scale, self.source.height * scale)
    }
}

/// An inline Copy Path leaves too little room for a long refusal in a
/// column narrower than the reader's 320 px minimum. Keep the whole card
/// visible at minimum window height, even with Find open.
pub(crate) fn compact_pair_notices(pair_width: Pixels) -> bool {
    let column = (pair_width - SPACE_16) / 2.;
    column < px(320.)
}

/// The two cards of a changed image, side by side, or one above the other when `stacked`.
pub fn media_pair(mut before: MediaCard, mut after: MediaCard, stacked: bool) -> Div {
    if let (Some((a, ca)), Some((b, cb))) =
        (PairFit::image(&before.body), PairFit::image(&after.body))
        && ca.min(cb) < 1.
    {
        let pair = |source| PairFit {
            source,
            extent: size(a.width.max(b.width), a.height.max(b.height)),
            ceiling: ca.min(cb),
        };
        before.pair = Some(pair(a));
        after.pair = Some(pair(b));
    }
    // Each card sits in a slot that takes half the row, or the whole width when stacked, so
    // the card itself never grows along the column.
    let slot = |card| {
        div()
            .min_w_0()
            .map(|d| if stacked { d.w_full() } else { d.flex_1() })
            .child(card)
    };
    div()
        .w_full()
        .flex()
        .when(stacked, |d| d.flex_col())
        .items_start()
        .gap(SPACE_16)
        .child(slot(before.into_any_element()))
        .child(slot(after.into_any_element()))
}

/// A line of fact above a compare, such as how the dimensions changed, on `ground`. The line
/// keeps its height without text, so the cards below do not move when the text arrives.
pub fn media_note(text: Option<impl Into<SharedString>>, skin: Skin, ground: Ground) -> Div {
    let ink = skin.ink(Ink::Muted, skin.ground(ground));
    div()
        .h(px(Ty::Caption.line_height()))
        .ty(Ty::Caption)
        .text_color(ink)
        .children(text.map(|text| with_arrows(&text.into(), ink)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn viewer_reserves_the_side_and_first_frame_note_before_cutting_the_path() {
        let width = px(900.) - FILL_MARGIN * 2.;
        let detail = viewer_detail(MediaSide::After, PreviewNote::FirstFrame);
        assert_eq!(detail, "· After · Animation · first frame only");
        let room = path_room(width, &detail);
        let path = format!("{}recording.gif", "shots/".repeat(35));
        let visible = super::super::cut_left(&path, room);
        assert!(visible.starts_with('…') && visible.ends_with("recording.gif"));
        let other = viewer_detail(MediaSide::Before, PreviewNote::None);
        assert_eq!(other, "· Before");
        assert!(room < path_room(width, &other));
    }

    #[test]
    fn apng_notes_name_the_default_image_even_when_reduced() {
        let facts = ImageFacts {
            format: ImageFormat::Png,
            width: 600,
            height: 10000,
        };
        let full = PreviewNote::new(facts, facts.full_size(), true);
        assert_eq!(full.chip(), Some("Animation · default image only"));
        let preview = PreviewSize {
            width: 246,
            height: 4096,
        };
        let reduced = PreviewNote::new(facts, preview, true);
        assert_eq!(reduced.chip(), Some("Reduced · APNG default image"));
        assert_eq!(
            viewer_detail(MediaSide::Before, reduced),
            "· Before · Reduced · APNG default image · 600 × 10000"
        );
    }

    #[test]
    fn an_image_is_fitted_and_never_enlarged() {
        assert_eq!(fit(size(800., 600.), size(400., 1000.)), size(400., 300.));
        assert_eq!(fit(size(800., 600.), size(2000., 300.)), size(400., 300.));
        assert_eq!(fit(size(100., 50.), size(2000., 2000.)), size(100., 50.));
        assert_eq!(fit(size(100., 50.), size(0., 2000.)), size(0., 0.));
    }

    #[test]
    fn mixed_fits_use_original_pixels_and_the_lower_texture_ceiling() {
        let pair = PairFit {
            source: size(1200., 8000.),
            extent: size(1200., 8400.),
            ceiling: 585. / 1200.,
        };
        let other = PairFit {
            source: pair.extent,
            ..pair
        };
        let mat = size(px(254.), px(294.));
        assert_eq!(pair.fit(mat), size(42., 280.));
        assert_eq!(other.fit(mat), size(42., 294.));
        let wide = size(px(5000.), px(5000.));
        assert_eq!(pair.fit(wide), size(585., 3900.));
        assert_eq!(other.fit(wide), size(585., 4095.));
        assert_eq!(pair.fit(size(px(30.), px(294.))), size(30., 200.));
    }

    #[gpui_kit::test]
    fn thin_previews_keep_a_device_pixel_and_clip_the_border(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        cx.simulate_scale_factor_change(1.);
        cx.update(|window, _| {
            assert_eq!(window.scale_factor(), 1.);
            for (width, height) in [(1, 4096), (4096, 1)] {
                for extent in [294., 295.] {
                    let area = Bounds::new(point(px(20.), px(40.)), size(px(extent), px(extent)));
                    let (dest, whole) =
                        fitted_bounds(PreviewSize { width, height }, area, window).unwrap();
                    let snapped = Bounds::from_corners(
                        window.pixel_snap_point(dest.origin),
                        window.pixel_snap_point(dest.bottom_right()),
                    );
                    let expected = if width == 1 {
                        size(px(1.), px(extent))
                    } else {
                        size(px(extent), px(1.))
                    };
                    assert_eq!(snapped.size, expected);
                    assert_eq!(snapped.intersect(&area), snapped);
                    assert!((snapped.center().x - area.center().x).abs() <= px(0.5));
                    assert!((snapped.center().y - area.center().y).abs() <= px(0.5));
                    assert_eq!(
                        whole.size.width,
                        dest.size.width * ((width + 2) as f32 / width as f32)
                    );
                    assert_eq!(
                        whole.size.height,
                        dest.size.height * ((height + 2) as f32 / height as f32)
                    );
                }
            }
        });
    }

    #[test]
    fn a_texture_is_bgra_with_its_edges_copied_outward() {
        let decoded = Decoded {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width: 2,
                height: 1,
            },
            preview: PreviewSize {
                width: 2,
                height: 1,
            },
            animated: false,
            rgba: vec![1, 2, 3, 4, 5, 6, 7, 8],
        };
        let image = texture(&decoded).expect("a texture");
        let size = image.size(0);
        assert_eq!((size.width.0, size.height.0), (4, 3));
        let bytes = image.as_bytes(0).unwrap();
        // Row 1 is the image row: left border, the two pixels, right border.
        assert_eq!(
            &bytes[16..32],
            &[3, 2, 1, 4, 3, 2, 1, 4, 7, 6, 5, 8, 7, 6, 5, 8]
        );
        assert_eq!(bytes.len() as u64, texture_bytes(2, 1));
    }

    #[gpui_kit::test]
    fn a_single_row_stays_inside_the_mat_after_layout(cx: &mut TestAppContext) {
        struct Row(Arc<RenderImage>);
        impl Render for Row {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let surface = ImageSurface {
                    presentation: None,
                    image: self.0.clone(),
                    preview: PreviewSize {
                        width: 8190,
                        height: 1,
                    },
                    skin: Skin::new(true),
                    on_paint: None,
                    checker: true,
                    pair: None,
                    fill: false,
                };
                div().w(px(316.)).child(surface.render_with(
                    window,
                    cx,
                    |surface, bounds, window| {
                        assert_eq!(bounds.size.width, px(316.));
                        assert!(bounds.size.height * window.scale_factor() >= px(1.));
                        paint_fitted(surface, bounds, window)
                    },
                ))
            }
        }
        let image = texture(&Decoded {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width: 8190,
                height: 1,
            },
            preview: PreviewSize {
                width: 8190,
                height: 1,
            },
            rgba: vec![255; 8190 * 4],
            animated: false,
        })
        .unwrap();
        let (_, cx) = cx.add_window_view(|_, _| Row(image.clone()));
        for scale in [1., 1.25, 2.] {
            cx.simulate_scale_factor_change(scale);
            cx.update(|w, c| {
                w.draw(c).clear(c);
                assert!(w.has_image_atlas_entry(&image));
            });
        }
    }

    #[gpui_kit::test]
    fn a_padded_texture_that_does_not_fit_the_atlas_shows_a_notice(cx: &mut TestAppContext) {
        struct LimitedAtlas(Arc<RenderImage>);
        impl Render for LimitedAtlas {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                ImageSurface {
                    presentation: None,
                    image: self.0.clone(),
                    preview: PreviewSize {
                        width: self.0.size(0).width.0 as u32 - 2 * TEXTURE_BORDER,
                        height: 128,
                    },
                    skin: Skin::new(true),
                    fill: false,
                    pair: None,
                    on_paint: None,
                    checker: false,
                }
                .render_with(window, cx, |surface, bounds, window| {
                    surface.image.size(0).width.0 <= 8192 && paint_fitted(surface, bounds, window)
                })
            }
        }
        let picture = |width| {
            texture(&Decoded {
                facts: ImageFacts {
                    format: ImageFormat::Gif,
                    width,
                    height: 128,
                },
                preview: PreviewSize { width, height: 128 },
                animated: false,
                rgba: vec![0; width as usize * 128 * 4],
            })
            .unwrap()
        };
        let image = picture(8192);
        assert_eq!(image.size(0).width.0, 8194);
        let (view, cx) = cx.add_window_view(|_, _| LimitedAtlas(image));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(cx.debug_bounds("image-paint-notice").unwrap().size.height > px(0.));
        let smaller = picture(8190);
        assert_eq!(smaller.size(0).width.0, 8192);
        view.update(cx, |view, cx| {
            view.0 = smaller.clone();
            cx.notify();
        });
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            assert!(window.has_image_atlas_entry(&smaller));
        });
        assert!(cx.debug_bounds("image-paint-notice").is_none());
    }

    #[test]
    fn a_buffer_shorter_than_its_facts_makes_no_texture() {
        let decoded = Decoded {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width: 2,
                height: 2,
            },
            preview: PreviewSize {
                width: 2,
                height: 2,
            },
            animated: false,
            rgba: vec![0; 8],
        };
        assert!(texture(&decoded).is_none());
    }
}
