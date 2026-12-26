//! Changed images in a local review: the file on screen is read and nothing else, a review
//! replaced while its images decode keeps none of them, and closing a review takes its images
//! out of the window's atlas.
mod comparison;
mod description;
use super::Workbench;
use crate::media::{ImageKey, ImageState};
use diffz_core::media::video as film;
use diffz_core::review_details::description::{
    Access, Failure, Source, VideoFailure, VideoPrompt, VideoRoute, VideoSource,
};
use diffz_core::{
    domain::*, export::ContextExport, patch::parse_patch, provider::*, registry::Registry,
    review::*, revisions::BlobRead,
};
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, TestAppContext, VisualTestContext, WindowOptions,
    test::TestWindowExt,
};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

mod playback;

const PNG: &[u8] = include_bytes!("../../gallery/before.png");
const TALL: &[u8] = include_bytes!("../../gallery/tall.png");
const JPEG: &[u8] = include_bytes!("../../gallery/after.jpg");
const GIF: &[u8] = include_bytes!("../../gallery/dusk.gif");
const WEBP: &[u8] = include_bytes!("../../gallery/night.webp");

#[derive(Default)]
struct Blobs {
    animation: Mutex<Option<Vec<u8>>>,
    projected_videos: Mutex<Vec<usize>>,
    discoveries: Mutex<usize>,
    videos: Mutex<Vec<usize>>,
    video_gate: Mutex<Option<VideoGate>>,
    clip: Option<Arc<dyn film::Clip>>,
    with_decoder: bool,
    unavailable: Mutex<Option<String>>,
    images: Mutex<Vec<Source>>,
    reads: Mutex<Vec<(String, Side)>>,
    hosted_reads: Mutex<Vec<Cancellation>>,
    refresh: Mutex<Option<Snapshot>>,
    /// Cancelled from inside the first read, as closing the review would.
    close_during_read: Mutex<Option<Cancellation>>,
}
struct VideoGate {
    started: std::sync::mpsc::Sender<Cancellation>,
    release: std::sync::mpsc::Receiver<()>,
}

impl WorkbenchServices for Blobs {
    fn providers(&self) -> Vec<Arc<dyn diffz_core::provider::ReviewRules>> {
        vec![Arc::new(diffz_adapters::github::GithubRules)]
    }
    fn open(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        panic!("a refresh must not open a saved review")
    }
    fn preview(&self, _: OpenRequest, _: Cancellation) -> Result<Opened, ServiceError> {
        Ok(Opened {
            snapshot: self
                .refresh
                .lock()
                .unwrap()
                .take()
                .expect("unexpected preview"),
            drafts: vec![],
            view: SavedView::default(),
        })
    }
    fn needs_video_discovery(&self, _: &Arc<Snapshot>, source: &VideoSource) -> bool {
        self.projected_videos.lock().unwrap().push(source.offset());
        self.with_decoder && *self.discoveries.lock().unwrap() == 0
    }
    fn discover_video_decoder(&self, _: &Cancellation) -> Option<Arc<dyn film::Decoder>> {
        *self.discoveries.lock().unwrap() += 1;
        None
    }
    fn video_prompt(&self, snapshot: &Arc<Snapshot>, source: &VideoSource) -> Option<VideoPrompt> {
        if *self.discoveries.lock().unwrap() == 0 {
            return None;
        }
        (self.with_decoder && source.address(snapshot)?.ends_with(".mp4")).then(|| VideoPrompt {
            source: source.clone(),
            route: VideoRoute {
                host: "github.com",
                redirects: &[
                    "private-user-images.githubusercontent.com",
                    "user-images.githubusercontent.com",
                ],
            },
        })
    }
    fn read_video_poster(
        &self,
        snapshot: &Arc<Snapshot>,
        source: &VideoSource,
        prompt: VideoPrompt,
        cancel: Cancellation,
    ) -> Result<film::Poster, VideoFailure> {
        assert!(!cancel.cancelled());
        assert!(self.video_prompt(snapshot, source) == Some(prompt));
        self.videos.lock().unwrap().push(source.offset());
        if let Some(gate) = self.video_gate.lock().unwrap().take() {
            gate.started.send(cancel).unwrap();
            gate.release.recv().unwrap();
        }
        let name = source
            .address(snapshot)
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap();
        if name == "unsupported.mp4" {
            return Err(VideoFailure::Preview(film::Failure::Unsupported));
        }
        struct Timed(usize, &'static [u32]);
        impl film::Clip for Timed {
            fn source_capacity(&self) -> usize {
                self.0
            }
            fn boundaries_ms(&self) -> &[u32] {
                self.1
            }
            fn open(self: Arc<Self>) -> Box<dyn film::Playback> {
                panic!("poster started playback")
            }
        }
        let timed = match name {
            "capacity.mp4" => Timed(film::INPUT_LIMIT + 1, &[0, 250]),
            "short.mp4" => Timed(1, &[0]),
            "long.mp4" => Timed(1, &[0; 302]),
            _ => Timed(film::INPUT_LIMIT, &[0, 250]),
        };
        let clip = self
            .clip
            .clone()
            .or_else(|| (source.number() == 1).then(|| Arc::new(timed) as Arc<dyn film::Clip>));
        Ok(film::Poster {
            clip,
            bgra: vec![255; film::FRAME_BYTES - usize::from(name == "pixels.mp4")]
                .into_boxed_slice(),
        })
    }
    fn description_access(&self, snapshot: &Arc<Snapshot>, source: &Source) -> Access {
        let address = source.address(snapshot).unwrap();
        let host = address
            .strip_prefix("https://")
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        if host == "localhost" {
            Access::Blocked
        } else if host != "example.org" {
            Access::Load {
                host: host.into(),
                source: source.clone(),
            }
        } else {
            Access::Attachment
        }
    }
    fn read_description_image(
        &self,
        snapshot: &Arc<Snapshot>,
        source: &Source,
        prompt: Option<Access>,
        cancel: Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        let access = self.description_access(snapshot, source);
        assert_eq!(
            prompt,
            matches!(access, Access::Load { .. }).then_some(access)
        );
        assert!(!cancel.cancelled());
        self.images.lock().unwrap().push(source.clone());
        let dimensions = match source.address(snapshot).unwrap().rsplit('/').next() {
            Some("refused") => return Err(Failure::Redirect),
            Some("wide") => (8192, 32),
            Some("tall") => (32, 8192),
            Some("apng") => return Ok(playback::apng(Side::Left, 300, 200)),
            Some("reduced-apng") => return Ok(playback::apng(Side::Left, 320, 9000)),
            Some("reduced") => return Ok(TALL.to_vec()),
            Some("gif") => return Ok(GIF.to_vec()),
            _ => return Ok(PNG.to_vec()),
        };
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(dimensions.0, dimensions.1)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        Ok(png.into_inner())
    }
    fn read_blob(
        &self,
        s: &Snapshot,
        file: &FileId,
        side: Side,
        cap: u64,
        cancel: Cancellation,
    ) -> BlobRead {
        assert_eq!(cap, 16 * 1024 * 1024);
        let path = s.file(file).unwrap().display_path();
        self.reads.lock().unwrap().push((path.clone(), side));
        if s.remote.is_some() {
            self.hosted_reads.lock().unwrap().push(cancel);
            if s.file(file).unwrap().is_empty_on(side) {
                return BlobRead::Bytes(vec![]);
            }
        }
        if path == "wide.jpg" {
            use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
            let mut bytes = Vec::new();
            JpegEncoder::new(&mut bytes)
                .write_image(&vec![128; 10000 * 1100], 10000, 1100, ExtendedColorType::L8)
                .unwrap();
            return BlobRead::Bytes(bytes);
        }
        if path == "portrait.png" && side == Side::Left {
            use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
            let mut bytes = Vec::new();
            PngEncoder::new(&mut bytes)
                .write_image(&vec![128; 360 * 1050], 360, 1050, ExtendedColorType::L8)
                .unwrap();
            return BlobRead::Bytes(bytes);
        }
        if let Some(cancel) = self.close_during_read.lock().unwrap().take() {
            cancel.cancel();
        }
        if let Some(reason) = self.unavailable.lock().unwrap().take() {
            return BlobRead::Unavailable(reason);
        }
        if side == Side::Left
            && let Some(bytes) = self.animation.lock().unwrap().as_ref()
        {
            return BlobRead::Bytes(bytes.clone());
        }
        let bytes = match (s.title.as_str(), side) {
            ("oversized", _) if path == "shot-0.png" => {
                return BlobRead::TooLarge { bytes: cap + 1 };
            }
            ("webp before", Side::Left) | ("webp after", Side::Right) => {
                use image::{ExtendedColorType, ImageEncoder, codecs::webp::WebPEncoder};
                // A tall predictor stream that needs the grouped workspace bound.
                let pixels: Vec<_> = (0..320 * 1600).map(|i| (i ^ (i / 320)) as u8).collect();
                let mut bytes = Vec::new();
                WebPEncoder::new_lossless(&mut bytes)
                    .write_image(&pixels, 320, 1600, ExtendedColorType::L8)
                    .unwrap();
                assert!(bytes.len() > 2048);
                return BlobRead::Bytes(bytes);
            }
            ("webp before" | "webp after", _) => b"RIFF\0\0\0\0WEBP",
            ("blend", _) => {
                use image::ImageEncoder;
                let mut bytes = Vec::new();
                let gray = if side == Side::Left { 0 } else { 100 };
                image::codecs::png::PngEncoder::new(&mut bytes)
                    .write_image(
                        &vec![gray; 320 * 200],
                        320,
                        200,
                        image::ExtendedColorType::L8,
                    )
                    .unwrap();
                return BlobRead::Bytes(bytes);
            }
            ("first" | "oversized", _) | ("mode", Side::Left) => PNG,
            ("refused before", Side::Left) | ("refused after", Side::Right) => {
                &TALL[..TALL.len() - 1]
            }
            ("failed before", Side::Left) | ("failed after", Side::Right) => {
                return BlobRead::Unavailable("Could not read this file.".into());
            }
            ("tall" | "refused before" | "refused after" | "failed before" | "failed after", _) => {
                TALL
            }
            ("damaged", Side::Left) => &TALL[..24],
            ("damaged", Side::Right) => &TALL[..TALL.len() - 1],
            ("denied", _) => {
                return BlobRead::Unavailable(match side {
                    Side::Left => "GitHub denied access to this image.".into(),
                    Side::Right => "GitHub could not find this image at this revision.".into(),
                });
            }
            ("metadata", Side::Left) => {
                return BlobRead::Unavailable("GitHub could not return the image.".into());
            }
            ("growing" | "shrinking", _) => {
                use image::ImageEncoder;
                let full = (s.title == "growing") == (side == Side::Left);
                let height = if full { 8000 } else { 8400 };
                let mut bytes = Vec::new();
                image::codecs::png::PngEncoder::new(&mut bytes)
                    .write_image(
                        &vec![128; 1200 * height as usize],
                        1200,
                        height,
                        image::ExtendedColorType::L8,
                    )
                    .unwrap();
                return BlobRead::Bytes(bytes);
            }
            ("tall full size", _) => {
                use image::ImageEncoder;
                let mut out = Vec::new();
                image::codecs::png::PngEncoder::new(&mut out)
                    .write_image(
                        &vec![0; 600 * 1600 * 4],
                        600,
                        1600,
                        image::ExtendedColorType::Rgba8,
                    )
                    .unwrap();
                return BlobRead::Bytes(out);
            }
            ("mixed", Side::Left) if s.file(file).unwrap().display_path() == "shot-1.png" => {
                return BlobRead::Missing;
            }
            ("unequal", Side::Left) | ("mixed", _) => PNG,
            ("apng", _) => return BlobRead::Bytes(playback::apng(side, 300, 200)),
            ("tall apng", _) => return BlobRead::Bytes(playback::apng(side, 320, 9000)),
            ("stills", Side::Left) => GIF,
            ("stills", Side::Right) => WEBP,
            _ => JPEG,
        };
        BlobRead::Bytes(bytes.to_vec())
    }
    fn save_draft(&self, _: Draft) -> Result<u64, ServiceError> {
        panic!("unexpected write")
    }
    fn discard_draft(&self, _: DraftId, _: u64) -> Result<(), ServiceError> {
        panic!("unexpected discard")
    }
    fn save_view(&self, _: &SnapshotId, _: SavedView) -> Result<(), ServiceError> {
        Ok(())
    }
    fn recent(&self) -> Result<Vec<RecentSession>, ServiceError> {
        Ok(vec![])
    }
    fn prepare(
        &self,
        _: &SnapshotId,
        _: Vec<Draft>,
        _: Verdict,
        _: String,
    ) -> Result<PreparedReview, ServiceError> {
        panic!("unexpected prepare")
    }
    fn publish(&self, _: PreparedReview) -> Result<OutboxEntry, ServiceError> {
        panic!("unexpected publish")
    }
    fn outbox(&self) -> Result<Vec<OutboxEntry>, ServiceError> {
        Ok(vec![])
    }
    fn reconcile(&self, _: OperationId) -> Result<OutboxEntry, ServiceError> {
        panic!("unexpected reconcile")
    }
    fn export(&self, _: ContextExport, _: PathBuf) -> Result<(), ServiceError> {
        panic!("unexpected export")
    }
    fn writes_enabled(&self) -> bool {
        false
    }
    fn fresh_id(&self) -> String {
        "blobs".into()
    }
}

fn workbench(cx: &mut TestAppContext, blobs: Arc<Blobs>) -> (AnyWindowHandle, Entity<Workbench>) {
    cx.update(gpui_kit::init);
    crate::test_support::open_window(cx, WindowOptions::default(), |window, cx| {
        cx.new(|cx| Workbench::new(blobs, Arc::new(Registry::default()), None, None, window, cx))
    })
}

/// A local review of changed binary files at `paths`.
fn local(title: &str, paths: &[String]) -> Opened {
    let mut patch = String::new();
    for path in paths {
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\nBinary files a/{path} and b/{path} differ\n"
        ));
    }
    local_patch(title, &patch)
}

/// A local review of the files `patch` lists.
fn local_patch(title: &str, patch: &str) -> Opened {
    let report = parse_patch(patch.as_bytes(), Default::default()).unwrap();
    let mut snapshot = Snapshot::new(title.into(), report, None, vec![]);
    snapshot.local = Some(LocalRepository {
        root: "/var/empty/repo".into(),
        capture: LocalCapture::Compare,
        base: None,
    });
    Opened {
        snapshot,
        drafts: vec![],
        view: SavedView::default(),
    }
}

/// A local review of one binary file that was added.
fn added(path: &str) -> Opened {
    local_patch(
        "added",
        &format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\nindex 0000000..2222222\nBinary files /dev/null and b/{path} differ\n"
        ),
    )
}

fn names(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}-{i}.png")).collect()
}

fn selected_file(app: &Workbench) -> FileId {
    app.viewport.as_ref().unwrap().borrow().file.clone()
}

fn viewer_sides(app: &Workbench) -> (Side, Side) {
    let Some(crate::media::ViewerAt::File { file, side, from }) = &app.media.viewer else {
        panic!("expected a file viewer");
    };
    assert_eq!(file, &selected_file(app));
    (*side, *from)
}

fn key(app: &Workbench, side: Side) -> ImageKey {
    ImageKey::File {
        file: selected_file(app),
        side,
    }
}

#[gpui_kit::test]
fn showing_an_image_file_reads_its_two_sides_and_draws_them(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(local("first", &names("shot", 3)), vec![], cx);
            assert!(
                blobs.reads.lock().unwrap().is_empty(),
                "install reads nothing"
            );
        });
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let app = workbench.read(cx);
        let mut reads = blobs.reads.lock().unwrap().clone();
        reads.sort_by_key(|(path, side)| (path.clone(), *side == Side::Right));
        assert_eq!(
            reads,
            [
                ("shot-0.png".to_string(), Side::Left),
                ("shot-0.png".to_string(), Side::Right)
            ],
            "only the file on screen is read"
        );
        let store = app.media.store.as_ref().unwrap();
        for side in [Side::Left, Side::Right] {
            let Some(ImageState::Ready(ready)) = store.state(&key(app, side)) else {
                panic!("side {side:?} is not drawn");
            };
            assert_eq!((ready.facts.width, ready.facts.height), (320, 200));
            assert_eq!(ready.bytes, PNG.len() as u64);
            assert!(window.has_image_atlas_entry(&ready.image), "painted");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn only_the_current_file_starts_reading_when_decode_slots_open(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    let permits = cx.update(crate::media::hold_decode_slots);
    let review = local(
        "stills",
        &[
            "first.gif".into(),
            "second.webp".into(),
            "third.png".into(),
            "other.bin".into(),
        ],
    );
    let first = review.snapshot.patch.files[0].id.clone();
    let second = review.snapshot.patch.files[1].id.clone();
    let third = review.snapshot.patch.files[2].id.clone();
    let binary = review.snapshot.patch.files[3].id.clone();
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| app.install(review, vec![], cx));
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    let select = |cx: &mut TestAppContext, id| {
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| app.select_file(id, cx));
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
    };
    workbench.read_with(cx, |app, _| {
        assert_eq!(app.media.store.as_ref().unwrap().in_flight(), 2);
        assert_eq!(
            key(app, Side::Left),
            ImageKey::File {
                file: first.clone(),
                side: Side::Left
            }
        );
    });
    select(cx, second);
    assert!(blobs.reads.lock().unwrap().is_empty());
    drop(permits);
    cx.run_until_parked();
    let check_pair = |cx: &mut TestAppContext, path: &str| {
        let mut reads = std::mem::take(&mut *blobs.reads.lock().unwrap());
        reads.sort_by_key(|(_, side)| *side == Side::Right);
        assert_eq!(
            reads,
            [
                (path.to_owned(), Side::Left),
                (path.to_owned(), Side::Right)
            ]
        );
        workbench.read_with(cx, |app, _| {
            let store = app.media.store.as_ref().unwrap();
            assert_eq!(store.in_flight(), 0);
            for side in [Side::Left, Side::Right] {
                assert!(store.ready(&key(app, side)).is_some());
            }
        });
    };
    check_pair(cx, "second.webp");
    select(cx, first);
    check_pair(cx, "first.gif");

    // A non-image never asks the store to show its sides.
    let permits = cx.update(crate::media::hold_decode_slots);
    select(cx, third);
    select(cx, binary);
    drop(permits);
    cx.run_until_parked();
    assert!(blobs.reads.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn animations_hold_one_texture_per_side_until_the_review_closes(cx: &mut TestAppContext) {
    use diffz_core::media::ImageFormat;
    let (window, workbench) = workbench(cx, Arc::new(Blobs::default()));
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(local("stills", &["ridge.gif".into()]), vec![], cx);
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let app = workbench.read(cx);
        let store = app.media.store.as_ref().unwrap();
        let mut images = Vec::new();
        for (side, format, bytes) in [
            (Side::Left, ImageFormat::Gif, GIF),
            (Side::Right, ImageFormat::WebP, WEBP),
        ] {
            let state = store.state(&key(app, side)).unwrap();
            let ImageState::Ready(ready) = state else {
                panic!("missing side {side:?}")
            };
            assert_eq!(ready.facts.format, format);
            assert_eq!(ready.bytes, bytes.len() as u64);
            assert!(ready.animated);
            assert!(
                crate::media::a11y_label(crate::media::media_side(side), "ridge.gif", state)
                    .contains("animation, first frame only")
            );
            assert_eq!(ready.image.frame_count(), 1);
            assert!(window.has_image_atlas_entry(&ready.image));
            images.push(ready.image.clone());
        }
        assert_eq!(store.retained(), 2 * crate::design::texture_bytes(240, 135));
        workbench.update(cx, |app, cx| app.install(local("next", &[]), vec![], cx));
        window.render_frame(cx);
        for image in images {
            assert!(!window.has_image_atlas_entry(&image));
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn image_cards_use_the_clamped_tree_width_on_the_first_resized_frame(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};

    let (window, view) = workbench(cx, Arc::new(Blobs::default()));
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(1360.), px(900.)));
    visual.update(|window, cx| {
        view.update(cx, |app, cx| {
            app.install(local("changed", &names("shot", 1)), vec![], cx);
            app.files_visible = true;
            app.inspector_visible = false;
            app.preferred_widths.files = 612.;
        });
        window.render_frame(cx);
    });
    // Keeping the old 612 px tree for even one frame would stack the cards at 1000 px.
    for (width, tree, stacked) in [(1000., 450., false), (900., 405., true)] {
        visual.simulate_resize(size(px(width), px(620.)));
        // The test platform draws during resize. Another render would hide a stale layout.
        visual.update(|_, cx| assert_eq!(view.read(cx).files_width, tree));
        let before = visual.debug_bounds("media-mat-before").unwrap();
        let after = visual.debug_bounds("media-mat-after").unwrap();
        if stacked {
            assert!(after.top() >= before.bottom());
        } else {
            assert_eq!(before.top(), after.top());
            assert!(after.left() >= before.right());
        }
    }
}

#[gpui_kit::test]
fn the_after_mat_sits_at_one_height_for_a_changed_and_an_added_image(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs);
    let mut tops = Vec::new();
    for review in [local("changed", &names("shot", 1)), added("shot-0.png")] {
        cx.update_window(window, |_, _, cx| {
            workbench.update(cx, |app, cx| app.install(review, vec![], cx));
        })
        .unwrap();
        for loaded in [false, true] {
            cx.update_window(window, |_, window, cx| window.render_frame(cx))
                .unwrap();
            if loaded {
                cx.run_until_parked();
                cx.update_window(window, |_, window, cx| window.render_frame(cx))
                    .unwrap();
            }
            let mut visual = VisualTestContext::from_window(window, cx);
            let mat = visual
                .debug_bounds("media-mat-after")
                .expect("the After card has a mat");
            tops.push(mat.origin.y);
        }
    }
    assert!(
        tops.windows(2).all(|pair| pair[0] == pair[1]),
        "the mat moved between states: {tops:?}"
    );
}

#[gpui_kit::test]
fn a_decode_that_lands_after_the_review_was_replaced_is_dropped(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(local("first", &names("old", 1)), vec![], cx)
        });
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    // Run single tasks until a read and its decode are done but before the result reaches
    // the window, then open another review of the same path.
    while blobs.reads.lock().unwrap().is_empty() {
        assert!(cx.executor().tick(), "the decode stalled");
    }
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            let store = app.media.store.as_ref().unwrap();
            let pending = [Side::Left, Side::Right]
                .into_iter()
                .filter(|side| matches!(store.state(&key(app, *side)), Some(ImageState::Pending)))
                .count();
            assert!(pending > 0, "a result is still on its way");
            app.install(local("second", &names("old", 1)), vec![], cx);
        });
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        let store = app.media.store.as_ref().expect("the new review was drawn");
        for side in [Side::Left, Side::Right] {
            let Some(ImageState::Ready(ready)) = store.state(&key(app, side)) else {
                panic!("the new review's {side:?} side is not drawn");
            };
            assert_eq!(
                (ready.facts.width, ready.facts.height),
                (384, 240),
                "no image of the old review arrived"
            );
        }
        assert_eq!(app.media.live(), 2);
    })
    .unwrap();
}

#[gpui_kit::test]
fn a_side_cancelled_during_its_read_is_never_decoded(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.install(local("first", &names("old", 1)), vec![], cx)
        });
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let app = workbench.read(cx);
        let cancel = app.media.store.as_ref().unwrap().cancellation().clone();
        *blobs.close_during_read.lock().unwrap() = Some(cancel);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, _, cx| {
        let app = workbench.read(cx);
        let store = app.media.store.as_ref().unwrap();
        assert_eq!(store.live(), 0, "nothing was decoded");
        for side in [Side::Left, Side::Right] {
            assert!(
                store.state(&key(app, side)).is_none(),
                "the cancelled {side:?} side leaves no state behind"
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn fifty_image_files_and_back_stay_in_the_limit_and_closing_empties_the_atlas(
    cx: &mut TestAppContext,
) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    let one = crate::design::texture_bytes(320, 200);
    let limit = one * 6;
    let files = names("shot", 50);
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| {
            app.media.limit = limit;
            app.install(local("fifty", &files), vec![], cx);
        });
    })
    .unwrap();
    let ids: Vec<FileId> = cx
        .update_window(window, |_, _, cx| {
            let app = workbench.read(cx);
            let snapshot = &app.active.as_ref().unwrap().snapshot;
            snapshot.patch.files.iter().map(|f| f.id.clone()).collect()
        })
        .unwrap();
    let mut seen = Vec::new();
    for id in ids.iter().chain(ids.iter().rev()) {
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| app.select_file(id.clone(), cx));
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let app = workbench.read(cx);
            let store = app.media.store.as_ref().unwrap();
            assert!(
                store.retained() <= limit,
                "{} over {limit}",
                store.retained()
            );
            assert!(store.live() <= 6, "{} live", store.live());
            for side in [Side::Left, Side::Right] {
                if let Some(ready) = store.ready(&key(app, side)) {
                    seen.push(ready.image.clone());
                }
            }
        })
        .unwrap();
    }
    assert_eq!(seen.len(), 200, "every side was drawn on its way past");
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(local("next", &names("text", 0)), vec![], cx)
        });
        assert_eq!(workbench.read(cx).media.live(), 0);
        window.render_frame(cx);
        for image in &seen {
            assert!(
                !window.has_image_atlas_entry(image),
                "released from the atlas"
            );
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_keyboard_opens_switches_and_closes_the_viewer(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs);
    cx.update(crate::commands::bind);
    cx.update_window(window, |_, window, cx| {
        window.activate_window();
        workbench.update(cx, |app, cx| {
            app.install(local("first", &names("shot", 1)), vec![], cx)
        });
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    let cx = &mut gpui_kit::VisualTestContext::from_window(window, cx);
    cx.update(|window, cx| {
        window.render_frame(cx);
        let focus = workbench.read(cx).media.card_focus(Side::Left).clone();
        focus.focus(window, cx);
    });
    enter(cx);
    let viewer = |cx: &mut gpui_kit::VisualTestContext| {
        cx.update(|_, cx| {
            workbench.read(cx).media.viewer.as_ref().map(|at| match at {
                crate::media::ViewerAt::File { side, .. } => *side,
                _ => panic!("expected a file viewer"),
            })
        })
    };
    assert_eq!(viewer(cx), Some(Side::Left), "Enter on a card opens it");
    cx.simulate_keystrokes("right");
    assert_eq!(viewer(cx), Some(Side::Right));
    cx.simulate_keystrokes("left");
    assert_eq!(viewer(cx), Some(Side::Left));
    cx.simulate_keystrokes("escape");
    assert_eq!(viewer(cx), None, "Esc closes the viewer");
    cx.update(|window, cx| {
        let focus = workbench.read(cx).media.card_focus(Side::Left).clone();
        assert!(focus.is_focused(window), "focus is back on the card");
    });
    enter(cx);
    assert_eq!(viewer(cx), Some(Side::Left));
    for is_held in [false, true, true] {
        cx.simulate_event(gpui_kit::KeyDownEvent {
            keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
            is_held,
            prefer_character_input: false,
        });
        cx.update(|window, cx| window.render_frame(cx));
        assert_eq!(viewer(cx), None);
    }
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
    });
    assert_eq!(viewer(cx), None, "a held dismissal cannot reopen the card");
    // A panel opened from the viewer would sit hidden under it, so the viewer closes first.
    enter(cx);
    assert_eq!(viewer(cx), Some(Side::Left));
    cx.update(|window, cx| {
        workbench.update(cx, |app, cx| {
            app.command(crate::commands::Command::Palette, window, cx)
        })
    });
    assert_eq!(viewer(cx), None, "the palette closes the viewer");
    cx.update(|_, cx| assert!(workbench.read(cx).panel == super::Panel::Palette));
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        let app = workbench.read(cx);
        assert!(
            app.panel == super::Panel::None,
            "one Esc closes the palette"
        );
        assert!(app.media.card_focus(Side::Left).is_focused(window));
    });
}

#[gpui_kit::test]
fn stacked_cards_show_the_focused_opener_on_tab_and_escape(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (window, workbench) = workbench(cx, Arc::new(Blobs::default()));
    cx.update(crate::commands::bind);
    let cx = &mut VisualTestContext::from_window(window, cx);
    cx.simulate_window_resize(window, size(px(900.), px(620.)));
    cx.update(|window, cx| {
        window.activate_window();
        workbench.update(cx, |app, cx| {
            app.install(local("tall", &names("shot", 1)), vec![], cx);
            app.preferred_widths.files = 405.;
        });
        window.render_frame(cx);
    });
    cx.run_until_parked();
    let (scroll, after) = workbench.read_with(cx, |app, _| {
        (
            app.media.compare_scroll.clone(),
            app.media.card_focus(Side::Right).clone(),
        )
    });
    let visible = |cx: &mut VisualTestContext, selector| {
        cx.update(|window, cx| window.render_frame(cx));
        let card = cx.debug_bounds(selector).unwrap();
        let viewport = scroll.bounds();
        card.top() > viewport.top() && card.bottom() < viewport.bottom()
    };
    cx.update(|window, cx| {
        window.render_frame(cx);
        let focus = workbench.read(cx).media.card_focus(Side::Left).clone();
        focus.focus(window, cx);
    });
    assert!(visible(cx, "media-card-before"));
    assert!(!visible(cx, "media-card-after"));
    let check_reveal = |cx: &mut VisualTestContext| {
        cx.update(|window, cx| {
            assert!(after.is_focused(window));
            assert!(
                window.simulate_next_frame(cx) > 0,
                "scrolling must schedule a repaint"
            );
        });
        assert!(visible(cx, "media-card-after"));
    };
    cx.simulate_keystrokes("tab");
    check_reveal(cx);
    enter(cx);
    assert_eq!(
        workbench.read_with(cx, |app, _| viewer_sides(app).0),
        Side::Right
    );
    scroll.set_offset(Default::default());
    assert!(!visible(cx, "media-card-after"));
    cx.simulate_keystrokes("escape");
    assert!(workbench.read_with(cx, |app, _| app.media.viewer.is_none()));
    check_reveal(cx);
    cx.simulate_keystrokes("shift-tab");
    assert!(
        visible(cx, "media-card-before"),
        "Shift-Tab must reveal Before"
    );

    // The viewer may outlive the layout in which the user opened it.
    cx.simulate_window_resize(window, size(px(1100.), px(620.)));
    cx.simulate_keystrokes("tab");
    assert!(visible(cx, "media-card-before") && visible(cx, "media-card-after"));
    enter(cx);
    assert_eq!(
        workbench.read_with(cx, |app, _| viewer_sides(app).1),
        Side::Right
    );
    cx.simulate_window_resize(window, size(px(900.), px(620.)));
    assert!(!visible(cx, "media-card-after"));
    cx.simulate_keystrokes("escape");
    check_reveal(cx);
}

// A focused element clicks when Enter comes back up.
fn enter(cx: &mut VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
    });
}

#[gpui_kit::test]
fn stacked_notices_reveal_and_activate_copy_path_on_either_side(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (window, workbench) = workbench(cx, Arc::new(Blobs::default()));
    cx.update(crate::commands::bind);
    let cx = &mut VisualTestContext::from_window(window, cx);
    for (side, opener, key, selector, height, titles) in [
        (
            Side::Right,
            Side::Left,
            "tab",
            "image-side-1-copy-path",
            620.,
            ["refused after", "failed after"],
        ),
        (
            Side::Left,
            Side::Right,
            "shift-tab",
            "image-side-0-copy-path",
            520.,
            ["refused before", "failed before"],
        ),
    ] {
        for title in titles {
            cx.simulate_window_resize(window, size(px(900.), px(height)));
            let path = format!("{}.png", title.replace(' ', "-"));
            cx.update(|window, cx| {
                window.activate_window();
                workbench.update(cx, |app, cx| {
                    app.install(local(title, std::slice::from_ref(&path)), vec![], cx);
                    app.preferred_widths.files = 405.;
                });
                window.render_frame(cx);
            });
            cx.run_until_parked();
            let scroll = cx.update(|window, cx| {
                window.render_frame(cx);
                let app = workbench.read(cx);
                let focus = app.media.card_focus(opener).clone();
                let scroll = app.media.compare_scroll.clone();
                focus.focus(window, cx);
                // Paint the focus reveal before pressing the opener.
                window.render_frame(cx);
                window.simulate_next_frame(cx);
                window.render_frame(cx);
                scroll
            });
            enter(cx);
            assert_eq!(
                workbench.read_with(cx, |app, _| viewer_sides(app).0),
                opener
            );
            cx.simulate_keystrokes("escape");
            cx.update(|window, cx| window.render_frame(cx));
            let viewport = scroll.bounds();
            let hidden = cx.debug_bounds(selector).unwrap();
            assert_ne!(
                hidden.intersect(&viewport),
                hidden,
                "{title}: initially clipped"
            );
            cx.simulate_keystrokes(key);
            cx.update(|window, cx| {
                assert!(
                    workbench.read(cx).media.card_focus(side).is_focused(window),
                    "{title}"
                );
                assert!(window.simulate_next_frame(cx) > 0, "{title}: repaint");
                window.render_frame(cx);
            });
            let button = cx.debug_bounds(selector).unwrap();
            assert!(!button.is_empty());
            let ring = button.dilate(px(3.));
            assert_eq!(ring.intersect(&viewport), ring, "{title}");
            enter(cx);
            cx.update(|_, cx| {
                assert_eq!(
                    cx.read_from_clipboard().and_then(|item| item.text()),
                    Some(path)
                );
                assert!(workbench.read(cx).media.viewer.is_none());
            });
        }
    }
}

#[gpui_kit::test]
fn a_narrow_pr_keeps_the_mode_and_gives_the_size_change_its_own_line(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (window, workbench) = workbench(cx, Arc::new(Blobs::default()));
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(1100.), px(620.)));
    for title in ["mode", "metadata"] {
        let mut snapshot = crate::media::tests::hosted(&["dusk.png"]);
        snapshot.patch.files[0].new_mode = Some("100755".into());
        let mut snapshot = Snapshot::new(title.into(), snapshot.patch, snapshot.remote, vec![]);
        let file = &mut snapshot.patch.files[0];
        file.image_proof = Some(diffz_core::patch::ImageProof::new(
            &snapshot.id,
            &file.id,
            false,
            None,
        ));
        visual.update(|window, cx| {
            workbench.update(cx, |app, cx| {
                app.install(
                    Opened {
                        snapshot,
                        drafts: vec![],
                        view: SavedView::default(),
                    },
                    vec![],
                    cx,
                );
                app.files_visible = true;
                app.preferred_widths.files = 368.;
                app.inspector_visible = true;
                app.preferred_widths.overview = 400.;
            });
            window.render_frame(cx);
        });
        visual.run_until_parked();
        click_load(&mut visual);
        visual.update(|window, cx| window.render_frame(cx));
        let mode = visual
            .debug_bounds("The file mode changed (100644 → 100755).")
            .expect("mode is visible even if a side fails");
        // The inspector allocation includes the right edge. The left hairline
        // and the two content insets come out of the remaining 332 px.
        assert_eq!(mode.size.width, px(332. - 1. - 32.));
        let bytes = visual.debug_bounds("Size change: +3.3 KB");
        if title == "mode" {
            let dims = visual
                .debug_bounds("Dimensions changed: 320 × 200 → 384 × 240")
                .unwrap();
            let bytes = bytes.expect("the byte count has a separate caption");
            let mat = visual.debug_bounds("media-mat-before").unwrap();
            assert!(mode.bottom() <= dims.top() && dims.bottom() <= bytes.top());
            assert!(bytes.bottom() <= mat.top() && bytes.size.width == mode.size.width);
        } else {
            assert!(bytes.is_none());
            visual.update(|_, cx| {
                let app = workbench.read(cx);
                let before = app
                    .media
                    .store
                    .as_ref()
                    .unwrap()
                    .state(&key(app, Side::Left))
                    .unwrap();
                assert!(matches!(before, ImageState::Failed(_)));
                assert!(crate::media::facts_line(before).is_none());
            });
        }
    }
}

fn assert_after_action_visible(cx: &mut VisualTestContext, workbench: &Entity<Workbench>) {
    use gpui_kit::px;
    let scroll = cx.update(|window, cx| {
        window.render_frame(cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        let media = &workbench.read(cx).media;
        assert!(media.after_focus.is_focused(window));
        media.compare_scroll.clone()
    });
    let button = cx.debug_bounds("image-side-1-copy-path").unwrap();
    assert!(!button.is_empty());
    let ring = button.dilate(px(3.));
    let viewport = scroll.bounds();
    assert_eq!(ring.intersect(&viewport), ring, "viewport: {viewport:?}");
}

#[gpui_kit::test]
fn after_action_stays_visible_when_cards_stack_but_wheel_scroll_wins(cx: &mut TestAppContext) {
    use gpui_kit::{ScrollDelta, ScrollEvent, point, px, size};
    let (window, workbench) = workbench(cx, Arc::new(Blobs::default()));
    cx.update(crate::commands::bind);
    let cx = &mut VisualTestContext::from_window(window, cx);
    cx.simulate_window_resize(window, size(px(900.), px(520.)));
    cx.update(|window, cx| {
        window.activate_window();
        workbench.update(cx, |app, cx| {
            app.install(local("refused after", &names("shot", 1)), vec![], cx);
        });
        window.render_frame(cx);
    });
    cx.run_until_parked();
    let scroll = cx.update(|window, cx| {
        window.render_frame(cx);
        let media = &workbench.read(cx).media;
        let scroll = media.compare_scroll.clone();
        media.before_focus.clone().focus(window, cx);
        scroll
    });
    enter(cx);
    assert!(workbench.read_with(cx, |app, _| app.media.viewer.is_some()));
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| assert!(workbench.read(cx).media.before_focus.is_focused(window)));
    cx.simulate_keystrokes("tab");
    assert_after_action_visible(cx, &workbench);
    let before = |cx: &mut VisualTestContext| cx.debug_bounds("media-card-before").unwrap();
    let after = |cx: &mut VisualTestContext| cx.debug_bounds("media-card-after").unwrap();
    assert_eq!(before(cx).top(), after(cx).top());
    cx.simulate_window_resize(window, size(px(780.), px(520.)));
    assert_after_action_visible(cx, &workbench);
    assert!(after(cx).top() > before(cx).bottom());
    assert!(scroll.offset().y < px(0.));

    let manual = scroll.offset().y + px(150.25);
    cx.simulate_event(ScrollEvent {
        position: scroll.bounds().center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(150.25))),
        ..Default::default()
    });
    cx.update(|window, cx| {
        window.render_frame(cx);
        window.simulate_next_frame(cx);
        window.render_frame(cx);
        assert!(workbench.read(cx).media.after_focus.is_focused(window));
    });
    assert_eq!(scroll.offset().y, manual);
    assert!(after(cx).top() > scroll.bounds().bottom());
    cx.simulate_keystrokes("shift-tab");
    cx.update(|window, cx| assert!(workbench.read(cx).media.before_focus.is_focused(window)));
    cx.simulate_keystrokes("tab");
    assert_after_action_visible(cx, &workbench);
}

#[gpui_kit::test]
fn after_action_stays_visible_when_before_finishes_loading(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (window, workbench) = workbench(cx, Arc::new(Blobs::default()));
    cx.update(crate::commands::bind);
    let cx = &mut VisualTestContext::from_window(window, cx);
    cx.simulate_window_resize(window, size(px(780.), px(520.)));
    // Keep Before pending until After has focus, independent of executor order.
    let (snapshot, before) = cx.update(|window, cx| {
        window.activate_window();
        workbench.update(cx, |app, cx| {
            app.install(local("failed after", &names("shot", 1)), vec![], cx);
            let snapshot = app.active.as_ref().unwrap().snapshot.clone();
            let file = &snapshot.patch.files[0].id;
            let mut jobs = app.media.store_for(&snapshot).show(file);
            let before = jobs.remove(0);
            assert_eq!(before.key, key(app, Side::Left));
            app.run_media_jobs(&snapshot, jobs, cx);
            (snapshot, before)
        })
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        workbench
            .read(cx)
            .media
            .after_focus
            .clone()
            .focus(window, cx);
    });
    assert_after_action_visible(cx, &workbench);
    let mat = |cx: &mut VisualTestContext| cx.debug_bounds("media-mat-before").unwrap();
    let placeholder = mat(cx);
    workbench.update(cx, |app, cx| {
        app.run_media_jobs(&snapshot, vec![before], cx)
    });
    cx.run_until_parked();
    assert_after_action_visible(cx, &workbench);
    assert!(mat(cx).size.height > placeholder.size.height);
    enter(cx);
    cx.update(|_, cx| {
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            "shot-0.png"
        );
    });
}

#[gpui_kit::test]
fn comparison_scroll_belongs_to_the_selected_file_and_snapshot(cx: &mut TestAppContext) {
    use gpui_kit::{point, px, size};
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let cx = &mut VisualTestContext::from_window(window, cx);
    cx.simulate_window_resize(window, size(px(900.), px(620.)));
    let review = local("tall", &names("shot", 2));
    let first = review.snapshot.patch.files[0].id.clone();
    let second = review.snapshot.patch.files[1].id.clone();
    cx.update(|window, cx| {
        window.activate_window();
        workbench.update(cx, |app, cx| {
            app.install(review, vec![], cx);
            app.preferred_widths.files = 405.;
        });
        window.render_frame(cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        window.render_frame(cx);
        workbench
            .read(cx)
            .media
            .before_focus
            .clone()
            .focus(window, cx);
    });
    cx.simulate_keystrokes("tab");
    let offset = |cx: &mut VisualTestContext| {
        workbench.read_with(cx, |app, _| app.media.compare_scroll.offset())
    };
    assert!(offset(cx).y < px(0.));
    // Leave a little more space below After than focus alone would reveal.
    let after = offset(cx) - point(px(0.), px(4.));
    workbench.read_with(cx, |app, _| app.media.compare_scroll.set_offset(after));
    cx.update(|window, cx| window.render_frame(cx));
    enter(cx);
    assert_eq!(
        workbench.read_with(cx, |app, _| viewer_sides(app).0),
        Side::Right
    );
    cx.simulate_keystrokes("escape");
    assert_eq!(offset(cx), after);
    workbench.update(cx, |app, cx| app.select_file(first.clone(), cx));
    assert_eq!(offset(cx), after, "reselecting the same file");
    for id in [second, first] {
        workbench.update(cx, |app, cx| app.select_file(id, cx));
        assert_eq!(offset(cx), Default::default(), "on selection");
        cx.run_until_parked();
        cx.update(|window, cx| window.render_frame(cx));
        assert_eq!(blobs.reads.lock().unwrap().len(), 4);
        assert_eq!(offset(cx), Default::default());
        let scroll = workbench.read_with(cx, |app, _| app.media.compare_scroll.clone());
        assert!(cx.debug_bounds("media-card-before").unwrap().top() > scroll.bounds().top());
        scroll.set_offset(point(px(0.), px(-100.)));
    }
    workbench.update(cx, |app, cx| {
        let mut next = local("tall", &names("shot", 2));
        next.snapshot.id = SnapshotId("replacement".into());
        app.install(next, vec![], cx);
    });
    cx.run_until_parked();
    assert_eq!(offset(cx), Default::default(), "same path, new snapshot");
}

#[gpui_kit::test]
fn damaged_screenshots_show_only_validated_dimensions(cx: &mut TestAppContext) {
    let (window, workbench) = workbench(cx, Arc::new(Blobs::default()));
    cx.update_window(window, |_, window, cx| {
        workbench.update(cx, |app, cx| {
            app.install(local("damaged", &names("shot", 1)), vec![], cx)
        });
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    workbench.read_with(cx, |app, _| {
        let store = app.media.store.as_ref().unwrap();
        for (side, expected) in [(Side::Left, "24 B"), (Side::Right, "600 × 10000 · 6.2 KB")] {
            let state = store.state(&key(app, side)).unwrap();
            assert_eq!(
                crate::media::sentence(state, crate::media::media_side(side), "shot.png")
                    .as_deref(),
                Some("Couldn't decode this PNG.")
            );
            assert_eq!(crate::media::facts_line(state).as_deref(), Some(expected));
        }
    });
}

#[gpui_kit::test]
fn only_the_reselected_pr_image_reads_after_a_review_switch(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    let permits = cx.update(crate::media::hold_decode_slots);
    let install = |cx: &mut TestAppContext, paths: &[&str]| {
        let snapshot = crate::media::tests::hosted(paths);
        let id = snapshot.patch.files[0].id.clone();
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| {
                app.install(
                    Opened {
                        snapshot,
                        drafts: vec![],
                        view: SavedView::default(),
                    },
                    vec![],
                    cx,
                )
            });
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        id
    };
    install(cx, &["previous.png"]);
    click_load(&mut VisualTestContext::from_window(window, cx));
    let previous = workbench.read_with(cx, |app, _| {
        app.media.store.as_ref().unwrap().cancellation().clone()
    });
    let current = install(cx, &["current.png", "other.png"]);
    assert!(previous.cancelled());
    click_load(&mut VisualTestContext::from_window(window, cx));
    let other = workbench.read_with(cx, |app, _| {
        app.active.as_ref().unwrap().snapshot.patch.files[1]
            .id
            .clone()
    });
    for file in [other.clone(), current] {
        cx.update_window(window, |_, window, cx| {
            workbench.update(cx, |app, cx| app.select_file(file.clone(), cx));
            window.render_frame(cx);
        })
        .unwrap();
        cx.run_until_parked();
        if file == other {
            click_load(&mut VisualTestContext::from_window(window, cx));
        }
    }
    assert!(blobs.reads.lock().unwrap().is_empty());
    drop(permits);
    cx.run_until_parked();
    let mut reads = blobs.reads.lock().unwrap().clone();
    reads.sort_by_key(|(_, side)| *side == Side::Right);
    assert_eq!(
        reads,
        [
            ("current.png".into(), Side::Left),
            ("current.png".into(), Side::Right)
        ]
    );
    workbench.read_with(cx, |app, _| assert_eq!(app.media.live(), 2));
    // The same file ID in a new snapshot must not inherit consent.
    install(cx, &["current.png", "replacement.png"]);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    workbench.read_with(cx, |app, _| assert_eq!(app.media.live(), 0));
}

fn click_load(visual: &mut VisualTestContext) {
    let button = visual.debug_bounds("load-images").expect("Load Images");
    visual.simulate_click(button.center(), Default::default());
    visual.run_until_parked();
}

fn install_pr(visual: &mut VisualTestContext, workbench: &Entity<Workbench>) {
    show_pr(
        visual,
        workbench,
        crate::media::tests::hosted(&["portrait.png", "other.png"]),
    );
}

#[gpui_kit::test]
fn github_waits_for_a_visible_load_action_per_file_and_open_review(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(1100.), px(620.)));
    install_pr(&mut visual, &workbench);
    visual.update(|window, cx| {
        workbench.update(cx, |app, _| {
            app.files_visible = true;
            app.preferred_widths.files = 368.;
            app.inspector_visible = true;
            app.preferred_widths.overview = 400.;
        });
        window.render_frame(cx);
    });
    visual.simulate_keystrokes("tab");
    visual.run_until_parked();
    assert!(blobs.reads.lock().unwrap().is_empty());
    let button = visual.debug_bounds("load-images").unwrap();
    assert!(button.left() > px(368.) && button.right() < px(700.));
    assert!(button.top() > px(0.) && button.bottom() < px(620.));
    visual.update(|window, cx| {
        assert!(workbench.read(cx).media.load_focus.is_focused(window));
    });
    visual.simulate_keystrokes("enter");
    visual.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
    });
    visual.run_until_parked();
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    visual.update(|window, cx| window.render_frame(cx));
    assert!(visual.debug_bounds("media-mat-before").unwrap().size.height > px(620.));
    for index in [1, 0] {
        visual.update(|window, cx| {
            workbench.update(cx, |app, cx| {
                let file = app.active.as_ref().unwrap().snapshot.patch.files[index]
                    .id
                    .clone();
                app.select_file(file, cx);
            });
            window.render_frame(cx);
        });
        visual.run_until_parked();
        assert_eq!(visual.debug_bounds("load-images").is_some(), index == 1);
        assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    }
    install_pr(&mut visual, &workbench);
    assert_eq!(blobs.reads.lock().unwrap().len(), 2);
    click_load(&mut visual);
    assert_eq!(blobs.reads.lock().unwrap().len(), 4);
}

fn refresh_pr(
    visual: &mut VisualTestContext,
    view: &Entity<Workbench>,
    blobs: &Blobs,
    snapshot: Snapshot,
) {
    visual
        .executor()
        .advance_clock(std::time::Duration::from_millis(300));
    visual.run_until_parked();
    let id = snapshot.id.clone();
    assert!(snapshot.verify_identity());
    *blobs.refresh.lock().unwrap() = Some(snapshot);
    visual.update(|_, cx| {
        view.update(cx, |app, cx| {
            app.open(OpenRequest::Resume(id.clone()), true, cx)
        });
    });
    visual.run_until_parked();
    visual.update(|window, cx| {
        window.render_frame(cx);
        let app = view.read(cx);
        assert_eq!(app.active.as_ref().unwrap().snapshot.id, id);
        assert!(app.offered.is_none());
        assert!(blobs.refresh.lock().unwrap().is_none(), "{}", app.status);
    });
    visual.run_until_parked();
}

fn pr_with_previous_path(known: bool) -> Snapshot {
    let mut snapshot = crate::media::tests::hosted(&["dusk.png", "other.png"]);
    snapshot.title = "mode".into();
    let file = &mut snapshot.patch.files[0];
    file.image_proof = Some(diffz_core::patch::ImageProof::new(
        &snapshot.id,
        &file.id,
        !known,
        None,
    ));
    snapshot
}

fn show_pr(visual: &mut VisualTestContext, view: &Entity<Workbench>, snapshot: Snapshot) {
    visual.update(|window, cx| {
        window.activate_window();
        view.update(cx, |app, cx| {
            app.install(
                Opened {
                    snapshot,
                    drafts: vec![],
                    view: SavedView::default(),
                },
                vec![],
                cx,
            );
            app.diff_focus.focus(window, cx);
        });
        window.render_frame(cx);
    });
    visual.run_until_parked();
}

#[gpui_kit::test]
fn refresh_retires_the_changed_pair_and_viewer_but_keeps_other_images(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    let mut visual = VisualTestContext::from_window(window, cx);
    let snapshot = pr_with_previous_path(true);
    let first = snapshot.patch.files[0].id.clone();
    let other = snapshot.patch.files[1].id.clone();
    show_pr(&mut visual, &view, snapshot);
    for id in [&other, &first] {
        visual.update(|window, cx| {
            view.update(cx, |app, cx| app.select_file(id.clone(), cx));
            window.render_frame(cx);
        });
        click_load(&mut visual);
    }
    for known in [false, true] {
        let old = visual.update(|window, cx| {
            window.render_frame(cx);
            view.update(cx, |app, cx| {
                let side = if known { Side::Right } else { Side::Left };
                app.open_viewer(first.clone(), side, window, cx);
                let store = app.media.store.as_ref().unwrap();
                [Side::Left, Side::Right]
                    .into_iter()
                    .filter_map(|side| {
                        let image = store.ready(&key(app, side))?.image.clone();
                        assert!(window.has_image_atlas_entry(&image));
                        Some(image)
                    })
                    .collect::<Vec<_>>()
            })
        });
        blobs.reads.lock().unwrap().clear();
        refresh_pr(&mut visual, &view, &blobs, pr_with_previous_path(known));
        visual.update(|window, cx| {
            window.render_frame(cx);
            let app = view.read(cx);
            assert!(app.media.viewer.is_none());
            assert!(app.diff_focus.is_focused(window));
            assert_eq!(old.len(), if known { 1 } else { 2 });
            assert!(old.iter().all(|image| !window.has_image_atlas_entry(image)));
            let store = app.media.store.as_ref().unwrap();
            assert_eq!(selected_file(app), first);
            assert!(store.allowed(&other));
            assert_eq!(store.live(), if known { 4 } else { 3 });
            assert_eq!(store.ready(&key(app, Side::Left)).is_some(), known);
            assert!(store.ready(&key(app, Side::Right)).is_some());
        });
        let reads = blobs.reads.lock().unwrap();
        assert_eq!(reads.len(), if known { 2 } else { 1 });
        assert!(
            reads
                .iter()
                .all(|(path, side)| path == "dusk.png" && (known || *side == Side::Right))
        );
    }
}

#[gpui_kit::test]
fn refresh_replaces_empty_side_facts_and_revokes_a_lost_proof(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    let mut visual = VisualTestContext::from_window(window, cx);
    let mut snapshot = pr_with_previous_path(true);
    show_pr(&mut visual, &view, snapshot.clone());
    click_load(&mut visual);
    for empty in [Some(Side::Right), None] {
        let file = &mut snapshot.patch.files[0];
        file.image_proof = Some(diffz_core::patch::ImageProof::new(
            &snapshot.id,
            &file.id,
            false,
            empty,
        ));
        refresh_pr(&mut visual, &view, &blobs, snapshot.clone());
        visual.update(|_, cx| {
            let app = view.read(cx);
            let state = app
                .media
                .store
                .as_ref()
                .unwrap()
                .state(&key(app, Side::Right))
                .unwrap();
            if empty.is_some() {
                assert_eq!(crate::media::facts_line(state).as_deref(), Some("0 B"));
            } else {
                assert!(
                    matches!(state, ImageState::Ready(image) if image.bytes == JPEG.len() as u64)
                );
            }
        });
    }
    snapshot.patch.files[0].image_proof = None;
    refresh_pr(&mut visual, &view, &blobs, snapshot);
    visual.update(|_, cx| assert_eq!(view.read(cx).media.live(), 0));
    refresh_pr(&mut visual, &view, &blobs, pr_with_previous_path(true));
    assert!(visual.debug_bounds("load-images").is_some());
    assert_eq!(blobs.reads.lock().unwrap().len(), 6);
}

#[gpui_kit::test]
fn refresh_rechecks_both_directions_while_reads_wait_for_slots(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    let mut visual = VisualTestContext::from_window(window, cx);
    for known in [false, true] {
        let permits = visual.update(|_, cx| crate::media::hold_decode_slots(cx));
        show_pr(&mut visual, &view, pr_with_previous_path(!known));
        click_load(&mut visual);
        refresh_pr(&mut visual, &view, &blobs, pr_with_previous_path(known));
        assert!(blobs.reads.lock().unwrap().is_empty());
        drop(permits);
        visual.run_until_parked();
        let reads = std::mem::take(&mut *blobs.reads.lock().unwrap());
        assert_eq!(reads.len(), if known { 2 } else { 1 });
        assert!(reads.iter().all(|(_, side)| known || *side == Side::Right));
        visual.update(|_, cx| assert_eq!(view.read(cx).media.live(), reads.len()));
    }
}

#[gpui_kit::test]
fn incomplete_move_shows_the_empty_head_without_consent_reads_or_a_delta(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(865.), px(620.)));
    let notice = "The new file is empty (0 B). GitHub did not provide the previous path.";
    for (step, empty) in [true, true, false, true].into_iter().enumerate() {
        let snapshot = crate::media::tests::incomplete_move(empty);
        if step == 0 {
            show_pr(&mut visual, &view, snapshot);
            visual.update(|window, cx| {
                view.update(cx, |app, _| {
                    app.files_visible = true;
                    app.inspector_visible = true;
                });
                window.render_frame(cx);
            });
        } else {
            refresh_pr(&mut visual, &view, &blobs, snapshot);
        }
        assert_eq!(visual.debug_bounds("load-images").is_some(), !empty);
        assert!(visual.debug_bounds("Size change: 0 B").is_none());
        assert!(visual.debug_bounds("media-card-after").is_none());
        let bounds = visual.debug_bounds(notice);
        assert_eq!(bounds.is_some(), empty);
        if let Some(bounds) = bounds {
            let panel = visual.debug_bounds("inspector-overlay").unwrap();
            assert!(bounds.left() >= px(282.) && bounds.right() < panel.left());
            assert!(bounds.top() > panel.top() && bounds.bottom() < panel.bottom());
        }
        assert!(blobs.reads.lock().unwrap().is_empty());
    }
}

#[gpui_kit::test]
fn legacy_pr_headers_offer_refresh_before_any_image_read(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    let mut visual = VisualTestContext::from_window(window, cx);
    let report = parse_patch(
        b"diff --git a/dusk.png b/dusk.png\n\
          diff --git a/hills.png b/hills.png\nnew file mode 100644\n",
        Default::default(),
    )
    .unwrap();
    let mut snapshot = Snapshot::new(
        "saved".into(),
        report,
        pr_with_previous_path(true).remote,
        vec![],
    );
    show_pr(&mut visual, &view, snapshot.clone());
    let hint = if cfg!(target_os = "macos") {
        "This review cannot verify the image. Refresh with ⌘R to check GitHub."
    } else {
        "This review cannot verify the image. Refresh with Ctrl+R to check GitHub."
    };
    visual.simulate_resize(gpui_kit::size(gpui_kit::px(900.), gpui_kit::px(620.)));
    for file in &mut snapshot.patch.files {
        visual.update(|window, cx| {
            view.update(cx, |app, cx| {
                app.files_visible = true;
                app.inspector_visible = true;
                app.select_file(file.id.clone(), cx);
            });
            window.render_frame(cx);
        });
        let bounds = visual.debug_bounds(hint).expect("refresh shortcut");
        let panel = visual.debug_bounds("inspector-overlay").unwrap();
        assert!(
            bounds.left() >= gpui_kit::px(282.) && bounds.right() < panel.left(),
            "{bounds:?}"
        );
        assert!(bounds.top() > panel.top() && bounds.bottom() < panel.bottom());
        assert!(visual.debug_bounds("Empty file.").is_none());
        assert!(visual.debug_bounds("load-images").is_none());
        file.image_proof = Some(diffz_core::patch::ImageProof::new(
            &snapshot.id,
            &file.id,
            false,
            None,
        ));
    }
    let selected = snapshot.patch.files[1].id.clone();
    refresh_pr(&mut visual, &view, &blobs, snapshot);
    assert!(visual.debug_bounds("load-images").is_some());
    visual.update(|_, cx| assert_eq!(selected_file(view.read(cx)), selected));
    assert!(blobs.reads.lock().unwrap().is_empty());
}

#[gpui_kit::test]
fn floating_context_leaves_the_disclosure_action_caption_and_both_images_visible(
    cx: &mut TestAppContext,
) {
    use gpui_kit::{px, size};
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    for width in [400., 280.] {
        show_pr(&mut visual, &view, pr_with_previous_path(true));
        visual.update(|window, cx| {
            view.update(cx, |app, _| {
                app.files_visible = true;
                app.inspector_visible = true;
                app.preferred_widths.overview = width;
            });
            window.render_frame(cx);
        });
        let panel = visual.debug_bounds("inspector-overlay").unwrap();
        let note = visual.debug_bounds("image-redirects").unwrap();
        let button = visual.debug_bounds("load-images").unwrap();
        assert!(note.left() >= px(282.) && note.right() < panel.left());
        assert!(note.bottom() < button.top() && button.right() < panel.left());
        assert!(blobs.reads.lock().unwrap().is_empty());
        if width == 400. {
            assert!(note.size.height >= px(32.));
            visual.simulate_keystrokes("tab");
            visual.update(|window, cx| assert!(view.read(cx).media.load_focus.is_focused(window)));
            visual.simulate_keystrokes("enter");
            visual.simulate_event(gpui_kit::KeyUpEvent {
                keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
            });
            visual.run_until_parked();
        } else {
            click_load(&mut visual);
        }
        assert_eq!(std::mem::take(&mut *blobs.reads.lock().unwrap()).len(), 2);
        visual.update(|window, cx| window.render_frame(cx));
        // The cards reserve more room than the disclosure.
        let panel = visual.debug_bounds("inspector-overlay").unwrap();
        let bytes = visual.debug_bounds("Size change: +3.3 KB").unwrap();
        let before = visual.debug_bounds("media-mat-before").unwrap();
        let after = visual.debug_bounds("media-mat-after").unwrap();
        assert!(bytes.bottom() <= before.top() && before.bottom() < after.top());
        assert!(
            after.bottom() + px(40.) <= panel.bottom(),
            "room for After facts: {after:?}"
        );
        for bounds in [bytes, before, after] {
            assert!(
                bounds.left() >= px(282.) && bounds.right() < panel.left(),
                "{bounds:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn compact_reduced_image_facts_wrap_with_the_format_chip(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let (window, view) = workbench(cx, Arc::new(Blobs::default()));
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(865.), px(620.)));
    let mut snapshot = crate::media::tests::hosted(&["dusk.png"]);
    snapshot.title = "tall".into();
    show_pr(&mut visual, &view, snapshot);
    visual.update(|window, cx| {
        view.update(cx, |app, _| {
            app.files_visible = true;
            app.inspector_visible = true;
        });
        window.render_frame(cx);
    });
    click_load(&mut visual);
    visual.update(|window, cx| window.render_frame(cx));
    // At the comparison minimum the chip fits. Exercise wrapping below
    // the window minimum too, with just 194 px between the panels.
    for width in [865., 654.] {
        visual.simulate_resize(size(px(width), px(620.)));
        visual.update(|window, cx| window.render_frame(cx));
        let facts = visual.debug_bounds("media-facts-before").unwrap();
        let card = visual.debug_bounds("media-card-before").unwrap();
        if width == 654. {
            assert!(facts.size.height >= px(32.), "{facts:?}");
        }
        assert_eq!(facts.intersect(&card), facts);
    }
}

#[gpui_kit::test]
fn narrow_failures_leave_room_for_both_explanations_and_keyboard_copy(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let mut visual = VisualTestContext::from_window(window, cx);
    for width in [900., 865.] {
        visual.simulate_resize(size(px(width), px(620.)));
        let mut snapshot = pr_with_previous_path(true);
        snapshot.title = "denied".into();
        snapshot.warnings = vec!["GitHub used the per-file fallback. ".repeat(5)];
        show_pr(&mut visual, &view, snapshot);
        visual.update(|window, cx| {
            view.update(cx, |app, _| {
                app.files_visible = true;
                app.inspector_visible = true;
            });
            window.render_frame(cx);
        });
        let panel = visual.debug_bounds("inspector-overlay").unwrap();
        let disclosure = visual.debug_bounds("image-redirects").unwrap();
        let load = visual.debug_bounds("load-images").unwrap();
        assert!(disclosure.right() < panel.left() && disclosure.bottom() < load.top());
        assert!(load.right() < panel.left() && load.bottom() < panel.bottom());
        let permits = visual.update(|_, cx| crate::media::hold_decode_slots(cx));
        click_load(&mut visual);
        let panel = visual.debug_bounds("inspector-overlay").unwrap();
        let tree = visual.update(|_, cx| px(view.read(cx).files_width));
        for selector in ["media-mat-before", "media-mat-after"] {
            let mat = visual.debug_bounds(selector).expect("loading");
            assert!(mat.left() > tree && mat.right() < panel.left());
            assert!(mat.top() > panel.top() && mat.bottom() < panel.bottom());
        }
        drop(permits);
        visual.run_until_parked();
        for (side, reason, action) in [
            (Side::Left, "media-notice-before", "media-copy-before"),
            (Side::Right, "media-notice-after", "media-copy-after"),
        ] {
            let text = visual.debug_bounds(reason).expect("compact notice");
            let button = visual.debug_bounds(action).expect("Copy Path");
            assert!(
                (px(58.)..=px(120.)).contains(&text.size.height) && text.bottom() < button.top(),
                "{text:?}"
            );
            for bounds in [text, button] {
                assert!(
                    bounds.left() > tree && bounds.right() < panel.left(),
                    "{bounds:?}"
                );
                assert!(
                    bounds.top() > panel.top() && bounds.bottom() < panel.bottom(),
                    "{bounds:?}"
                );
            }
            visual.simulate_keystrokes("tab");
            visual.update(|window, cx| {
                assert!(view.read(cx).media.card_focus(side).is_focused(window))
            });
        }
        visual.simulate_keystrokes("enter");
        visual.simulate_event(gpui_kit::KeyUpEvent {
            keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
        });
        visual.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some("dusk.png")
            );
        });
    }
    assert_eq!(blobs.reads.lock().unwrap().len(), 4);
}

#[gpui_kit::test]
fn a_load_action_cannot_be_pressed_under_a_panel(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(900.), px(620.)));
    show_pr(&mut visual, &view, pr_with_previous_path(true));
    visual.simulate_keystrokes("tab");
    let button = visual.debug_bounds("load-images").unwrap();
    visual.update(|window, cx| {
        assert!(view.read(cx).media.load_focus.is_focused(window));
        view.update(cx, |app, _| {
            app.files_visible = true;
            app.preferred_widths.files = 405.;
            app.inspector_visible = true;
            app.preferred_widths.overview = 405.;
        });
        window.render_frame(cx);
    });
    assert!(visual.debug_bounds("load-images").is_none());
    visual.simulate_resize(size(px(640.), px(560.)));
    visual.update(|w, cx| w.render_frame(cx));
    let hint = visual.debug_bounds("image-room").unwrap();
    assert!(
        hint.size.width >= px(48.),
        "Leave room for whole words: {hint:?}"
    );
    assert!(visual.debug_bounds("load-images").is_none());
    visual.simulate_resize(size(px(900.), px(620.)));
    visual.simulate_keystrokes("enter");
    visual.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
    });
    visual.simulate_click(
        gpui_kit::point(px(450.), button.center().y),
        Default::default(),
    );
    visual.run_until_parked();
    assert!(blobs.reads.lock().unwrap().is_empty());
    visual.update(|_, cx| {
        let app = view.read(cx);
        assert!(
            !app.media
                .store
                .as_ref()
                .unwrap()
                .allowed(&selected_file(app))
        );
    });
}

#[gpui_kit::test]
fn enter_does_not_authorize_images_below_the_visible_reader(cx: &mut TestAppContext) {
    use gpui_kit::{px, size};
    let blobs = Arc::new(Blobs::default());
    let (window, view) = workbench(cx, blobs.clone());
    cx.update(crate::commands::bind);
    let mut visual = VisualTestContext::from_window(window, cx);
    visual.simulate_resize(size(px(900.), px(520.)));
    let mut snapshot = pr_with_previous_path(true);
    snapshot.warnings = vec!["Long warning. ".repeat(60); 4];
    show_pr(&mut visual, &view, snapshot);
    visual.simulate_keystrokes("tab");
    visual.update(|window, cx| assert!(view.read(cx).media.load_focus.is_focused(window)));
    assert!(visual.debug_bounds("load-images").unwrap().bottom() > px(520.));
    visual.simulate_keystrokes("enter");
    visual.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
    });
    visual.run_until_parked();
    assert!(blobs.reads.lock().unwrap().is_empty());
}

fn shutdown_with_pending_reads(cx: &mut TestAppContext, quit: bool) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    let mut visual = VisualTestContext::from_window(window, cx);
    install_pr(&mut visual, &workbench);
    click_load(&mut visual);
    let tokens = blobs.hosted_reads.lock().unwrap().clone();
    assert_eq!(tokens.len(), 2);
    assert!(tokens.iter().all(|token| !token.cancelled()));
    // Hold both slots as a delayed runner would. Shutdown must signal the tokens
    // before waiting for the runner to return, even after the view is removed.
    let [first, second] = visual.update(|_, cx| crate::media::hold_decode_slots(cx));
    let mut drain = Box::pin(visual.update(|_, cx| crate::media::MediaView::drain(cx)));
    if quit {
        cx.quit();
    } else {
        // Opening a saved review is read-only. Exercise close during an actual write.
        visual.update(|_, cx| workbench.update(cx, |app, cx| app.schedule_view_save(cx)));
        assert!(!visual.simulate_close(), "the view save is pending");
        assert!(tokens.iter().all(|token| !token.cancelled()));
        visual
            .executor()
            .advance_clock(std::time::Duration::from_millis(300));
        visual.run_until_parked();
        assert!(visual.simulate_close());
    }
    assert!(tokens.iter().all(Cancellation::cancelled));
    use smol::{block_on, future::poll_once};
    assert!(block_on(poll_once(&mut drain)).is_none());
    drop(first);
    assert!(block_on(poll_once(&mut drain)).is_none());
    drop(second);
    assert_eq!(block_on(poll_once(&mut drain)), Some(()));
}

#[gpui_kit::test]
fn quit_cancels_both_reads_and_waits_for_their_slots(cx: &mut TestAppContext) {
    shutdown_with_pending_reads(cx, true);
}

#[gpui_kit::test]
fn window_close_cancels_both_reads_and_waits_for_their_slots(cx: &mut TestAppContext) {
    shutdown_with_pending_reads(cx, false);
}

#[gpui_kit::test]
fn a_gitlab_review_reads_no_image(cx: &mut TestAppContext) {
    let blobs = Arc::new(Blobs::default());
    let (window, workbench) = workbench(cx, blobs.clone());
    let mut snapshot = crate::media::tests::hosted(&["shot.png"]);
    snapshot.remote.as_mut().unwrap().provider = ProviderId::GITLAB;
    let opened = Opened {
        snapshot,
        drafts: vec![],
        view: SavedView::default(),
    };
    cx.update_window(window, |_, _, cx| {
        workbench.update(cx, |app, cx| app.install(opened, vec![], cx));
    })
    .unwrap();
    cx.update_window(window, |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(blobs.reads.lock().unwrap().is_empty(), "no blob was read");
        assert!(
            workbench.read(cx).media.store.is_none(),
            "no image store was made"
        );
    })
    .unwrap();
}
