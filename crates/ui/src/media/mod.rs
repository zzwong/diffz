//! Changed files and description pictures share a read and decode store and
//! a fitted viewer. File comparisons use revisions; Evidence can also show
//! two independently permitted description occurrences side by side.
mod compare;
mod comparison;
mod description;
mod pixels;
pub(crate) use description::*;
mod playback;
mod store;
mod viewer;

pub(crate) use store::*;

use crate::design::{AnchorSlot, MediaSide, PreviewNote};
use diffz_core::{
    domain::{FileId, Side, Snapshot},
    media::{self, Budget, ImageFacts, ImageFormat, MediaError, format_from_path},
    patch::{ContentKind, FileChange},
    provider::WorkbenchServices,
    revisions::{self, BlobRead},
};
use gpui_kit::{App, FocusHandle, RenderImage, ScrollHandle};
use std::sync::Arc;

/// A review whose files diffz can read from a repository on this machine.
pub(crate) fn is_local(snapshot: &Snapshot) -> bool {
    snapshot.remote.is_none() && snapshot.local.is_some()
}

/// What a path's extension says about drawing the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathKind {
    Drawable(ImageFormat),
    /// An image format diffz does not decode yet, by the name the sentence uses.
    NotYet(&'static str),
}

fn path_kind(path: &str) -> Option<PathKind> {
    let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "avif" => PathKind::NotYet("AVIF"),
        "bmp" => PathKind::NotYet("BMP"),
        "tif" | "tiff" => PathKind::NotYet("TIFF"),
        "heic" => PathKind::NotYet("HEIC"),
        _ => PathKind::Drawable(format_from_path(path)?),
    })
}

/// Whether `file` is shown as a compare of images. A file Git diffs as text, such as
/// a Git LFS pointer or a symlink, keeps its lines. The format the card names is the one the
/// bytes declare.
pub(crate) fn candidate(snapshot: &Snapshot, file: &FileChange) -> bool {
    if snapshot.remote.is_some() {
        return revisions::github_image(snapshot, file).is_some() && !empty_move(file);
    }
    is_local(snapshot)
        && file.content == ContentKind::Binary
        && file.hunks.is_empty()
        && format_from_path(&file.display_path()).is_some()
}

fn unknown_path(file: &FileChange, side: Side) -> bool {
    side == Side::Left && file.image_path(side).is_none() && !revisions::lacks_side(file, side)
}

// Neither side has anything to load, but only the head has a known size.
fn empty_move(file: &FileChange) -> bool {
    unknown_path(file, Side::Left) && file.is_empty_on(Side::Right)
}

/// The path of the version a side shows: a renamed file's Before side is its old path.
pub(crate) fn side_path(file: &FileChange, side: Side) -> String {
    if unknown_path(file, side) {
        return "Unknown previous path".into();
    }
    let (first, second) = match side {
        Side::Left => (&file.old_path, &file.new_path),
        Side::Right => (&file.new_path, &file.old_path),
    };
    first
        .as_ref()
        .or(second.as_ref())
        .map_or_else(|| file.display_path(), |path| path.display())
}

/// The image-specific reason for showing a notice instead of a preview.
pub(crate) fn unavailable_sentence(snapshot: &Snapshot, file: &FileChange) -> Option<String> {
    if file.content != ContentKind::Binary {
        return None;
    }
    match path_kind(&file.display_path())? {
        PathKind::NotYet(name) => Some(format!("{name} previews are not available yet.")),
        PathKind::Drawable(_) if candidate(snapshot, file) => None,
        PathKind::Drawable(_)
            if snapshot
                .remote
                .as_ref()
                .is_some_and(|t| t.provider.is_github() && t.pr != 0) =>
        {
            Some("Cannot verify this image in the pull request.".into())
        }
        PathKind::Drawable(_) if snapshot.remote.is_some() => {
            Some("Image previews are available for local reviews.".into())
        }
        // A patch file, or a restored session that does not record its repository.
        PathKind::Drawable(_) if !is_local(snapshot) => {
            Some("This review has no repository to read images from.".into())
        }
        PathKind::Drawable(_) => None,
    }
}

pub(crate) fn github_image_path(snapshot: &Snapshot, file: &FileChange) -> bool {
    snapshot
        .remote
        .as_ref()
        .is_some_and(|t| t.provider.is_github() && t.pr != 0)
        && format_from_path(&file.display_path()).is_some()
}

/// The reader's note for a file with no lines.
pub(crate) fn note_for(snapshot: &Snapshot, file: &FileChange) -> Option<String> {
    if empty_move(file) && revisions::github_image(snapshot, file).is_some() {
        return Some(
            "The new file is empty (0 B). GitHub did not provide the previous path.".into(),
        );
    }
    // Older per-file patches use the same headers for an empty file and an
    // image. Neither an empty addition nor unchanged contents follow from that.
    if file.content == ContentKind::Text
        && file.hunks.is_empty()
        && file.metadata.is_empty()
        && file.mode_change().is_none()
        && file.old_oid.is_none()
        && file.new_oid.is_none()
        && file.image_proof.is_none()
        && github_image_path(snapshot, file)
    {
        let key = crate::commands::display_key("primary-r");
        return Some(format!(
            "This review cannot verify the image. Refresh with {key} to check GitHub."
        ));
    }
    match unavailable_sentence(snapshot, file) {
        Some(reason) => file.empty_note_with_binary(&reason),
        None => file.empty_note(),
    }
}

/// A size in bytes the way the cards say it: "512 B", "17.4 KB", "16 MB".
pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.;
    let value = bytes as f64;
    let (amount, unit) = if value < KB {
        return format!("{bytes} B");
    } else if value < KB * KB {
        (value / KB, "KB")
    } else if value < KB * KB * KB {
        (value / (KB * KB), "MB")
    } else {
        (value / (KB * KB * KB), "GB")
    };
    let text = format!("{amount:.1}");
    let text = text.strip_suffix(".0").unwrap_or(&text);
    format!("{text} {unit}")
}

pub(crate) fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::WebP => "WebP",
    }
}

fn dimensions(facts: &ImageFacts) -> String {
    format!("{} × {}", facts.width, facts.height)
}

/// Why a side shows no image, in one sentence. `None` while it loads or once it is drawn.
pub(crate) fn sentence(state: &ImageState, side: MediaSide, path: &str) -> Option<String> {
    let budget = Budget::default();
    Some(match state {
        ImageState::Pending | ImageState::Ready(_) | ImageState::Poster(_) => return None,
        ImageState::Missing => match side {
            MediaSide::Before => "No earlier version".into(),
            MediaSide::After => "No later version".into(),
        },
        ImageState::Failed(reason) => reason.to_string(),
        ImageState::DeviceRejected { .. } => crate::design::DEVICE_NOTICE.into(),
        ImageState::Refused { bytes: Some(0), .. } => "Empty file.".into(),
        ImageState::Refused { error, format, .. } => match error {
            MediaError::TooLarge { facts }
                if facts.width > budget.side || facts.height > budget.side =>
            {
                format!(
                    "This image is {} px. Full-resolution previews are limited to {} px on a side.",
                    dimensions(facts),
                    budget.side
                )
            }
            MediaError::TooLarge { facts } => format!(
                "This image is {} px. Full-resolution previews are limited to {} million pixels.",
                dimensions(facts),
                budget.pixels / 1_000_000
            ),
            MediaError::TooManyBytes { bytes } => format!(
                "This file is {}. diffz reads images up to {}.",
                format_bytes(*bytes),
                format_bytes(budget.source_bytes)
            ),
            MediaError::InterlacedPng { .. }
            | MediaError::CorruptPng { .. }
            | MediaError::PngLimit { .. }
            | MediaError::WebPWorkspace { .. } => error.to_string(),
            MediaError::Corrupt => match format.or_else(|| format_from_path(path)) {
                Some(format) => format!("Couldn't decode this {}.", format_name(format)),
                None => "Couldn't decode this image.".into(),
            },
            MediaError::Unsupported => "This file is not a PNG, JPEG, GIF or WebP image.".into(),
            MediaError::Cancelled => return None,
        },
    })
}

/// What is known about a side's file: its dimensions and size, each when known.
pub(crate) fn facts_line(state: &ImageState) -> Option<String> {
    let (facts, bytes) = match state {
        ImageState::Ready(ready) => (Some(ready.facts), Some(ready.bytes)),
        ImageState::DeviceRejected { facts, bytes } => (Some(*facts), Some(*bytes)),
        ImageState::Refused { error, bytes, .. } => match error {
            MediaError::TooLarge { facts }
            | MediaError::InterlacedPng { facts }
            | MediaError::CorruptPng { facts }
            | MediaError::PngLimit { facts }
            | MediaError::WebPWorkspace { facts } => (Some(*facts), *bytes),
            _ => (None, *bytes),
        },
        _ => (None, None),
    };
    let parts: Vec<String> = facts
        .as_ref()
        .map(dimensions)
        .into_iter()
        .chain(bytes.map(format_bytes))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The type the bytes declared, when they were read far enough to say.
pub(crate) fn kind(state: &ImageState) -> Option<&'static str> {
    match state {
        ImageState::Ready(ready) => Some(format_name(ready.facts.format)),
        ImageState::DeviceRejected { facts, .. }
        | ImageState::Refused {
            error:
                MediaError::TooLarge { facts }
                | MediaError::InterlacedPng { facts }
                | MediaError::CorruptPng { facts }
                | MediaError::PngLimit { facts }
                | MediaError::WebPWorkspace { facts },
            ..
        } => Some(format_name(facts.format)),
        ImageState::Refused { format, .. } => format.map(format_name),
        _ => None,
    }
}

/// Subtract the exact lengths before rounding. Equal lengths say nothing about the pixels.
fn byte_change(before: &ImageState, after: &ImageState) -> Option<String> {
    let bytes = |state: &ImageState| match state {
        ImageState::Ready(ready) => Some(ready.bytes),
        ImageState::DeviceRejected { bytes, .. } => Some(*bytes),
        ImageState::Refused { bytes, .. } => *bytes,
        _ => None,
    };
    Some(size_change(bytes(before)?, bytes(after)?))
}

pub(crate) fn size_change(old: u64, new: u64) -> String {
    let sign = match new.cmp(&old) {
        std::cmp::Ordering::Greater => "+",
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
    };
    format!("Size change: {sign}{}", format_bytes(new.abs_diff(old)))
}

/// The line above a compare when both sides are drawn at different sizes.
fn dimension_change(before: &ImageState, after: &ImageState, compact: bool) -> Option<String> {
    match (before, after) {
        (ImageState::Ready(a), ImageState::Ready(b))
            if (a.facts.width, a.facts.height) != (b.facts.width, b.facts.height) =>
        {
            let label = if compact { "" } else { "Dimensions changed: " };
            Some(format!(
                "{label}{} → {}",
                dimensions(&a.facts),
                dimensions(&b.facts)
            ))
        }
        _ => None,
    }
}

/// What assistive technology reads for a side: "Before: logo.png, 800 by 600 pixels, 17.4 KB".
pub(crate) fn a11y_label(side: MediaSide, path: &str, state: &ImageState) -> String {
    image_label(side, path, state, ", animation, first frame only")
}

fn image_label(side: MediaSide, path: &str, state: &ImageState, animation: &str) -> String {
    match state {
        ImageState::Ready(ready) => format!(
            "{}: {path}, {} by {} pixels, {}{}",
            side.label(),
            ready.facts.width,
            ready.facts.height,
            format_bytes(ready.bytes),
            match ready.note() {
                PreviewNote::FirstFrame | PreviewNote::Animation => animation,
                PreviewNote::DefaultImage => ", animation, default image only",
                PreviewNote::Reduced { animated: true, .. } =>
                    ", animation, reduced default image only",
                PreviewNote::Reduced { .. } => ", reduced preview",
                PreviewNote::None => "",
            }
        ),
        ImageState::DeviceRejected { facts, bytes } => format!(
            "{}: {path}, {} by {} pixels, {}, {}. {}",
            side.label(),
            facts.width,
            facts.height,
            format_bytes(*bytes),
            format_name(facts.format),
            crate::design::DEVICE_NOTICE
        ),
        ImageState::Pending => format!("{}: {path}, loading", side.label()),
        other => match sentence(other, side, path) {
            Some(why) => format!("{}: {path}. {why}", side.label()),
            None => format!("{}: {path}", side.label()),
        },
    }
}

pub(crate) fn media_side(side: Side) -> MediaSide {
    match side {
        Side::Left => MediaSide::Before,
        Side::Right => MediaSide::After,
    }
}

/// Reads one side of an image file and decodes it, off the interface thread. Nothing is
/// written anywhere: the bytes live only until the texture is made.
pub(crate) fn load(services: &dyn WorkbenchServices, snapshot: &Snapshot, job: &Job) -> Outcome {
    // The selection can change while both shared permits belong to another review.
    if job.cancel.cancelled() || job.selection.cancelled() {
        return Outcome::Cancelled;
    }
    let ImageKey::File { file, side } = &job.key else {
        return Outcome::Cancelled;
    };
    if let Some(file) = snapshot.file(file) {
        if revisions::lacks_side(file, *side) {
            return Outcome::Missing;
        }
        if unknown_path(file, *side) {
            return Outcome::Failed("GitHub did not provide the previous path.".into());
        }
    }
    let budget = Budget::default();
    let cancel = if snapshot.remote.is_some() {
        &job.selection
    } else {
        &job.cancel
    };
    let read = services.read_blob(snapshot, file, *side, budget.source_bytes, cancel.clone());
    if cancel.cancelled() {
        return Outcome::Cancelled;
    }
    let bytes = match read {
        BlobRead::Bytes(bytes) => bytes,
        BlobRead::TooLarge { bytes } => {
            return Outcome::Refused {
                error: MediaError::TooManyBytes { bytes },
                bytes: Some(bytes),
                format: None,
            };
        }
        BlobRead::Missing => return Outcome::Missing,
        BlobRead::Cancelled => return Outcome::Cancelled,
        BlobRead::Unavailable(reason) => return Outcome::Failed(reason),
    };
    decode(bytes, job, budget, is_local(snapshot))
}

fn decode(bytes: Vec<u8>, job: &Job, budget: Budget, local: bool) -> Outcome {
    let size = bytes.len() as u64;
    if job.cancel.cancelled() {
        return Outcome::Cancelled;
    }
    match media::decode_preview(&bytes, &budget, &job.selection) {
        Ok(decoded) => {
            let source_digest =
                (local && decoded.animated && media::animation::eligible(decoded.facts).is_ok())
                    .then(|| diffz_core::domain::digest(&[&bytes]));
            drop(bytes);
            match crate::design::texture(&decoded) {
                Some(image) => Outcome::Decoded(Ready {
                    image,
                    facts: decoded.facts,
                    preview: decoded.preview,
                    animated: decoded.animated,
                    source_digest,
                    bytes: size,
                }),
                None => Outcome::Refused {
                    error: MediaError::Corrupt,
                    bytes: Some(size),
                    format: Some(decoded.facts.format),
                },
            }
        }
        Err(MediaError::Cancelled) => Outcome::Cancelled,
        Err(error) => Outcome::Refused {
            error,
            bytes: Some(size),
            format: media::sniff(&bytes),
        },
    }
}

/// The viewer's place and opener: a file side or a description occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ViewerAt {
    File {
        file: FileId,
        side: Side,
        from: Side,
    },
    Description(usize),
    Artifact(u64, usize),
    Video(ImageKey),
}

/// The open review's images and viewer. File sides have fixed return handles;
/// each description occurrence owns its own handle for the life of the review.
pub(crate) struct MediaView {
    pub store: Option<MediaStore>,
    compare: comparison::Comparison,
    slots: DecodeSlots,
    video_budget: VideoBudget,
    pub description: Option<Description>,
    pub description_epoch: u64,
    pub artifact_media: Option<ArtifactMedia>,
    pub artifact_epoch: u64,
    generation: u64,
    pub viewer: Option<ViewerAt>,
    pub load_focus: FocusHandle,
    pub file_keys: PictureKeys,
    file_exposure: usize,
    file_press: crate::design::PromptPress,
    copy_press: [crate::design::PromptPress; 2],
    pub compare_scroll: ScrollHandle,
    reset_card_focus: bool,
    cards: [AnchorSlot; 2],
    pub before_focus: FocusHandle,
    pub after_focus: FocusHandle,
    pub viewer_focus: FocusHandle,
    playback: playback::Playback,
    #[cfg(test)]
    pub playback_pulls: usize,
    pub(crate) playback_focus: [FocusHandle; 3],
    video_focus: [FocusHandle; 4],
    movie_opening: usize,
    playback_gate: Arc<smol::lock::Mutex<()>>,
    /// Decoded bytes a review keeps; tests lower it to make retiring happen.
    pub limit: u64,
    retired: Vec<Arc<RenderImage>>,
}

impl MediaView {
    pub fn new(cx: &mut App) -> Self {
        Self {
            store: None,
            compare: comparison::Comparison::new(cx),
            description: None,
            description_epoch: 0,
            artifact_media: None,
            artifact_epoch: 0,
            slots: cx.default_global::<DecodeSlots>().clone(),
            video_budget: Default::default(),
            generation: 0,
            viewer: None,
            load_focus: cx.focus_handle(),
            file_keys: PictureKeys::default(),
            file_exposure: 0,
            file_press: Default::default(),
            copy_press: Default::default(),
            compare_scroll: ScrollHandle::new(),
            reset_card_focus: false,
            cards: Default::default(),
            before_focus: cx.focus_handle(),
            after_focus: cx.focus_handle(),
            viewer_focus: cx.focus_handle(),
            playback: Default::default(),
            #[cfg(test)]
            playback_pulls: 0,
            playback_focus: std::array::from_fn(|_| cx.focus_handle()),
            video_focus: std::array::from_fn(|_| cx.focus_handle()),
            movie_opening: 0,
            playback_gate: Default::default(),
            limit: RETAINED_BYTES,
            retired: Vec::new(),
        }
    }

    fn reset_comparison(&mut self) {
        if let Some(store) = &mut self.store {
            self.compare.reset(store, None);
        }
        self.compare_scroll.set_offset(Default::default());
        self.reset_card_focus = true;
    }

    pub fn select(&mut self, file: &FileId) {
        self.interrupt_file_press();
        if matches!(&self.viewer, Some(ViewerAt::File { file: shown, .. }) if shown != file) {
            self.stop_playback();
            self.viewer = None;
        }
        if let Some(store) = &mut self.store
            && store.select(file)
        {
            // End a pending action without withdrawing visible picture demand.
            if let Some(description) = &mut self.description {
                description.interrupt();
            }
            self.reset_comparison();
        }
    }

    /// The window can be gone before the app quits. Wait on the shared slots, not the view.
    pub fn drain(cx: &mut App) -> impl Future<Output = ()> + use<> {
        let slots = cx.default_global::<DecodeSlots>().clone();
        slots.shutdown.cancel();
        slots.drain()
    }

    // Closing the window has no following render to drain retired textures.
    pub(crate) fn shutdown(&mut self, mut window: Option<&mut gpui_kit::Window>, cx: &mut App) {
        self.close();
        for image in self.take_retired() {
            cx.drop_image(image, window.as_deref_mut());
        }
    }

    /// Ends the current review's images: in-flight work is cancelled and its results will
    /// be dropped, and every decoded image waits for `release`.
    pub fn close(&mut self) {
        self.interrupt_file_press();
        self.generation += 1;
        self.description_epoch += 1;
        self.artifact_epoch += 1;
        self.stop_playback();
        self.description = None;
        self.artifact_media = None;
        self.viewer = None;
        self.reset_comparison();
        if let Some(mut store) = self.store.take() {
            self.retired.extend(store.close());
        }
    }

    /// The source ID fixes file order and paths, but not the supplemental listing.
    /// Return focus to the reader if the viewer lost its evidence.
    pub fn refresh(&mut self, old: &Snapshot, new: &Snapshot) -> bool {
        self.interrupt_file_press();
        if matches!(self.viewer, Some(ViewerAt::Video(_))) {
            self.stop_playback();
            self.viewer = None;
        }
        let Some(store) = &mut self.store else {
            return false;
        };
        // Occurrence sources refer to the exact snapshot allocation. A new body
        // must not inherit permissions or evict unchanged file previews.
        if self.description.take().is_some() {
            self.description_epoch += 1;
            store.clear_description();
            if matches!(self.viewer, Some(ViewerAt::Description(_))) {
                self.viewer = None;
            }
        }
        if self.artifact_media.take().is_some() {
            self.artifact_epoch += 1;
            store.clear_artifact();
            if matches!(self.viewer, Some(ViewerAt::Artifact(..))) {
                self.viewer = None;
            }
        }
        let mut closed_viewer = false;
        let mut reset_pair = false;
        for (before, after) in old.patch.files.iter().zip(&new.patch.files) {
            if before.image_proof == after.image_proof {
                continue;
            }
            reset_pair |= store.invalidate(&after.id, candidate(new, after));
            if matches!(self.viewer.as_ref(), Some(ViewerAt::File {file, ..}) if *file == after.id)
            {
                self.viewer = None;
                closed_viewer = true;
            }
        }
        if closed_viewer {
            self.stop_playback();
        }
        if reset_pair {
            self.reset_comparison();
        }
        closed_viewer
    }

    /// The store for `snapshot`, made on first use.
    pub fn store_for(&mut self, snapshot: &Snapshot) -> &mut MediaStore {
        if self
            .store
            .as_ref()
            .is_some_and(|s| s.snapshot() != &snapshot.id)
        {
            self.close();
        }
        let (generation, limit) = (self.generation, self.limit);
        self.store.get_or_insert_with(|| {
            let mut store = MediaStore::new(snapshot.id.clone(), generation, limit);
            store.video_budget = self.video_budget.clone();
            store
        })
    }

    /// Hands back every image retired since the last call, so the caller can remove it from
    /// the window's atlas.
    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        let mut out = std::mem::take(&mut self.retired);
        if let Some(store) = &mut self.store {
            self.compare.retire_failed(store);
            store.retire_failed_posters();
            out.extend(store.take_retired());
        }
        out
    }

    #[cfg(test)]
    pub fn comparison_percent(&self) -> u8 {
        self.compare.percent
    }

    #[cfg(test)]
    pub fn comparison_output(&self) -> Option<Arc<RenderImage>> {
        self.compare.output().map(|o| o.image.clone())
    }

    /// Images decoded and not yet retired.
    #[cfg(test)]
    pub fn live(&self) -> usize {
        self.store.as_ref().map_or(0, MediaStore::live)
    }

    pub fn file_action_focused(&self, window: &gpui_kit::Window) -> bool {
        self.load_focus.is_focused(window)
            || self.before_focus.is_focused(window)
            || self.after_focus.is_focused(window)
    }

    pub fn card_focus(&self, side: Side) -> &FocusHandle {
        match side {
            Side::Left => &self.before_focus,
            Side::Right => &self.after_focus,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
