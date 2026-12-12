//! One fit, including for both halves of a swipe. Clipping via the content mask
//! leaves the atlas sampling rectangle unchanged on either side of the divider.
use super::*;
use crate::design::{SetPercent, scrub};

pub(super) fn checker(dest: Bounds<Pixels>, skin: Skin, window: &mut Window) {
    let tile = SPACE_12;
    let visible = dest.intersect(&window.content_mask().bounds);
    if visible.size.width <= px(0.) || visible.size.height <= px(0.) {
        return;
    }
    window.paint_quad(fill(visible, skin.base));
    let alternate = skin.control_hover(Ground::Base);
    let first = |d: Pixels| (d / tile).floor() as usize;
    let mut row = first(visible.top() - dest.top());
    let mut y = dest.top() + tile * row as f32;
    while y < visible.bottom() {
        let mut col = first(visible.left() - dest.left());
        col += (col + row) % 2;
        let mut x = dest.left() + tile * col as f32;
        while x < visible.right() {
            let square = Bounds::new(point(x, y), size(tile, tile));
            window.paint_quad(fill(square.intersect(&visible), alternate));
            x += tile * 2.;
        }
        row += 1;
        y += tile;
    }
}

pub(crate) struct Swipe {
    pub after: Arc<RenderImage>,
    pub divider: u8,
    pub focus: FocusHandle,
    pub set: SetPercent,
}

#[derive(IntoElement)]
struct Mat {
    surface: ImageSurface,
    swipe: Option<Swipe>,
}

pub(crate) fn comparison_mat(
    image: Arc<RenderImage>,
    label: String,
    swipe: Option<Swipe>,
    skin: Skin,
    presentation: Presentation,
) -> impl IntoElement {
    let dims = image.size(0);
    let surface = ImageSurface {
        presentation: Some(presentation),
        image,
        width: dims.width.0 as u32 - 2 * TEXTURE_BORDER,
        height: dims.height.0 as u32 - 2 * TEXTURE_BORDER,
        skin,
        fill: true,
        checker: true,
    };
    div()
        .id("comparison-mat")
        .role(Role::Image)
        .aria_label(label)
        .flex_1()
        .min_h_0()
        .p(SPACE_12)
        .bg(skin.base)
        .rounded(RADIUS_MD)
        .border_1()
        .border_color(skin.border)
        .child(Mat { surface, swipe })
}

/// Leave at least one pixel of the actual image beside the two strokes.
fn show_divider(divider: u8, width: Pixels, scale: f32) -> bool {
    (1..100).contains(&divider) && width >= SPACE_2 * 2. + px(1. / scale)
}

impl RenderOnce for Mat {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(Swipe {
            after,
            divider,
            focus,
            set,
        }) = self.swipe
        else {
            return self
                .surface
                .render_with(window, cx, paint_fitted)
                .into_any_element();
        };
        let (w, h, scale) = (
            self.surface.width,
            self.surface.height,
            window.scale_factor(),
        );
        let picture = self
            .surface
            .render_with(window, cx, move |surface, bounds, window| {
                let Some(dest) = fitted_bounds(w, h, bounds, window) else {
                    return true;
                };
                checker(dest, surface.skin, window);
                let x = window.pixel_snap(dest.left() + dest.size.width * (divider as f32 / 100.));
                let left = window.pixel_snap(dest.left());
                let right = window.pixel_snap(dest.right());
                let mut half = |image, left, right| {
                    let bounds =
                        Bounds::from_corners(point(left, dest.top()), point(right, dest.bottom()));
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        paint_texture(image, dest, window)
                    })
                };
                if x > left && !half(surface.image, left, x) || x < right && !half(after, x, right)
                {
                    return false;
                }
                if show_divider(divider, dest.size.width, scale) {
                    let line = |left| {
                        Bounds::new(point(left, dest.top()), size(SPACE_2, dest.size.height))
                            .intersect(&dest)
                    };
                    window.paint_quad(fill(line(x - SPACE_2), surface.skin.base));
                    window.paint_quad(fill(
                        line(x),
                        surface.skin.ink(Ink::Text, surface.skin.base),
                    ));
                }
                true
            });
        scrub(
            div()
                .id("swipe-surface")
                .debug_selector(|| "swipe-surface".into())
                .size_full()
                .child(picture),
            &focus,
            set,
            move |b, window| fitted_bounds(w, h, b, window).unwrap_or(b),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    #[gpui_kit::test]
    fn one_column_swipes_split_the_visible_pixel_not_the_unsnapped_margin(cx: &mut TestAppContext) {
        let cx = cx.add_empty_window();
        for scale in [1., 1.25, 2.] {
            cx.simulate_scale_factor_change(scale);
            cx.update(|w, _| {
                for width in [341., 342.] {
                    let mat = Bounds::new(point(px(249.), px(181.)), size(px(width), px(374.)));
                    let dest = fitted_bounds(1, 8190, mat, w).unwrap();
                    let edge = |t| w.pixel_snap(dest.left() + dest.size.width * t);
                    assert_eq!(edge(0.01), w.pixel_snap(dest.left()));
                    assert_eq!(edge(0.99), w.pixel_snap(dest.right()));
                    assert!(edge(0.01) < edge(0.99));
                    assert!((dest.center().x - mat.center().x).abs() * scale <= px(0.501));
                }
            });
        }
    }

    #[test]
    fn thin_fits_keep_a_device_pixel() {
        let bounds = Bounds::new(Point::default(), size(px(300.), px(240.)));
        for scale in [1., 1.25, 2.] {
            for (w, h) in [(1, 8192), (8192, 1)] {
                let dest = fitted(w, h, bounds, scale).unwrap();
                assert!(dest.size.width.min(dest.size.height) * scale >= px(1.));
                assert_eq!(dest.center(), bounds.center());
                for value in [1, 50, 99] {
                    assert_eq!(show_divider(value, dest.size.width, scale), w > 1);
                }
            }
        }
    }
}
