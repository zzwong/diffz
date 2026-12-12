//! File identities only. Folder disclosure and action glyphs stay masks.
use super::{ICON_SIZE_SMALL, RADIUS_SM, a11y::Control};
use crate::{icons::AppIcon, theme::Skin};
use diffz_core::domain::FileIconColor;
use gpui_kit::{prelude::*, *};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

/// The row owns the hitbox; the icon never adds a pointer target of its own.
#[derive(Clone)]
pub(crate) enum FileIcon {
    Mask,
    Artwork,
    OnHover(Rc<Cell<bool>>),
    OnCursor,
}

impl FileIcon {
    pub(crate) fn new(mode: FileIconColor, current: bool, cursor: bool) -> Self {
        match mode {
            FileIconColor::Never => Self::Mask,
            FileIconColor::Selected if cursor => Self::Mask,
            FileIconColor::Selected if !current => Self::OnHover(Rc::default()),
            FileIconColor::Always if cursor => Self::OnCursor,
            _ => Self::Artwork,
        }
    }

    pub(crate) fn row(&self, row: Stateful<Div>) -> AnyElement {
        match self {
            Self::OnHover(hover) => Control::new(row, true)
                .track_hover(hover.clone())
                .into_any_element(),
            _ => row.into_any_element(),
        }
    }

    fn colored(&self) -> bool {
        match self {
            Self::Mask => false,
            Self::OnHover(hover) => hover.get(),
            Self::Artwork | Self::OnCursor => true,
        }
    }

    pub(crate) fn draw(&self, icon: AppIcon, ink: Hsla, skin: Skin) -> impl IntoElement {
        let style = self.clone();
        canvas(
            |_, _, _| (),
            move |bounds, (), window, cx| {
                let path = icon.path();
                if style.colored() {
                    let bounds = window.pixel_snap_bounds(bounds);
                    let side =
                        (f32::from(bounds.size.width) * window.scale_factor()).round() as i32;
                    if let Some(image) = artwork(path, side, window, cx) {
                        // A blue mark can disappear on the solid blue cursor. Give the
                        // artwork its usual ground without moving the name or counts.
                        if matches!(style, Self::OnCursor) {
                            window.paint_quad(fill(bounds, skin.surface).corner_radii(RADIUS_SM));
                        }
                        if window
                            .paint_image(bounds, bounds, Default::default(), image, 0, false)
                            .is_ok()
                        {
                            return;
                        }
                    }
                }
                if window
                    .paint_svg(bounds, path.into(), None, Default::default(), ink, cx)
                    .is_err()
                {
                    let _ = window.paint_svg(
                        bounds,
                        AppIcon::File.path().into(),
                        None,
                        Default::default(),
                        ink,
                        cx,
                    );
                }
            },
        )
        .size(ICON_SIZE_SMALL)
        .flex_shrink_0()
    }
}

// Enough for the entire bundled set at several scales. The side limit also
// bounds retention if a display reports an implausibly large scale factor.
const CAPACITY: usize = 256;
const MAX_SIDE: i32 = 128;
type Key = (&'static str, i32);

#[derive(Default)]
struct Artwork {
    clock: u64,
    entries: HashMap<Key, (u64, Option<Arc<RenderImage>>)>,
}

// Cache hits must not notify global observers or clone the SVG renderer.
#[derive(Default)]
struct IconCache(RefCell<Artwork>);
impl Global for IconCache {}

impl Artwork {
    fn get(
        &mut self,
        key: Key,
        render: impl FnOnce() -> Option<Arc<RenderImage>>,
        retire: impl FnOnce(Arc<RenderImage>),
    ) -> Option<Arc<RenderImage>> {
        self.clock += 1;
        if let Some((used, image)) = self.entries.get_mut(&key) {
            *used = self.clock;
            return image.clone();
        }
        if self.entries.len() == CAPACITY {
            let oldest = *self
                .entries
                .iter()
                .min_by_key(|(_, (used, _))| used)
                .unwrap()
                .0;
            if let Some((_, Some(image))) = self.entries.remove(&oldest) {
                retire(image);
            }
        }
        // Remember parse failures too: a bad asset should not be retried every frame.
        let image = render();
        self.entries.insert(key, (self.clock, image.clone()));
        image
    }
}

fn artwork(
    path: &'static str,
    side: i32,
    window: &mut Window,
    cx: &mut App,
) -> Option<Arc<RenderImage>> {
    if !cx.has_global::<IconCache>() {
        cx.set_global(IconCache::default());
    }
    let mut retired = None;
    let image = cx.global::<IconCache>().0.borrow_mut().get(
        (path, side),
        || raster(&cx.svg_renderer(), AppIcon::bytes(path)?, side),
        |old| retired = Some(old),
    );
    if let Some(old) = retired {
        // Dropping the Arc alone leaves a tile in each window's atlas.
        cx.drop_image(old, Some(window));
    }
    image
}

fn raster(renderer: &SvgRenderer, bytes: &[u8], side: i32) -> Option<Arc<RenderImage>> {
    if !(1..=MAX_SIDE).contains(&side) {
        return None;
    }
    let svg = renderer.parse_svg(bytes).ok()?;
    let px = DevicePixels::from(side);
    // ExactSize skips intrinsic sizing and GPUI's 2x smoothing multiplier.
    // render_parsed converts premultiplied RGBA to straight BGRA for paint_image.
    renderer
        .render_parsed(&svg, SvgSize::ExactSize(size(px, px)))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons::Assets;
    use core::prelude::v1::test;

    #[test]
    fn selected_keeps_the_cursor_mask_even_on_the_current_or_hovered_file() {
        for current in [false, true] {
            for cursor in [false, true] {
                assert!(FileIcon::new(FileIconColor::Always, current, cursor).colored());
                assert!(!FileIcon::new(FileIconColor::Never, current, cursor).colored());
                let selected = FileIcon::new(FileIconColor::Selected, current, cursor);
                assert_eq!(selected.colored(), current && !cursor);
                if let FileIcon::OnHover(hover) = &selected {
                    hover.set(true);
                }
                assert_eq!(selected.colored(), !cursor);
            }
        }
    }

    #[test]
    fn exact_pixels_are_straight_bgra() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        let red = br#"<svg width='400' height='400' xmlns='http://www.w3.org/2000/svg'><rect width='400' height='400' fill='red' opacity='0.5'/></svg>"#;
        let image = raster(&renderer, red, 13).unwrap();
        let bytes = image.as_bytes(0).unwrap();
        assert_eq!(bytes.len(), 13 * 13 * 4);
        // GPUI unpremultiplies in f32 and truncates the final channel.
        assert!(matches!(&bytes[..4], [0, 0, 254..=255, 128]));
        for icon in AppIcon::ALL {
            let path = icon.path();
            if path.starts_with("icons/diffz/file") {
                for side in [13, 26] {
                    let image = raster(&renderer, AppIcon::bytes(path).unwrap(), side).unwrap();
                    let bytes = image.as_bytes(0).unwrap();
                    assert_eq!(bytes.len(), (side * side * 4) as usize);
                    assert!(bytes.as_chunks::<4>().0.iter().any(|p| p[3] != 0), "{path}");
                }
            }
        }
    }

    #[test]
    fn cache_shares_hits_separates_scales_and_retires_the_oldest_tile() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        let path = AppIcon::FilePython.path();
        let render = |side| raster(&renderer, AppIcon::bytes(path).unwrap(), side);
        let mut cache = Artwork::default();
        let first = cache.get((path, 13), || render(13), |_| panic!()).unwrap();
        let large = cache.get((path, 26), || render(26), |_| panic!()).unwrap();
        assert_ne!(first.id, large.id);
        assert!(Arc::ptr_eq(
            &first,
            &cache.get((path, 13), || panic!(), |_| panic!()).unwrap()
        ));
        let weak = Arc::downgrade(&large);
        drop(large);
        for n in 0..CAPACITY - 2 {
            cache.get(("other", n as i32), || None, |_| panic!());
        }
        let mut retired = None;
        cache.get((path, 20), || render(20), |old| retired = Some(old));
        assert!(Arc::ptr_eq(&retired.unwrap(), &weak.upgrade().unwrap()));
        assert!(weak.upgrade().is_none());
        assert_eq!(cache.entries.len(), CAPACITY);
        assert!(cache.entries.contains_key(&(path, 13)));
    }

    #[gpui_kit::test]
    fn the_first_paint_shares_one_raster_and_moving_displays_rasters_again(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::test::TestWindowExt;
        struct Pair;
        impl Render for Pair {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let skin = Skin::new(true);
                div().children(
                    ["src/a.rs", "tests/b.rs"].map(|path| {
                        FileIcon::Artwork.draw(AppIcon::for_path(path), skin.text, skin)
                    }),
                )
            }
        }
        let (_, cx) = cx.add_window_view(|_, _| Pair);
        let path = AppIcon::FileRust.path();
        let first = cx.update(|window, cx| {
            window.render_frame(cx);
            let cache = cx.global::<IconCache>().0.borrow();
            assert_eq!(cache.entries.len(), 1);
            assert_eq!(window.scale_factor(), 2.);
            cache.entries[&(path, 26)].1.as_ref().unwrap().id
        });
        cx.simulate_scale_factor_change(1.);
        cx.update(|window, cx| {
            window.render_frame(cx);
            let cache = cx.global::<IconCache>().0.borrow();
            assert_eq!(cache.entries.len(), 2);
            assert_eq!(cache.entries[&(path, 26)].1.as_ref().unwrap().id, first);
            assert_ne!(cache.entries[&(path, 13)].1.as_ref().unwrap().id, first);
        });
    }

    #[test]
    fn failed_rasters_stay_on_the_mask_path() {
        let renderer = SvgRenderer::new(Arc::new(Assets));
        let mut cache = Artwork::default();
        let key = ("broken", 13);
        assert!(
            cache
                .get(key, || raster(&renderer, b"bad svg", 13), |_| panic!())
                .is_none()
        );
        assert!(cache.get(key, || panic!(), |_| panic!()).is_none());
        assert!(
            raster(
                &renderer,
                AppIcon::bytes(AppIcon::File.path()).unwrap(),
                MAX_SIDE + 1
            )
            .is_none()
        );
    }
}
