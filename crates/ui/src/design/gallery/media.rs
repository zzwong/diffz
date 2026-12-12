//! The media page: the card that holds one version of an image in each of its states, the
//! pair a changed image is compared in, and the viewer. The pictures are bundled with the
//! crate and decoded once when the gallery opens.
use super::*;
use diffz_core::{media, provider::Cancellation};
use std::sync::Arc;

const BEFORE: &[u8] = include_bytes!("../../../gallery/before.png");
const AFTER: &[u8] = include_bytes!("../../../gallery/after.jpg");
const PATH: &str = "docs/screens/settings.png";

/// A bundled picture, decoded.
#[derive(Clone)]
pub(super) struct Picture {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    bytes: usize,
    animated: bool,
}

impl Picture {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let decoded =
            media::decode(bytes, &media::Budget::default(), &Cancellation::default()).ok()?;
        Some(Self {
            image: texture(&decoded)?,
            width: decoded.facts.width,
            height: decoded.facts.height,
            bytes: bytes.len(),
            animated: decoded.animated,
        })
    }

    fn body(&self) -> MediaBody {
        MediaBody::Image {
            image: self.image.clone(),
            width: self.width,
            height: self.height,
            animated: self.animated,
        }
    }

    fn facts(&self) -> String {
        format!(
            "{} × {} · {:.1} KB",
            self.width,
            self.height,
            self.bytes as f64 / 1024.
        )
    }
}

pub(super) fn pictures() -> Option<[Picture; 4]> {
    Some([
        Picture::decode(BEFORE)?,
        Picture::decode(AFTER)?,
        Picture::decode(include_bytes!("../../../gallery/dusk.gif"))?,
        Picture::decode(include_bytes!("../../../gallery/night.webp"))?,
    ])
}

/// The page ground the compare sits on in a review, so the cards read as they do there.
fn pane(skin: Skin, width: Pixels, content: impl IntoElement) -> Div {
    div()
        .w(width)
        .max_w_full()
        .p(SPACE_16)
        .flex()
        .flex_col()
        .gap(SPACE_12)
        .rounded(RADIUS_LG)
        .bg(skin.ground(Ground::Base))
        .child(content)
}

const PANE_WIDTH: Pixels = px(800.);

impl Gallery {
    pub(super) fn media_page(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let skin = self.skin();
        let Some([before, after, gif, webp]) = self.pictures.clone() else {
            return vec![block(
                "media",
                "Media card",
                None,
                skin,
                vec![specimen(
                    "Unavailable",
                    Some("The bundled pictures did not decode."),
                    skin,
                    div(),
                )],
            )];
        };
        let image = |id: &'static str, side: MediaSide, picture: &Picture, kind: &'static str| {
            media_card(id, side, picture.body(), skin)
                .a11y_label(format!(
                    "{}: {PATH}, {} by {} pixels",
                    side.label(),
                    picture.width,
                    picture.height
                ))
                .facts(picture.facts())
                .kind(kind)
        };
        let open = std::rc::Rc::new(Self::act(cx, |g, side: MediaSide, window, cx| {
            g.viewer_return = window.focused(cx);
            g.viewer = Some(side);
            g.viewer_focus.focus(window, cx);
        }));
        let opens = |card: MediaCard, side: MediaSide| {
            let open = open.clone();
            card.on_open(move |_, window, cx| open(side, window, cx))
        };
        let notice_card = |id: &'static str, side: MediaSide, text: &'static str, copy: bool| {
            media_card(
                id,
                side,
                MediaBody::Notice {
                    text: text.into(),
                    copy_path: copy.then(|| PATH.into()),
                },
                skin,
            )
        };
        let change = format!(
            "Dimensions changed: {} × {} → {} × {}",
            before.width, before.height, after.width, after.height
        );
        let states = vec![
            specimen(
                "Changed",
                Some("Old beside new on the page ground. A size change is named above."),
                skin,
                pane(
                    skin,
                    PANE_WIDTH,
                    div()
                        .flex()
                        .flex_col()
                        .gap(SPACE_12)
                        .child(media_note(Some(change), skin, Ground::Base))
                        .child(media_pair(
                            opens(
                                image("media-before", MediaSide::Before, &before, "PNG"),
                                MediaSide::Before,
                            ),
                            opens(
                                image("media-after", MediaSide::After, &after, "JPEG"),
                                MediaSide::After,
                            ),
                            false,
                        )),
                ),
            ),
            specimen(
                "Focused",
                Some("A card with an image is a tab stop. Enter opens the viewer."),
                skin,
                pane(
                    skin,
                    PANE_WIDTH,
                    media_pair(
                        opens(
                            image("media-focus", MediaSide::Before, &before, "PNG"),
                            MediaSide::Before,
                        )
                        .shown(Shown::Focus),
                        media_card("media-focus-loading", MediaSide::After, MediaBody::Loading, skin),
                        false,
                    ),
                ),
            ),
            specimen(
                "Added",
                Some("The side a file lacks says so."),
                skin,
                pane(
                    skin,
                    PANE_WIDTH,
                    media_pair(
                        notice_card("media-added-before", MediaSide::Before, "No earlier version", false),
                        image("media-added-after", MediaSide::After, &after, "JPEG"),
                        false,
                    ),
                ),
            ),
            specimen(
                "Not drawn",
                Some("What diffz knows, why it stops, and the path to take elsewhere."),
                skin,
                pane(
                    skin,
                    PANE_WIDTH,
                    media_pair(
                        notice_card(
                            "media-large",
                            MediaSide::Before,
                            "This image is 1200 × 20000 px. diffz draws images up to 8192 px on a side.",
                            true,
                        )
                        .facts("1200 × 20000 · 1.4 MB")
                        .kind("PNG"),
                        notice_card(
                            "media-corrupt",
                            MediaSide::After,
                            "Couldn't decode this PNG.",
                            true,
                        )
                        .facts("12 KB")
                        .kind("PNG"),
                        false,
                    ),
                ),
            ),
            specimen(
                "Narrow",
                Some("Below 520 px of pane the cards stack."),
                skin,
                pane(
                    skin,
                    px(440.),
                    media_pair(
                        image("media-narrow-before", MediaSide::Before, &before, "PNG"),
                        image("media-narrow-after", MediaSide::After, &after, "JPEG"),
                        true,
                    ),
                ),
            ),
            specimen(
                "Animation",
                Some("GIF and WebP previews show only the first frame."),
                skin,
                pane(
                    skin,
                    PANE_WIDTH,
                    media_pair(
                        image("media-gif", MediaSide::Before, &gif, "GIF")
                            .a11y_label(format!("Before: dusk.gif, {FIRST_FRAME}")),
                        image("media-webp", MediaSide::After, &webp, "WebP")
                            .a11y_label(format!("After: night.webp, {FIRST_FRAME}")),
                        false,
                    ),
                ),
            ),
        ];
        vec![block("media", "Media card", None, skin, states)]
    }

    /// The viewer over the gallery: the window less a margin, the picture fitted inside.
    pub(super) fn media_viewer(&mut self, side: MediaSide, cx: &mut Context<Self>) -> AnyElement {
        let skin = self.skin();
        let close = Self::act(cx, |g, _: (), _, _| g.viewer = None);
        let keys = Self::act(cx, |g, key: String, window, cx| match key.as_str() {
            "left" => g.viewer = Some(MediaSide::Before),
            "right" => g.viewer = Some(MediaSide::After),
            "enter" => {
                g.viewer = None;
                if let Some(to) = g.viewer_return.clone() {
                    to.focus(window, cx);
                }
            }
            _ => {}
        });
        let picture = self
            .pictures
            .as_ref()
            .map(|[before, after, ..]| match side {
                MediaSide::Before => before.clone(),
                MediaSide::After => after.clone(),
            });
        let overlay = fill_overlay("gallery-viewer", format!("{PATH} · {}", side.label()), skin)
            .focus(&self.viewer_focus)
            .return_focus(self.viewer_return.clone())
            .on_dismiss(move |window, cx| close((), window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .p(SPACE_12)
                    .rounded(RADIUS_MD)
                    .bg(skin.ground(Ground::Base))
                    .border_1()
                    .border_color(skin.border)
                    .children(picture.map(|p| image_fill(p.image.clone(), p.width, p.height))),
            )
            .footer(key_hints_without_enter(
                "gallery-viewer-keys",
                &[("← →", "Before or after"), ("Esc", "Close")],
                skin,
                Ground::Raised,
            ));
        // The overlay keeps focus inside its card, so the keys bubble up through here. The
        // wrapper covers the window because the overlay sizes itself from its parent.
        div()
            .absolute()
            .inset_0()
            .on_key_down(move |event, window, cx| keys(event.keystroke.key.clone(), window, cx))
            .child(overlay)
            .into_any_element()
    }
}
