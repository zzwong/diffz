use super::*;

pub(crate) enum ImageMat {
    Pending,
    Load(String),
    Failed(String),
    Ready(Arc<RenderImage>, u32, u32),
}

pub(crate) struct DescriptionImage<'a> {
    pub index: usize,
    pub name: &'a str,
    pub dimensions: Option<(u32, u32)>,
    pub mat: ImageMat,
    pub focus: Option<&'a FocusHandle>,
    pub on: Ground,
}

// A minimum for readable notices and a ceiling for very tall captures. The
// inner frame takes its ratio from the actual width after the outer clamp.
const MIN_WIDTH: Pixels = px(216.);
const MAX_HEIGHT: Pixels = px(440.);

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
            .filter(|_| !matches!(self.mat, ImageMat::Load(_)));
        slot.child(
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
        let ring = focus_ring(skin, self.on);
        let caption = |text: String| {
            div()
                .px(SPACE_8)
                .ty(Ty::Caption)
                .whitespace_normal()
                .text_color(skin.ink(Ink::Muted, base))
                .child(text)
        };
        let mut frame = card(("description-image", i), name.to_owned(), skin)
            .frame()
            .w_full()
            .bg(base)
            .items_center()
            .justify_center()
            .gap(SPACE_4)
            .min_h(ROW_HEIGHT_TWO_LINE * 2.)
            .max_h(MAX_HEIGHT);
        if let Some((w, h)) = self.dimensions {
            frame = frame.aspect_ratio(w as f32 / h as f32);
        }
        match self.mat {
            ImageMat::Pending => frame
                .aria_label(format!("Loading {name}"))
                .focus_visible(move |s| s.shadow(ring))
                .child(caption("Loading image…".into())),
            ImageMat::Failed(why) => frame
                .aria_label(format!("{name}: {why}"))
                .focus_visible(move |s| s.shadow(ring))
                .child(caption(why)),
            ImageMat::Load(host) => {
                // DNS labels can be longer than a line. Never elide the domain
                // the reader is being asked to contact, even at minimum width.
                let label = host
                    .chars()
                    .enumerate()
                    .fold(String::new(), |mut s, (n, ch)| {
                        if n > 0 && n % 18 == 0 {
                            s.push('\n');
                        }
                        s.push(ch);
                        s
                    });
                frame
                    .aria_label(format!("{name} from {host}"))
                    .min_h(
                        (ROW_HEIGHT_TWO_LINE
                            + px(Ty::Caption.line_height() * label.lines().count() as f32))
                        .max(ROW_HEIGHT_TWO_LINE * 2.),
                    )
                    .child(caption(label))
                    .child(
                        button(("description-load", i), "Load", skin)
                            .style(crate::design::ButtonStyle::Quiet)
                            .on(Ground::Base)
                            .a11y_label(format!("Load {name} from {host}"))
                            .when_some(self.focus, |b, f| b.focus_handle(f))
                            .on_click(activate),
                    )
            }
            ImageMat::Ready(image, w, h) => frame
                .role(Role::Button)
                .aria_label(format!("Open {name}"))
                .cursor_pointer()
                .focus_visible(move |s| s.shadow(ring))
                .on_click(activate)
                .relative()
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .p(SPACE_6)
                        .child(image_fill(image, w, h, skin)),
                ),
        }
    }
}

/// A standalone picture has no comparison side or side-switching shortcut.
pub(crate) fn picture_overlay(
    name: &str,
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    skin: Skin,
) -> Overlay {
    fill_overlay("picture-viewer", name.to_owned(), skin)
        .child(
            div()
                .id("viewer-image")
                .role(Role::Image)
                .aria_label(format!("{name}, {width} by {height} pixels"))
                .flex_1()
                .min_h_0()
                .flex()
                .p(SPACE_12)
                .rounded(RADIUS_MD)
                .bg(skin.ground(Ground::Base))
                .border_1()
                .border_color(skin.border)
                .child(image_fill(image, width, height, skin)),
        )
        .footer(crate::design::key_hints_without_enter(
            "picture-keys",
            &[("Esc", "Close")],
            skin,
            Ground::Raised,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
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
                dimensions: None,
                mat: ImageMat::Ready(texture, 1, 1),
                focus: Some(&focus),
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
