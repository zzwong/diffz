//! The media page: the card that holds one version of an image in each of its states, the
//! pair a changed image is compared in, and the viewer. The pictures are bundled with the
//! crate and decoded once when the gallery opens.
mod description;
use super::*;
use diffz_core::{media, provider::Cancellation};
use std::sync::Arc;

const BEFORE: &[u8] = include_bytes!("../../../gallery/before.png");
const AFTER: &[u8] = include_bytes!("../../../gallery/after.jpg");
const PATH: &str = "docs/screens/settings.png";

pub(super) enum Pictures {
    Pending,
    Ready([Picture; 5]),
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pair {
    Settings,
    Animation,
    Screenshot,
    Description,
    Evidence,
    Video,
}

impl Pair {
    fn select(self, side: MediaSide, pictures: &[Picture; 5]) -> (&'static str, &Picture) {
        let [before, after, gif, webp, tall] = pictures;
        match (self, side) {
            (Self::Video, _) => ("sunset.mp4", after),
            (Self::Description | Self::Evidence, _) => ("Canvas", before),
            (Self::Settings, MediaSide::Before) => (PATH, before),
            (Self::Settings, MediaSide::After) => (PATH, after),
            (Self::Animation, MediaSide::Before) => ("dusk.gif", gif),
            (Self::Animation, MediaSide::After) => ("night.webp", webp),
            (Self::Screenshot, _) => ("tall.png", tall),
        }
    }
}

/// A bundled picture, decoded.
#[derive(Clone)]
pub(super) struct Picture {
    image: Arc<RenderImage>,
    facts: media::ImageFacts,
    preview: media::PreviewSize,
    bytes: usize,
    animated: bool,
}

impl Picture {
    fn decode(bytes: &[u8]) -> Option<Self> {
        let decoded =
            media::decode_preview(bytes, &media::Budget::default(), &Cancellation::default())
                .ok()?;
        Some(Self {
            image: texture(&decoded)?,
            facts: decoded.facts,
            preview: decoded.preview,
            bytes: bytes.len(),
            animated: decoded.animated,
        })
    }

    fn description_preview(&self) -> PicturePreview {
        PicturePreview {
            image: self.image.clone(),
            facts: self.facts,
            preview: self.preview,
            note: self.note(),
            presentation: None,
        }
    }

    fn body(&self) -> MediaBody {
        MediaBody::Image {
            image: self.image.clone(),
            preview: self.preview,
            note: self.note(),
        }
    }

    fn note(&self) -> PreviewNote {
        PreviewNote::new(self.facts, self.preview, self.animated)
    }

    fn facts(&self) -> String {
        format!(
            "{} × {} · {:.1} KB",
            self.facts.width,
            self.facts.height,
            self.bytes as f64 / 1024.
        )
    }
}

pub(super) fn pictures() -> Option<[Picture; 5]> {
    Some([
        Picture::decode(BEFORE)?,
        Picture::decode(AFTER)?,
        Picture::decode(include_bytes!("../../../gallery/dusk.gif"))?,
        Picture::decode(include_bytes!("../../../gallery/night.webp"))?,
        Picture::decode(include_bytes!("../../../gallery/tall.png"))?,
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
    /// Reveal the pane's padding too so the focus ring stays inside the clip.
    pub(super) fn reveal_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.playback_focus.iter().any(|h| h.is_focused(window)) {
            return self.reveal_sample(&self.playback_anchor, cx);
        }
        for (actions, anchor) in &self.posters {
            if actions.load.is_focused(window)
                || actions.open.is_focused(window)
                || actions.view.is_focused(window)
            {
                return self.reveal_sample(anchor, cx);
            }
        }
        let bounds = if self.reduced_focus.is_focused(window) {
            self.reduced_pane.bounds()
        } else if self.animation_focus.iter().any(|h| h.is_focused(window)) {
            self.animation_pane.bounds()
        } else {
            self.still_focus
                .iter()
                .zip(&self.still_anchors)
                .chain(self.copy_focus.iter().zip(&self.copy_anchors))
                .find(|(focus, _)| focus.is_focused(window))
                .and_then(|(_, anchor)| anchor.bounds())
                .map(|card| card.dilate(SPACE_8))
        };
        if let Some(bounds) = bounds {
            reveal_media_bounds(&self.scroll, bounds, window);
            cx.notify();
        }
    }

    pub(super) fn media_page(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let skin = self.skin();
        let [before, after, gif, webp, tall] = match &self.pictures {
            Pictures::Ready(pictures) => pictures.clone(),
            Pictures::Pending => {
                return vec![block(
                    "media",
                    "Media card",
                    None,
                    skin,
                    vec![div().child(loading(
                        "gallery-pictures",
                        "Loading pictures…",
                        skin,
                        Ground::Raised,
                    ))],
                )];
            }
            Pictures::Failed => {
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
            }
        };
        let image = |id: &'static str, side: MediaSide, picture: &Picture, kind: &'static str| {
            media_card(id, side, picture.body(), skin)
                .a11y_label(format!(
                    "{}: {PATH}, {} by {} pixels",
                    side.label(),
                    picture.facts.width,
                    picture.facts.height
                ))
                .facts(picture.facts())
                .kind(kind)
        };
        let open = std::rc::Rc::new(Self::act(cx, |g, selection, window, cx| {
            g.viewer_return = window.focused(cx);
            g.viewer = Some(selection);
            g.viewer_focus.focus(window, cx);
        }));
        let opens = |card: MediaCard, pair: Pair, side: MediaSide| {
            let open = open.clone();
            card.in_scroll(&self.scroll)
                .on_open(move |_, window, cx| open((pair, side), window, cx))
        };
        let still = |index: usize, card: MediaCard, side| {
            opens(
                card.focus_handle(&self.still_focus[index])
                    .measured_by(&self.still_anchors[index]),
                Pair::Settings,
                side,
            )
        };
        let notice_card =
            |id: &'static str, side: MediaSide, text: &'static str, copy: Option<usize>| {
                media_card(
                    id,
                    side,
                    MediaBody::Notice {
                        text: text.into(),
                        copy_path: copy.map(|_| PATH.into()),
                    },
                    skin,
                )
                .when_some(copy, |card, index| {
                    card.focus_handle(&self.copy_focus[index])
                        .measured_by(&self.copy_anchors[index])
                        .in_scroll(&self.scroll)
                })
            };
        let change = format!(
            "Dimensions changed: {} × {} → {} × {} · {}",
            before.facts.width,
            before.facts.height,
            after.facts.width,
            after.facts.height,
            crate::media::size_change(before.bytes as u64, after.bytes as u64)
        );
        let states = vec![
            self.description_specimen(&before, cx),
            self.video_specimen(cx),
            specimen(
                "Changed",
                Some("The checker marks transparent pixels. A size change is named above."),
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
                            still(
                                0,
                                image("media-before", MediaSide::Before, &before, "PNG"),
                                MediaSide::Before,
                            ),
                            still(
                                1,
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
                        still(
                            2,
                            image("media-focus", MediaSide::Before, &before, "PNG"),
                            MediaSide::Before,
                        )
                        .shown(Shown::Focus),
                        media_card(
                            "media-focus-loading",
                            MediaSide::After,
                            MediaBody::Loading,
                            skin,
                        ),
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
                        notice_card(
                            "media-added-before",
                            MediaSide::Before,
                            "No earlier version",
                            None,
                        ),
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
                            "diffz can’t reduce an interlaced PNG.",
                            Some(0),
                        )
                        .facts("1200 × 20000 · 1.4 MB")
                        .kind("PNG"),
                        notice_card(
                            "media-corrupt",
                            MediaSide::After,
                            "Couldn't decode this PNG.",
                            Some(1),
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
                        opens(
                            image("media-gif", MediaSide::Before, &gif, "GIF")
                                .focus_handle(&self.animation_focus[0])
                                .a11y_label(format!("Before: dusk.gif, {FIRST_FRAME}")),
                            Pair::Animation,
                            MediaSide::Before,
                        ),
                        opens(
                            image("media-webp", MediaSide::After, &webp, "WebP")
                                .focus_handle(&self.animation_focus[1])
                                .a11y_label(format!("After: night.webp, {FIRST_FRAME}")),
                            Pair::Animation,
                            MediaSide::After,
                        ),
                        false,
                    ),
                )
                .relative()
                .child(self.animation_pane.probe())
                .debug_selector(|| "animation-pane".into()),
            ),
            self.playback_sample(cx),
            specimen(
                "Reduced",
                Some("The preview fits the mat. The dimensions describe the original PNG."),
                skin,
                pane(
                    skin,
                    SAMPLE_ROW_WIDTH,
                    opens(
                        image("media-reduced", MediaSide::After, &tall, "PNG")
                            .focus_handle(&self.reduced_focus)
                            .a11y_label(format!(
                                "After: tall.png, {} by {} pixels, reduced preview",
                                tall.facts.width, tall.facts.height
                            )),
                        Pair::Screenshot,
                        MediaSide::After,
                    ),
                )
                .relative()
                .child(self.reduced_pane.probe())
                .debug_selector(|| "reduced-pane".into()),
            ),
            specimen(
                "Narrow notice",
                Some("Copy Path sits below the explanation when a panel leaves little room."),
                skin,
                pane(
                    skin,
                    MEDIA_STACK_BELOW / 2.,
                    notice_card(
                        "media-denied",
                        MediaSide::Before,
                        "GitHub denied access to this image.",
                        Some(2),
                    )
                    .compact(),
                ),
            ),
            specimen(
                "Shared scale",
                Some(
                    "The same length represents the same number of original pixels, even with a reduced preview.",
                ),
                skin,
                pane(
                    skin,
                    PANE_WIDTH,
                    media_pair(
                        image("media-full-side", MediaSide::Before, &before, "PNG"),
                        image("media-reduced-side", MediaSide::After, &tall, "PNG"),
                        false,
                    ),
                ),
            ),
            self.poster_specimen(&after, cx),
        ];
        vec![
            self.range_sample(cx),
            block("media", "Media card", None, skin, states),
        ]
    }

    fn video_sample(&mut self, action: VideoAction) {
        use VideoAction::*;
        self.video_time = match action {
            Toggle => {
                self.video_playing = !self.video_playing;
                return;
            }
            Previous => self.video_time.saturating_sub(250),
            Next => self.video_time + 250,
            Earlier => self.video_time.saturating_sub(100),
            Later => self.video_time + 100,
            Drag(_, ms) | Seek(ms) => ms,
        }
        .min(4250);
        self.video_playing = false;
    }

    /// The viewer over the gallery: the window less a margin, the picture fitted inside.
    pub(super) fn media_viewer(
        &self,
        pair: Pair,
        side: MediaSide,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let Pictures::Ready(pictures) = &self.pictures else {
            return div().into_any_element();
        };
        let (path, picture) = pair.select(side, pictures);
        let close = Self::act(cx, |g, _: (), _, _| g.viewer = None);
        let comparison = matches!(pair, Pair::Settings | Pair::Animation);
        let keys = Self::act(cx, move |g, key: String, window, cx| match key.as_str() {
            _ if pair == Pair::Video => {
                if let Some(action) = VideoAction::key(&key, g.video_controls[3].is_focused(window))
                {
                    g.video_sample(action);
                } else if key == "space" && g.viewer_focus.is_focused(window) {
                    g.video_sample(VideoAction::Toggle);
                }
            }
            "left" if comparison => g.viewer = Some((pair, MediaSide::Before)),
            "right" if comparison => g.viewer = Some((pair, MediaSide::After)),
            "enter" => {
                g.viewer = None;
                if let Some(to) = g.viewer_return.clone() {
                    to.focus(window, cx);
                }
            }
            _ => {}
        });
        let overlay = if pair == Pair::Video {
            let act = Self::act(cx, |g, a, _, _| g.video_sample(a));
            let frame = (self.video_time / 250).min(16) + 1;
            let controls = VideoControls {
                state: if self.video_playing {
                    Transport::Playing(frame)
                } else {
                    Transport::Paused(frame)
                },
                elapsed: self.video_time,
                duration: 4250,
                requested: None,
            };
            video_overlay(
                path,
                2,
                image_fill(picture.image.clone(), picture.preview, skin, None),
                skin,
                window,
            )
            .footer(controls.draw(&self.video_controls, skin, act))
        } else if pair == Pair::Evidence {
            picture_pair_overlay(
                [
                    ("Settings", Ok(pictures[0].description_preview())),
                    ("Settings", Ok(pictures[1].description_preview())),
                ],
                skin,
            )
        } else if pair == Pair::Description {
            picture_overlay(path, picture.description_preview(), skin)
        } else {
            let hints: &[(&str, &str)] = if comparison {
                &[("← →", "Before or after"), ("Esc", "Close")]
            } else {
                &[("Esc", "Close")]
            };
            media_overlay("gallery-viewer", path, side, picture.note(), skin, window)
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
                        .child(image_fill(
                            picture.image.clone(),
                            picture.preview,
                            skin,
                            None,
                        )),
                )
                .footer(key_hints_without_enter(
                    "gallery-viewer-keys",
                    hints,
                    skin,
                    Ground::Raised,
                ))
        }
        .focus(&self.viewer_focus)
        .return_focus(self.viewer_return.clone())
        .on_dismiss(move |window, cx| close((), window, cx));
        // The overlay keeps focus inside its card, so the keys bubble up through here. The
        // wrapper covers the window because the overlay sizes itself from its parent.
        div()
            .absolute()
            .inset_0()
            .on_key_down(move |event, window, cx| {
                if event.keystroke.modifiers.modified()
                    || (event.keystroke.key == "enter" && event.is_held)
                {
                    return;
                }
                keys(event.keystroke.key.clone(), window, cx);
            })
            .child(overlay)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use gpui_kit::test::TestWindowExt;

    #[test]
    fn the_changed_specimen_exposes_the_checker_around_the_picture() {
        let before = Picture::decode(BEFORE).unwrap();
        let pixels = before.image.as_bytes(0).unwrap().as_chunks::<4>().0;
        assert!(pixels.iter().any(|p| p[3] == 0));
        assert!(pixels.iter().any(|p| p[3] == 255));
    }

    #[gpui_kit::test]
    fn still_cards_reveal_on_tab_reverse_tab_and_viewer_return(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, gallery) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut gallery = Gallery::new(window, cx);
                    gallery.page = Page::Media;
                    gallery
                })
            })
            .unwrap()
        });
        let mut cx = VisualTestContext::from_window(window, cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.run_until_parked();
        cx.update(|w, c| {
            w.activate_window();
            gallery.read(c).range.focus.clone().focus(w, c);
            w.render_frame(c);
        });
        let away = |cx: &mut VisualTestContext| {
            cx.update(|w, c| {
                gallery.read(c).scroll.set_offset(point(px(0.), px(-1300.)));
                w.render_frame(c);
                assert!(gallery.read(c).scroll.offset().y < px(-1000.));
            });
        };
        let visible = |cx: &mut VisualTestContext| {
            let viewport = cx.update(|w, c| {
                w.render_frame(c);
                gallery.read(c).scroll.bounds()
            });
            let card = cx.update(|w, c| {
                let g = gallery.read(c);
                let focused = g.still_focus.iter().position(|f| f.is_focused(w)).unwrap();
                g.still_anchors[focused].bounds().unwrap()
            });
            assert!(
                card.top() >= viewport.top() + px(3.)
                    && card.bottom() <= viewport.bottom() - px(3.),
                "{card:?} outside {viewport:?}"
            );
        };
        for index in [0, 1] {
            away(&mut cx);
            cx.simulate_keystrokes("tab");
            let opener = gallery.read_with(&cx, |g, _| g.description_focus[index].clone());
            let check = |cx: &mut VisualTestContext| {
                cx.update(|w, c| {
                    w.render_frame(c);
                    let g = gallery.read(c);
                    assert!(opener.is_focused(w));
                    let row = g.description_anchor.bounds().unwrap();
                    assert_eq!(g.scroll.bounds().intersect(&row), row);
                });
            };
            check(&mut cx);
            if index == 1 {
                cx.update(|w, c| w.press("enter", c));
                assert!(gallery.read_with(&cx, |g, _| g.description_loaded));
                check(&mut cx);
            }
            cx.update(|w, c| w.press("enter", c));
            assert_eq!(
                gallery.read_with(&cx, |g, _| g.viewer),
                Some((
                    if index == 0 {
                        Pair::Description
                    } else {
                        Pair::Evidence
                    },
                    MediaSide::Before
                ))
            );
            if index == 1 {
                cx.update(|w, c| {
                    w.render_frame(c);
                    for i in 0usize..2 {
                        assert!(w.find(("pair-picture", i)).visible());
                    }
                });
            }
            away(&mut cx);
            cx.simulate_keystrokes("escape");
            check(&mut cx);
        }
        away(&mut cx);
        cx.simulate_keystrokes("tab");
        cx.update(|w, c| {
            w.render_frame(c);
            let g = gallery.read(c);
            assert!(g.video_focus.is_focused(w));
            let sample = g.video_anchor.bounds().unwrap();
            assert_eq!(g.scroll.bounds().intersect(&sample), sample);
            w.press("enter", c);
            assert!(gallery.read(c).video_pressed);
        });
        for (key, index, side) in [
            ("tab", 0, MediaSide::Before),
            ("tab", 1, MediaSide::After),
            ("tab", 2, MediaSide::Before),
            ("shift-tab", 1, MediaSide::After),
            ("shift-tab", 0, MediaSide::Before),
        ] {
            if index != 2 {
                away(&mut cx);
            }
            cx.simulate_keystrokes(key);
            let opener = gallery.read_with(&cx, |g, _| g.still_focus[index].clone());
            assert!(cx.update(|w, _| opener.is_focused(w)));
            visible(&mut cx);
            cx.simulate_keystrokes("enter");
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
            cx.update(|w, c| {
                let g = gallery.read(c);
                assert_eq!(g.viewer, Some((Pair::Settings, side)));
                assert!(g.viewer_focus.contains_focused(w, c));
            });
            away(&mut cx);
            cx.simulate_keystrokes("escape");
            cx.update(|w, c| {
                assert!(gallery.read(c).viewer.is_none());
                assert!(opener.is_focused(w));
            });
            visible(&mut cx);
        }
        cx.update(|w, c| {
            gallery.update(c, |g, c| {
                g.pick_page(Page::Controls, w, c);
                assert!(g.focus.is_focused(w));
                g.pick_page(Page::Media, w, c);
            });
            w.render_frame(c);
            assert_eq!(gallery.read(c).scroll.offset().y, px(0.));
        });
    }

    fn media_gallery(cx: &mut TestAppContext) -> (Entity<Gallery>, &mut VisualTestContext) {
        use std::{cell::RefCell, rc::Rc};
        cx.update(gpui_kit::init);
        let handle = Rc::new(RefCell::new(None));
        let slot = handle.clone();
        let (_, cx) = cx.add_window_view(move |window, cx| {
            let content = cx.new(|cx| {
                let mut gallery = Gallery::new(window, cx);
                assert!(matches!(gallery.pictures, Pictures::Pending));
                gallery.page = Page::Media;
                gallery
            });
            *slot.borrow_mut() = Some(content.clone());
            gpui_kit::base::Root::new(content, window, cx)
        });
        let gallery = handle.borrow_mut().take().unwrap();
        cx.update(|window, _| window.activate_window());
        (gallery, cx)
    }

    fn paint(cx: &mut VisualTestContext) {
        cx.update(|w, c| w.render_frame(c));
        cx.run_until_parked();
        cx.update(|w, c| w.render_frame(c));
    }

    fn tab_from_reduced(gallery: &Entity<Gallery>, cx: &mut VisualTestContext) {
        cx.simulate_resize(size(px(1360.), px(900.)));
        cx.run_until_parked();
        cx.update(|w, c| {
            w.render_frame(c);
            gallery.read(c).reduced_focus.clone().focus(w, c);
        });
        paint(cx);
        cx.simulate_keystrokes("tab");
        paint(cx);
    }

    #[gpui_kit::test]
    fn poster_actions_reveal_across_resize_and_use_only_the_sample(cx: &mut TestAppContext) {
        let (gallery, cx) = media_gallery(cx);
        cx.simulate_resize(size(px(1360.), px(900.)));
        paint(cx);
        cx.update(|w, c| gallery.read(c).posters[0].0.load.clone().focus(w, c));
        paint(cx);
        for viewport in [size(px(900.), px(620.)), size(px(1360.), px(900.))] {
            cx.simulate_resize(viewport);
            paint(cx);
            cx.update(|w, c| {
                let g = gallery.read(c);
                let card = g.posters[0].1.bounds().unwrap();
                assert_eq!(g.scroll.bounds().intersect(&card), card);
                assert!(g.posters[0].0.load.is_focused(w));
                w.press("tab", c);
                assert!(gallery.read(c).posters[0].0.open.is_focused(w));
                w.press("shift-tab", c);
            });
        }
        cx.update(|w, c| w.press("enter", c));
        paint(cx);
        cx.update(|w, c| {
            let g = gallery.read(c);
            assert!(g.poster_loaded && !g.poster_opened);
            assert!(g.posters[0].0.open.is_focused(w));
            w.press("space", c);
            assert!(gallery.read(c).poster_opened);
        });
    }

    #[gpui_kit::test]
    fn tab_reveals_copy_path_and_keeps_focus_visible_across_resize(cx: &mut TestAppContext) {
        let (gallery, cx) = media_gallery(cx);
        tab_from_reduced(&gallery, cx);
        let copy = gallery.read_with(cx, |g, _| g.copy_focus[2].clone());
        let check = |cx: &mut VisualTestContext| {
            paint(cx);
            assert!(cx.update(|w, _| copy.is_focused(w)));
            let ring = cx
                .debug_bounds("media-denied-copy-path")
                .unwrap()
                .dilate(px(3.));
            let pane = gallery.read_with(cx, |g, _| g.scroll.bounds());
            assert_eq!(pane.intersect(&ring), ring);
        };
        check(cx);
        for viewport in [size(px(900.), px(620.)), size(px(1360.), px(900.))] {
            cx.simulate_resize(viewport);
            check(cx);
            cx.simulate_keystrokes("shift-tab");
            paint(cx);
            assert!(cx.update(|w, c| gallery.read(c).reduced_focus.is_focused(w)));
            let reduced = cx.debug_bounds("reduced-pane").unwrap();
            let pane = gallery.read_with(cx, |g, _| g.scroll.bounds());
            assert_eq!(pane.intersect(&reduced), reduced);
            cx.simulate_keystrokes("tab");
            check(cx);
        }
    }

    #[gpui_kit::test]
    fn hidden_copy_path_needs_a_fresh_visible_press(cx: &mut TestAppContext) {
        let (gallery, cx) = media_gallery(cx);
        tab_from_reduced(&gallery, cx);
        let scroll = gallery.read_with(cx, |g, _| g.scroll.clone());
        let button =
            |cx: &mut VisualTestContext| cx.debug_bounds("media-denied-copy-path").unwrap();
        for (key, clipped) in [("enter", false), ("space", true)] {
            if clipped {
                cx.simulate_resize(size(px(900.), px(620.)));
                paint(cx);
            }
            let pane = scroll.bounds();
            let dy = if clipped {
                pane.bottom() - button(cx).center().y
            } else {
                px(1000.)
            };
            cx.simulate_event(ScrollEvent {
                position: pane.center(),
                delta: ScrollDelta::Pixels(point(px(0.), dy)),
                ..Default::default()
            });
            paint(cx);
            assert!(button(cx).bottom() > pane.bottom());
            assert_eq!(button(cx).top() < pane.bottom(), clipped);
            cx.update(|_, c| c.write_to_clipboard(ClipboardItem::new_string("unchanged".into())));
            let keystroke = Keystroke::parse(key).unwrap();
            for is_held in [false, true, true] {
                cx.simulate_event(KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held,
                    prefer_character_input: false,
                });
                paint(cx);
            }
            cx.simulate_event(KeyUpEvent {
                keystroke: keystroke.clone(),
            });
            paint(cx);
            let clipboard = |cx: &mut VisualTestContext| {
                cx.update(|_, c| c.read_from_clipboard().unwrap().text().unwrap())
            };
            assert_eq!(clipboard(cx), "unchanged");
            let ring = button(cx).dilate(px(3.));
            assert_eq!(pane.intersect(&ring), ring);
            // Scrolling away and back must cancel a press that started visibly.
            let offset = scroll.offset();
            cx.simulate_keystrokes(key);
            scroll.set_offset(Point::default());
            paint(cx);
            scroll.set_offset(offset);
            paint(cx);
            cx.simulate_event(KeyUpEvent {
                keystroke: keystroke.clone(),
            });
            assert_eq!(clipboard(cx), "unchanged");
            cx.simulate_keystrokes(key);
            paint(cx);
            cx.simulate_event(KeyUpEvent { keystroke });
            assert_eq!(clipboard(cx), PATH);
        }
    }

    #[gpui_kit::test]
    fn focused_still_follows_resize(cx: &mut TestAppContext) {
        let (gallery, cx) = media_gallery(cx);
        cx.simulate_resize(size(px(1360.), px(900.)));
        cx.run_until_parked();
        cx.update(|w, c| {
            w.render_frame(c);
            gallery.read(c).still_focus[0].clone().focus(w, c);
        });
        paint(cx);
        cx.simulate_keystrokes("tab");
        paint(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        paint(cx);
        cx.update(|w, c| {
            let g = gallery.read(c);
            assert!(g.still_focus[1].is_focused(w));
            let ring = g.still_anchors[1].bounds().unwrap().dilate(px(3.));
            assert_eq!(g.scroll.bounds().intersect(&ring), ring);
        });
    }

    #[gpui_kit::test]
    fn timed_poster_opens_the_silent_controls_and_restores_focus(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (gallery, v) = media_gallery(cx);
        v.simulate_resize(size(px(900.), px(620.)));
        v.run_until_parked();
        v.update(|w, c| {
            w.render_frame(c);
            gallery.read(c).posters[1].0.view.clone().focus(w, c);
        });
        v.run_until_parked();
        v.update(|w, c| {
            w.render_frame(c);
            assert!(w.find(("video-view", 2usize)).visible());
            w.press("enter", c);
            assert_eq!(
                gallery.read(c).viewer,
                Some((Pair::Video, MediaSide::After))
            );
            for _ in 0..5 {
                w.press("tab", c);
            }
            assert_eq!(w.find("video-timeline").focused(), Some(true));
            w.press("end", c);
            assert_eq!(gallery.read(c).video_time, 4250);
            w.press("escape", c);
            assert!(gallery.read(c).posters[1].0.view.is_focused(w));
        });
    }

    #[gpui_kit::test]
    fn focused_playback_follows_resize_but_not_the_wheel(cx: &mut TestAppContext) {
        use gpui_kit::test::{TestQueryExt, TestWindowExt};
        let (gallery, cx) = media_gallery(cx);
        cx.simulate_resize(size(px(1360.), px(900.)));
        cx.run_until_parked();
        cx.update(|w, cx| {
            w.render_frame(cx);
            gallery.read(cx).playback_focus[0].clone().focus(w, cx);
            w.render_frame(cx);
        });
        let press = |cx: &mut VisualTestContext, key: &'static str| {
            cx.simulate_keystrokes(key);
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse(key).unwrap(),
            });
            cx.run_until_parked();
        };
        let painted = |cx: &mut VisualTestContext, index: usize, label: &str| {
            cx.update(|w, cx| {
                w.render_frame(cx);
                assert!(gallery.read(cx).playback_focus[index].is_focused(w));
                assert!(w.find_by_label(label).visible());
            });
            // Include the shortcut instructions beside the buttons.
            let sample = cx.debug_bounds("playback-specimen").unwrap();
            let viewport = gallery.read_with(cx, |g, _| g.scroll.bounds());
            assert!(
                sample.top() >= viewport.top()
                    && sample.bottom() <= viewport.bottom()
                    && sample.left() >= viewport.left()
                    && sample.right() <= viewport.right(),
                "{sample:?} outside {viewport:?}"
            );
        };
        cx.simulate_keystrokes("tab");
        press(cx, "space");
        painted(cx, 1, "Paused · Frame 2");
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.update(|w, cx| w.render_frame(cx));
        cx.run_until_parked();
        painted(cx, 1, "Paused · Frame 2");
        press(cx, "enter");
        painted(cx, 1, "Ended · Frame 3");
        cx.simulate_event(ScrollEvent {
            position: point(px(420.), px(360.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(500.))),
            modifiers: Default::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
        for _ in 0..2 {
            cx.update(|w, cx| w.render_frame(cx));
        }
        let viewport = gallery.read_with(cx, |g, _| g.scroll.bounds());
        assert!(cx.debug_bounds("playback-sample").unwrap().top() > viewport.bottom());
        cx.simulate_keystrokes("shift-tab");
        painted(cx, 0, "Ended · Frame 3");
        press(cx, "r");
        painted(cx, 0, "Frame 1");
        press(cx, ".");
        painted(cx, 0, "Paused · Frame 2");
        cx.simulate_keystrokes("shift-tab");
        press(cx, "r");
        cx.simulate_keystrokes("tab");
        painted(cx, 0, "Paused · Frame 2");
    }

    #[gpui_kit::test]
    fn held_enter_does_not_dismiss_the_description_viewer(cx: &mut TestAppContext) {
        let (gallery, cx) = media_gallery(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.run_until_parked();
        cx.update(|w, cx| {
            w.draw(cx).clear(cx);
            gallery.read(cx).description_focus[0].clone().focus(w, cx);
            w.draw(cx).clear(cx);
        });
        let enter = |cx: &mut VisualTestContext, is_held| {
            let keystroke = Keystroke::parse("enter").unwrap();
            cx.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held,
                prefer_character_input: false,
            });
            cx.simulate_event(KeyUpEvent { keystroke });
            cx.update(|w, cx| w.draw(cx).clear(cx));
        };
        enter(cx, false);
        cx.simulate_keystrokes("right left right");
        cx.deactivate_window();
        cx.update(|w, _| w.activate_window());
        enter(cx, true);
        assert_eq!(
            gallery.read_with(cx, |g, _| g.viewer),
            Some((Pair::Description, MediaSide::Before))
        );
        enter(cx, false);
        cx.update(|w, cx| {
            assert_eq!(gallery.read(cx).viewer, None);
            assert!(gallery.read(cx).description_focus[0].is_focused(w));
            gallery.update(cx, |g, cx| {
                g.pick_page(Page::Controls, w, cx);
                assert!(g.focus.is_focused(w));
            });
        });
    }

    #[gpui_kit::test]
    fn animation_cards_open_their_own_pair_and_return_to_the_opener(cx: &mut TestAppContext) {
        let (gallery, cx) = media_gallery(cx);
        cx.simulate_resize(size(px(900.), px(620.)));
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let view = gallery.read(cx);
            let Pictures::Ready(pictures) = &view.pictures else {
                panic!("pictures not ready")
            };
            for (side, path) in [
                (MediaSide::Before, "dusk.gif"),
                (MediaSide::After, "night.webp"),
            ] {
                let (name, picture) = Pair::Animation.select(side, pictures);
                assert_eq!(name, path);
                assert!(picture.animated);
                assert!(!Pair::Settings.select(side, pictures).1.animated);
            }
            assert_eq!(view.scroll.offset().y, px(0.));
            view.focus.clone().focus(window, cx);
            window.draw(cx).clear(cx);
        });
        let visible = |cx: &mut VisualTestContext, selector| {
            // GPUI delivers focus events after layout. Check where the next frame paints.
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let pane = cx.debug_bounds(selector).unwrap();
            let viewport = gallery.read_with(cx, |g, _| g.scroll.bounds());
            pane.top() >= viewport.top() && pane.bottom() <= viewport.bottom()
        };
        let scroll_away = |cx: &mut VisualTestContext, selector| {
            gallery.read_with(cx, |g, _| g.scroll.set_offset(Point::default()));
            assert!(!visible(cx, selector));
        };
        assert!(!visible(cx, "animation-pane"));
        let enter = |cx: &mut VisualTestContext| {
            cx.simulate_keystrokes("enter");
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
            });
        };
        let at = |cx: &mut VisualTestContext| gallery.read_with(cx, |g, _| g.viewer);
        cx.simulate_keystrokes("tab tab tab");
        assert!(cx.update(|w, c| gallery.read(c).range.focus.is_focused(w)));
        for index in [0, 1] {
            cx.simulate_keystrokes("tab");
            assert!(cx.update(|w, c| gallery.read(c).description_focus[index].is_focused(w)));
        }
        cx.simulate_keystrokes("tab");
        assert!(cx.update(|w, c| gallery.read(c).video_focus.is_focused(w)));
        // Three still cards and two Copy Path actions precede the animations.
        cx.simulate_keystrokes("tab tab tab tab tab");
        for (side, arrow, other) in [
            (MediaSide::Before, "right", MediaSide::After),
            (MediaSide::After, "left", MediaSide::Before),
        ] {
            if side == MediaSide::After {
                scroll_away(cx, "animation-pane");
            }
            cx.simulate_keystrokes("tab");
            let opener = cx.update(|window, cx| window.focused(cx).unwrap());
            assert!(cx.update(|window, _| window.is_window_active()));
            assert!(visible(cx, "animation-pane"), "Tab must reveal {side:?}");
            enter(cx);
            assert_eq!(at(cx), Some((Pair::Animation, side)));
            cx.simulate_keystrokes(arrow);
            assert_eq!(at(cx), Some((Pair::Animation, other)));
            // The opener can move out of view while the overlay owns focus.
            scroll_away(cx, "animation-pane");
            cx.simulate_keystrokes("escape");
            assert_eq!(at(cx), None);
            assert!(cx.update(|window, _| opener.is_focused(window)));
            assert!(visible(cx, "animation-pane"), "Esc must reveal {side:?}");
        }
        let controls_visible = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.draw(cx).clear(cx));
            let controls = cx.debug_bounds("playback-sample").unwrap();
            let viewport = gallery.read_with(cx, |g, _| g.scroll.bounds());
            controls.top() >= viewport.top() && controls.bottom() <= viewport.bottom()
        };
        for (key, index) in [("tab", 0), ("tab", 1), ("shift-tab", 0)] {
            scroll_away(cx, "playback-sample");
            assert!(!controls_visible(cx));
            cx.simulate_keystrokes(key);
            assert!(controls_visible(cx), "{key} must reveal playback controls");
            assert!(
                cx.update(|window, cx| gallery.read(cx).playback_focus[index].is_focused(window))
            );
        }
        enter(cx);
        cx.update(|window, cx| {
            use gpui_kit::test::{TestQueryExt, TestWindowExt};
            window.render_frame(cx);
            assert!(window.find_by_label("Playing · Frame 1").visible());
        });
        cx.simulate_keystrokes("shift-tab");
        scroll_away(cx, "animation-pane");
        cx.simulate_keystrokes("shift-tab");
        assert!(visible(cx, "animation-pane"));
        enter(cx);
        assert_eq!(at(cx), Some((Pair::Animation, MediaSide::Before)));
        cx.simulate_keystrokes("right");
        assert_eq!(at(cx), Some((Pair::Animation, MediaSide::After)));
        cx.simulate_keystrokes("escape");

        cx.simulate_keystrokes("tab tab tab tab tab");
        assert!(visible(cx, "reduced-pane"));
        enter(cx);
        cx.simulate_keystrokes("left");
        assert_eq!(at(cx), Some((Pair::Screenshot, MediaSide::After)));
        scroll_away(cx, "reduced-pane");
        cx.simulate_keystrokes("escape");
        assert_eq!(at(cx), None);
        assert!(cx.update(|window, cx| gallery.read(cx).reduced_focus.is_focused(window)));
        assert!(
            visible(cx, "reduced-pane"),
            "Esc must reveal the reduced card"
        );

        // A pointer pick leaves keyboard focus alone, unlike tabbing to the page picker.
        for page in [
            Page::Controls,
            Page::Rows,
            Page::Frames,
            Page::Type,
            Page::Media,
        ] {
            cx.update(|window, cx| {
                gallery.update(cx, |g, cx| {
                    g.pick_page(page, window, cx);
                    cx.notify();
                });
                window.draw(cx).clear(cx);
            });
            cx.run_until_parked();
            assert_eq!(
                gallery.read_with(cx, |g, _| g.scroll.offset().y),
                px(0.),
                "{page:?}"
            );
        }
        assert!(!visible(cx, "animation-pane"));
    }
}
