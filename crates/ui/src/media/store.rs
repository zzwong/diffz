//! One store per open review for its decoded images.
//!
//! The file pair and visible description pictures share one queue and byte limit. At most
//! [`MAX_IN_FLIGHT`] reads and decodes run at once; a request for a file the reader has
//! already left is dropped before it starts. Each request carries the review's generation, so
//! a result that arrives after the review was replaced is thrown away. Decoded pixels are
//! kept up to a byte limit, and the image shown least recently is retired first. A retired
//! image is handed back through [`MediaStore::take_retired`], because GPUI keeps a texture in
//! its atlas until `drop_image` removes it; dropping the last reference is not enough.
//!
//! File keys use a side, not a blob's object ID: Git records no object ID for a renamed
//! file whose content is unchanged or for an untracked file, and the blob read does not
//! report the ID it resolved. The store belongs to one snapshot, so the key needs no snapshot.
mod video;
use diffz_core::{
    domain::{FileId, Side, SnapshotId},
    media::{ImageFacts, ImageFormat, MediaError, PreviewSize},
    provider::Cancellation,
};
use gpui_kit::{RenderImage, SharedString};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
};
pub(crate) use video::*;

/// Decoded pixels a review keeps before it retires the image shown least recently.
pub(crate) const RETAINED_BYTES: u64 = 192 * 1024 * 1024;
/// Reads and decodes that may run at once.
pub(crate) const MAX_IN_FLIGHT: usize = 2;

/// A store limits what it dispatches. Only the background task knows when a
/// synchronous codec has actually stopped, even after its store has gone away.
#[derive(Clone)]
pub(super) struct DecodeSlots {
    permits: Arc<smol::lock::Semaphore>,
    running: Arc<std::sync::RwLock<()>>,
    // Discovery is cached process-wide. Closing one review must not cancel it for another.
    pub(super) shutdown: Cancellation,
}

impl gpui_kit::Global for DecodeSlots {}

impl Default for DecodeSlots {
    fn default() -> Self {
        Self {
            permits: Arc::new(smol::lock::Semaphore::new(MAX_IN_FLIGHT)),
            running: Arc::default(),
            shutdown: Cancellation::default(),
        }
    }
}

impl DecodeSlots {
    /// A slot stays held until the synchronous runner has terminated and reaped its child.
    pub async fn drain(self) {
        // GPUI times out asynchronous quit handlers. Once every view has
        // signalled cancellation, wait synchronously for the process runners.
        drop(self.running.write());
        let mut permits = Vec::with_capacity(MAX_IN_FLIGHT);
        for _ in 0..MAX_IN_FLIGHT {
            permits.push(self.permits.acquire().await);
        }
    }

    pub async fn run<T>(&self, work: impl FnOnce() -> T) -> T {
        let _permit = self.permits.acquire().await;
        let _running = self.running.read().expect("media runner barrier");
        work()
    }
}

#[cfg(test)]
pub(crate) fn hold_decode_slots(
    cx: &mut gpui_kit::App,
) -> [smol::lock::SemaphoreGuardArc; MAX_IN_FLIGHT] {
    let slots = cx.default_global::<DecodeSlots>();
    std::array::from_fn(|_| slots.permits.try_acquire_arc().unwrap())
}

#[cfg(test)]
pub(crate) fn hold_next_decode_slot(
    cx: &mut gpui_kit::App,
) -> gpui_kit::Task<smol::lock::SemaphoreGuardArc> {
    let permits = cx.default_global::<DecodeSlots>().permits.clone();
    cx.background_executor()
        .spawn(async move { permits.acquire_arc().await })
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ImageKey {
    File {
        file: FileId,
        side: Side,
    },
    /// Index in this generation's projection, never an address or file path.
    Description(usize),
    /// Description epoch and original Markdown byte offset.
    Video(u64, usize),
    /// Artifact projection epoch and part index, never an address or file path.
    Artifact(u64, usize),
}

/// A decoded image ready to paint.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ready {
    pub image: Arc<RenderImage>,
    pub facts: ImageFacts,
    /// Unpadded texture dimensions. Use `facts` only for source information.
    pub preview: PreviewSize,
    pub animated: bool,
    /// A working-tree path can change between preview and Play.
    pub source_digest: Option<String>,
    /// The size of the file the image was decoded from.
    pub bytes: u64,
}

impl Ready {
    pub fn note(&self) -> crate::design::PreviewNote {
        crate::design::PreviewNote::new(self.facts, self.preview, self.animated)
    }
}

/// What one side of an image file is, as far as the store knows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ImageState {
    Pending,
    Ready(Ready),
    Poster(StoredPoster),
    /// The file does not exist on this side.
    Missing,
    /// The file is over a limit or is not a drawable image. `bytes` is its size when known,
    /// `format` the one its first bytes declare.
    Refused {
        error: MediaError,
        bytes: Option<u64>,
        format: Option<ImageFormat>,
    },
    /// Evicting a rejected texture must not erase the file's size or format.
    DeviceRejected {
        facts: ImageFacts,
        bytes: u64,
    },
    /// The file could not be read, with the reason the read gave.
    Failed(SharedString),
}

/// What one read and decode produced, on its way to the store.
#[derive(Debug)]
pub(crate) enum Outcome {
    Decoded(Ready),
    Poster(VideoResult),
    Missing,
    Refused {
        error: MediaError,
        bytes: Option<u64>,
        format: Option<ImageFormat>,
    },
    Failed(String),
    /// The review closed, or a file switch cancelled queued work or an ongoing decode.
    Cancelled,
}

/// A read and decode to start.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub key: ImageKey,
    pub generation: u64,
    pub cancel: Cancellation,
    /// A file switch cancels queued work, hosted reads and decoding between rows.
    pub selection: Cancellation,
}

struct Entry {
    state: ImageState,
    presentation: crate::design::Presentation,
    /// When the image was last on screen, from the store's own clock.
    shown: u64,
}

/// A charge for one padded output, from dispatch through its last paint.
pub(super) struct Reservation(u64);

pub(crate) struct MediaStore {
    snapshot: SnapshotId,
    generation: u64,
    cancel: Cancellation,
    limit: u64,
    reserved: u64,
    entries: HashMap<ImageKey, Entry>,
    /// Bytes needed to retry a still or offer a fresh poster Load. Never a grant.
    pressure: HashMap<ImageKey, u64>,
    pub(super) video_budget: VideoBudget,
    video_loads: HashMap<ImageKey, VideoLoad>,
    video_visible: Vec<ImageKey>,
    /// The covered panel still draws these entries, but cannot request them.
    suspended: HashSet<ImageKey>,
    video_pin: Option<ImageKey>,
    allowed: HashSet<FileId>,
    waiting: VecDeque<ImageKey>,
    // Keep the key reserved until the runner returns, even after invalidation.
    in_flight: HashMap<ImageKey, Cancellation>,
    on_screen: Option<FileId>,
    visible: Vec<usize>,
    artifact_visible: Vec<(u64, usize)>,
    viewer: Vec<usize>,
    artifact_viewer: Option<(u64, usize)>,
    selection: Cancellation,
    clock: u64,
    retained: u64,
    retired: Vec<Arc<RenderImage>>,
    closed: bool,
}

impl MediaStore {
    pub fn new(snapshot: SnapshotId, generation: u64, limit: u64) -> Self {
        Self {
            snapshot,
            generation,
            cancel: Cancellation::default(),
            limit,
            reserved: 0,
            entries: HashMap::new(),
            pressure: HashMap::new(),
            video_budget: Default::default(),
            video_loads: HashMap::new(),
            video_visible: Vec::new(),
            suspended: HashSet::new(),
            video_pin: None,
            allowed: HashSet::new(),
            waiting: VecDeque::new(),
            in_flight: HashMap::new(),
            on_screen: None,
            visible: Vec::new(),
            artifact_visible: Vec::new(),
            viewer: Vec::new(),
            artifact_viewer: None,
            selection: Cancellation::default(),
            clock: 0,
            retained: 0,
            retired: Vec::new(),
            closed: false,
        }
    }

    pub fn snapshot(&self) -> &SnapshotId {
        &self.snapshot
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Fires when the store closes, so reads and decodes still running for it stop early.
    #[cfg(test)]
    pub fn cancellation(&self) -> &Cancellation {
        &self.cancel
    }

    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// Listing evidence can change without changing the patch or the user's choice.
    /// Return whether the visible comparison also needs to be reset.
    pub(super) fn invalidate(&mut self, file: &FileId, eligible: bool) -> bool {
        if !eligible {
            self.allowed.remove(file);
        }
        let current = self.on_screen.as_ref() == Some(file);
        if current {
            self.selection.cancel();
            self.selection = Cancellation::default();
            self.waiting
                .retain(|key| !matches!(key, ImageKey::File { .. }));
        }
        for side in [Side::Left, Side::Right] {
            self.retire(&ImageKey::File {
                file: file.clone(),
                side,
            });
        }
        current
    }

    /// A file switch leaves the description queue alone, even for a text file.
    /// Returns whether the file changed.
    pub fn select(&mut self, file: &FileId) -> bool {
        if self.on_screen.as_ref() == Some(file) {
            return false;
        }
        self.selection.cancel();
        self.selection = Cancellation::default();
        self.on_screen = Some(file.clone());
        self.prune();
        true
    }

    pub fn suspend_file(&mut self) {
        self.on_screen = None;
        self.selection.cancel();
        self.prune();
    }

    /// Consent belongs to this open review, not the saved snapshot or a cached texture.
    pub fn allow(&mut self, generation: u64, file: &FileId) -> bool {
        !self.closed
            && generation == self.generation
            && self.on_screen.as_ref() == Some(file)
            && self.allowed.insert(file.clone())
    }

    pub fn allowed(&self, file: &FileId) -> bool {
        self.allowed.contains(file)
    }

    /// Ask for both sides on first display and return the work that may start now.
    pub fn show(&mut self, file: &FileId) -> Vec<Job> {
        if self.closed || self.cancel.cancelled() {
            return Vec::new();
        }
        self.clock += 1;
        self.select(file);
        for side in [Side::Left, Side::Right] {
            self.request(ImageKey::File {
                file: file.clone(),
                side,
            });
        }
        self.start()
    }

    fn needed(&self, key: &ImageKey) -> bool {
        match key {
            ImageKey::File { file, .. } => self.on_screen.as_ref() == Some(file),
            ImageKey::Description(i) => self.visible.contains(i) || self.viewer.contains(i),
            ImageKey::Video(..) => self.pinned(key) || self.video_visible.contains(key),
            ImageKey::Artifact(epoch, i) => {
                self.artifact_visible.contains(&(*epoch, *i))
                    || self.artifact_viewer == Some((*epoch, *i))
            }
        }
    }

    fn protected(&self, key: &ImageKey) -> bool {
        self.needed(key) || self.suspended.contains(key)
    }

    fn prune(&mut self) {
        // A covered video keeps its pressure notice. Only leaving the viewport
        // or freeing enough room should bring back its Load action.
        for (key, bytes) in std::mem::take(&mut self.pressure) {
            if self.needed(&key)
                || (matches!(key, ImageKey::Video(..)) && self.suspended.contains(&key))
            {
                self.pressure.insert(key, bytes);
            } else {
                self.entries.remove(&key);
            }
        }
        // An accepted poster belongs to the description, not its viewport.
        for key in std::mem::take(&mut self.waiting) {
            if self.video_loads.contains_key(&key) || self.needed(&key) {
                self.waiting.push_back(key);
            } else {
                self.entries.remove(&key);
            }
        }
        for (key, cancel) in &self.in_flight {
            if matches!(key, ImageKey::Description(_) | ImageKey::Artifact(..)) && !self.needed(key)
            {
                cancel.cancel();
            }
        }
    }

    /// Check at demand time, not between releasing and replacing a charge.
    /// Wait for the new file pair and any earlier retry to settle: their
    /// texture sizes aren't known until decode finishes.
    pub fn can_retry(&self, key: &ImageKey) -> bool {
        if matches!(key, ImageKey::Video(..)) {
            return false;
        }
        self.pressure.get(key).is_some_and(|&bytes| {
            !self
                .entries
                .iter()
                .any(|(k, e)| matches!(e.state, ImageState::Pending) && self.needed(k))
                && bytes <= self.spare()
        })
    }

    fn request(&mut self, key: ImageKey) {
        // Visibility is never demand for a video. Only a fresh Load can
        // supply this single-use approval, even after memory becomes free.
        if matches!(key, ImageKey::Video(..)) {
            if !self.video_loads.contains_key(&key) {
                return;
            }
        } else if self.can_retry(&key) {
            self.retire(&key);
        }
        self.entries
            .entry(key.clone())
            .and_modify(|e| e.shown = self.clock)
            .or_insert_with(|| {
                // A replacement can reuse a cancelled runner's key. Leave the
                // new demand pending; finish will queue it once the slot returns.
                if !self.in_flight.contains_key(&key) {
                    self.waiting.push_back(key);
                }
                Entry {
                    state: ImageState::Pending,
                    presentation: Default::default(),
                    shown: self.clock,
                }
            });
    }

    pub fn pin(&mut self, viewer: Option<usize>) {
        self.viewer = viewer.into_iter().collect();
        self.prune();
    }

    pub fn pin_artifact(&mut self, viewer: Option<(u64, usize)>) {
        self.artifact_viewer = viewer;
        self.prune();
    }

    /// Both occurrences have already passed their own access checks. A tall
    /// partner may be off screen, or its texture may have been retired.
    pub fn pin_pair(&mut self, pair: [usize; 2]) -> Vec<Job> {
        if self.closed {
            return Vec::new();
        }
        self.viewer = pair.to_vec();
        self.suspend_panel();
        for i in pair {
            self.request(ImageKey::Description(i));
        }
        self.start()
    }

    pub fn viewer_pair(&self) -> Option<[usize; 2]> {
        self.viewer.as_slice().try_into().ok()
    }

    pub fn suspend_panel(&mut self) {
        self.suspend_description_panel();
        self.suspend_artifact_panel();
    }

    pub fn suspend_description_panel(&mut self) {
        // More than one overlay or activation event can precede the next layout.
        self.suspended
            .extend(self.visible.drain(..).map(ImageKey::Description));
        self.suspended.extend(self.video_visible.drain(..));
        self.prune();
    }

    pub fn suspend_artifact_panel(&mut self) {
        self.suspended.extend(
            self.artifact_visible
                .drain(..)
                .map(|(epoch, i)| ImageKey::Artifact(epoch, i)),
        );
        self.prune();
    }

    pub fn has_suspended_media(&self) -> bool {
        !self.suspended.is_empty()
    }

    pub fn forget_panel(&mut self) {
        self.suspended.clear();
        self.prune();
    }

    pub(super) fn clear_description(&mut self) {
        self.video_loads.clear();
        for (key, token) in &self.in_flight {
            if matches!(key, ImageKey::Video(..)) {
                token.cancel();
            }
        }
        self.video_pin = None;
        self.pin(None);
        self.suspend_panel();
        self.forget_panel();
        let pictures: Vec<_> = self
            .entries
            .keys()
            .filter(|key| matches!(key, ImageKey::Description(_) | ImageKey::Video(..)))
            .cloned()
            .collect();
        for key in pictures {
            self.retire(&key);
        }
    }

    pub(super) fn clear_artifact(&mut self) {
        self.artifact_viewer = None;
        self.artifact_visible.clear();
        self.suspended
            .retain(|k| !matches!(k, ImageKey::Artifact(..)));
        for (key, token) in &self.in_flight {
            if matches!(key, ImageKey::Artifact(..)) {
                token.cancel();
            }
        }
        self.prune();
        let pictures: Vec<_> = self
            .entries
            .keys()
            .filter(|key| matches!(key, ImageKey::Artifact(..)))
            .cloned()
            .collect();
        for key in pictures {
            self.retire(&key);
        }
    }

    pub fn show_artifact(&mut self, epoch: u64, visible: Vec<usize>) -> Vec<Job> {
        if self.closed || self.cancel.cancelled() {
            return Vec::new();
        }
        self.clock += 1;
        self.suspended
            .retain(|k| !matches!(k, ImageKey::Artifact(..)));
        self.artifact_visible = visible.into_iter().map(|i| (epoch, i)).collect();
        self.prune();
        for i in 0..self.artifact_visible.len() {
            let (ep, idx) = self.artifact_visible[i];
            self.request(ImageKey::Artifact(ep, idx));
        }
        self.start()
    }

    /// Replace just the panel's demand. Scrolling must not unpin an open picture.
    pub fn show_description(&mut self, visible: Vec<usize>) -> Vec<Job> {
        if self.closed || self.cancel.cancelled() {
            return Vec::new();
        }
        self.clock += 1;
        self.suspended.clear();
        self.visible = visible;
        self.prune();
        for i in 0..self.visible.len() {
            self.request(ImageKey::Description(self.visible[i]));
        }
        self.start()
    }

    fn start(&mut self) -> Vec<Job> {
        let mut jobs = Vec::new();
        while self.in_flight.len() < MAX_IN_FLIGHT {
            let Some(key) = self.waiting.pop_front() else {
                break;
            };
            let (cancel, selection) = match key {
                ImageKey::File { .. } => (self.cancel.clone(), self.selection.clone()),
                ImageKey::Video(..) if !self.reserve_video(&key) => {
                    if self.video_loads.contains_key(&key) {
                        self.waiting.push_front(key);
                        break;
                    }
                    continue;
                }
                ImageKey::Description(_) | ImageKey::Video(..) | ImageKey::Artifact(..) => {
                    let token = Cancellation::default();
                    (token.clone(), token)
                }
            };
            let old = self.in_flight.insert(key.clone(), selection.clone());
            debug_assert!(old.is_none());
            jobs.push(Job {
                key,
                generation: self.generation,
                cancel,
                selection,
            });
        }
        jobs
    }

    #[cfg(test)]
    pub fn finish(&mut self, generation: u64, key: &ImageKey, outcome: Outcome) -> Vec<Job> {
        self.finish_with_reclaim(generation, key, outcome, |_, _| {})
    }

    /// Only a current, wanted picture can reclaim space from a comparison.
    /// Its padded size isn't known when the read starts.
    pub(super) fn finish_with_reclaim(
        &mut self,
        generation: u64,
        key: &ImageKey,
        outcome: Outcome,
        reclaim: impl FnOnce(&mut Self, u64),
    ) -> Vec<Job> {
        if generation != self.generation || self.closed {
            return Vec::new();
        }
        let Some(token) = self.in_flight.remove(key) else {
            return Vec::new();
        };
        // A refresh can remove the pending entry before the old read returns.
        if !self.entries.contains_key(key) {
            drop(outcome);
            return self.start();
        }
        let outcome = if token.cancelled() || self.cancel.cancelled() {
            drop(outcome);
            Outcome::Cancelled
        } else {
            outcome
        };
        let state = match outcome {
            Outcome::Poster(result) => Some(self.publish(result)),
            Outcome::Cancelled if matches!(key, ImageKey::Video(..)) => None,
            Outcome::Decoded(ready) => {
                let bytes = held(&ready.image);
                if matches!(key, ImageKey::Description(_) | ImageKey::Artifact(..))
                    && self.needed(key)
                {
                    reclaim(self, bytes);
                }
                self.retained += bytes;
                Some(ImageState::Ready(ready))
            }
            Outcome::Missing => Some(ImageState::Missing),
            Outcome::Refused {
                error,
                bytes,
                format,
            } => Some(ImageState::Refused {
                error,
                bytes,
                format,
            }),
            Outcome::Failed(reason) => Some(ImageState::Failed(reason.into())),
            // The reader can return while the abandoned job still owns its pending entry.
            Outcome::Cancelled if !self.cancel.cancelled() && self.needed(key) => {
                if token.cancelled() {
                    self.waiting.push_back(key.clone());
                    Some(ImageState::Pending)
                } else {
                    // A service refusal without a demand change is not a retry signal.
                    Some(ImageState::Failed("Image unavailable.".into()))
                }
            }
            Outcome::Cancelled => None,
        };
        match state {
            Some(state) => {
                // The first side may have failed before its peer finished decoding.
                // Equal padded sizes share one outcome, including on a cached revisit.
                let mut presentation = Default::default();
                if let ImageKey::File { file, side } = key {
                    let other = ImageKey::File {
                        file: file.clone(),
                        side: match side {
                            Side::Left => Side::Right,
                            Side::Right => Side::Left,
                        },
                    };
                    if let (ImageState::Ready(a), Some(b)) = (&state, self.ready(&other))
                        && a.image.size(0) == b.image.size(0)
                    {
                        presentation = self.presentation(&other);
                    }
                }
                let entry = self.entries.get_mut(key).expect("pending image");
                entry.presentation = presentation;
                if let ImageState::Ready(old) = std::mem::replace(&mut entry.state, state) {
                    self.retained -= held(&old.image);
                    self.retire_still(old.image);
                }
            }
            None => {
                self.entries.remove(key);
            }
        }
        self.trim(Some(key));
        self.start()
    }

    /// Make room for one stream without evicting either still on screen.
    pub fn reserve_playback(&mut self, bytes: u64) -> bool {
        if bytes != 0 && (self.closed || self.cancel.cancelled() || bytes > self.available()) {
            return false;
        }
        self.reserved = bytes;
        self.trim(None);
        true
    }

    fn used(&self) -> u64 {
        self.retained + self.reserved + self.video_budget.outstanding()
    }

    fn over_limit(&self) -> bool {
        self.used() > self.limit
    }

    // Capacity after reclaiming unpinned textures, before playback. A new stream
    // replaces that charge; a derived output must fit alongside it. Derived
    // work is already in retained and has no evictable store entry.
    fn available(&self) -> u64 {
        self.capacity(Self::pinned)
    }

    /// Space after reclaiming only cold textures, with all charges in place.
    fn spare(&self) -> u64 {
        self.capacity(Self::needed).saturating_sub(self.reserved)
    }

    pub(super) fn fits_only_after_release(&self, bytes: u64, charge: &Reservation) -> bool {
        let spare = self.spare();
        bytes > spare && bytes - spare <= charge.0
    }

    fn capacity(&self, protect: fn(&Self, &ImageKey) -> bool) -> u64 {
        let evictable: u64 = self
            .entries
            .iter()
            .filter(|(key, _)| !protect(self, key))
            .filter_map(|(_, entry)| match &entry.state {
                ImageState::Ready(ready) => Some(held(&ready.image)),
                // Retiring the source leaves the texture charged until its last paint.
                ImageState::Poster(p) => Some(p.reclaimable()),
                _ => None,
            })
            .sum();
        self.limit
            .saturating_sub(self.retained - evictable + self.video_budget.outstanding())
    }

    fn pinned(&self, key: &ImageKey) -> bool {
        match key {
            ImageKey::File { .. } => self.needed(key),
            ImageKey::Description(i) => self.viewer.contains(i),
            ImageKey::Video(..) => self.video_pin.as_ref() == Some(key),
            ImageKey::Artifact(epoch, i) => self.artifact_viewer == Some((*epoch, *i)),
        }
    }

    /// Evict cold textures first, then visible thumbnails. Leave a stable notice
    /// instead of requesting a visible picture that cannot fit on every frame.
    fn trim(&mut self, incoming: Option<&ImageKey>) {
        while self.over_limit() {
            let oldest = self
                .entries
                .iter()
                .filter(|(key, entry)| {
                    self.video_pin.as_ref() != Some(*key)
                        && matches!(entry.state, ImageState::Ready(_) | ImageState::Poster(_))
                })
                .min_by_key(|(key, entry)| {
                    // Keep an existing picture over a late sibling. A panel
                    // frame stamps all its pictures with the same clock, so
                    // prefer earlier occurrences when a pin forces eviction.
                    let (viewer, position) = match key {
                        ImageKey::Description(i) => (self.viewer.contains(i), *i),
                        ImageKey::File { side, .. } => (false, *side as usize),
                        ImageKey::Video(_, offset) => (false, *offset),
                        ImageKey::Artifact(epoch, i) => {
                            (self.artifact_viewer == Some((*epoch, *i)), *i)
                        }
                    };
                    (
                        self.protected(key),
                        self.pinned(key),
                        viewer,
                        Some(*key) != incoming,
                        entry.shown,
                        std::cmp::Reverse(position),
                    )
                });
            let Some((key, _)) = oldest else {
                break;
            };
            self.evict(key.clone());
        }
    }

    fn evict(&mut self, key: ImageKey) {
        let entry = &self.entries[&key];
        let ImageState::Ready(ready) = &entry.state else {
            // Eviction restores Load, never a retryable pressure notice.
            self.retire(&key);
            return;
        };
        let bytes = held(&ready.image);
        let rejection = entry.presentation.failed().then(|| match key {
            ImageKey::File { .. } => ImageState::DeviceRejected {
                facts: ready.facts,
                bytes: ready.bytes,
            },
            ImageKey::Description(_) | ImageKey::Artifact(..) => {
                ImageState::Failed(crate::design::DEVICE_NOTICE.into())
            }
            ImageKey::Video(..) => unreachable!("video is not a still"),
        });
        self.retire(&key);
        let state = if let Some(failure) = rejection {
            failure
        } else if self.needed(&key) {
            self.pressure.insert(key.clone(), bytes);
            ImageState::Failed("The image preview would exceed the memory limit.".into())
        } else {
            return;
        };
        self.entries.insert(
            key,
            Entry {
                shown: self.clock,
                presentation: Default::default(),
                state,
            },
        );
    }

    fn retire(&mut self, key: &ImageKey) {
        self.pressure.remove(key);
        match self.entries.remove(key).map(|entry| entry.state) {
            Some(ImageState::Ready(ready)) => {
                self.retained -= held(&ready.image);
                self.retire_still(ready.image);
            }
            Some(ImageState::Poster(p)) => {
                self.retained -= p.bytes;
                self.video_budget.retire_poster(&p);
                self.retired.push(p.image);
            }
            _ => (),
        }
    }

    fn retire_still(&mut self, image: Arc<RenderImage>) {
        self.video_budget.retiring(&image, false);
        self.retired.push(image);
    }

    pub(super) fn reserve(&mut self, bytes: u64) -> Option<Reservation> {
        if self.closed
            || self.cancel.cancelled()
            || bytes > self.available().saturating_sub(self.reserved)
        {
            return None;
        }
        self.retained += bytes;
        self.trim(None);
        if self.over_limit() {
            self.retained -= bytes;
            return None;
        }
        Some(Reservation(bytes))
    }

    pub(super) fn retire_derived(
        &mut self,
        reservation: Reservation,
        image: Option<Arc<RenderImage>>,
    ) {
        self.retained -= reservation.0;
        if let Some(image) = image {
            debug_assert_eq!(held(&image), reservation.0);
            self.retire_still(image);
        }
    }

    pub(crate) fn presentation(&self, key: &ImageKey) -> crate::design::Presentation {
        self.entries[key].presentation.clone()
    }

    pub fn state(&self, key: &ImageKey) -> Option<&ImageState> {
        self.entries.get(key).map(|entry| &entry.state)
    }

    pub fn ready(&self, key: &ImageKey) -> Option<&Ready> {
        match self.state(key)? {
            ImageState::Ready(ready) => Some(ready),
            _ => None,
        }
    }

    /// Images decoded and still held.
    #[cfg(test)]
    pub fn live(&self) -> usize {
        self.entries
            .values()
            .filter(|entry| matches!(entry.state, ImageState::Ready(_) | ImageState::Poster(_)))
            .count()
    }

    #[cfg(test)]
    pub fn playback_reserved(&self) -> u64 {
        self.reserved
    }

    /// Bytes of decoded pixels held.
    #[cfg(test)]
    pub fn retained(&self) -> u64 {
        self.retained
    }

    /// Images retired since the last call. Each must be removed from the window's atlas.
    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    /// Cancels the work still running and returns every image the store held, retired or
    /// not, for removal from the atlas. A closed store reads nothing more.
    pub fn close(&mut self) -> Vec<Arc<RenderImage>> {
        self.closed = true;
        self.cancel.cancel();
        self.selection.cancel();
        self.allowed.clear();
        self.pressure.clear();
        self.suspended.clear();
        self.video_pin = None;
        for (key, token) in self.in_flight.drain() {
            if !matches!(key, ImageKey::File { .. }) {
                token.cancel();
            }
        }
        self.waiting.clear();
        self.video_loads.clear();
        self.reserved = 0;
        let mut out = std::mem::take(&mut self.retired);
        for (_, entry) in self.entries.drain() {
            match entry.state {
                ImageState::Ready(ready) => {
                    self.video_budget.retiring(&ready.image, false);
                    out.push(ready.image);
                }
                ImageState::Poster(p) => {
                    self.video_budget.retire_poster(&p);
                    out.push(p.image);
                }
                _ => (),
            }
        }
        self.retained = 0;
        out
    }
}

/// The bytes a texture holds in memory and in the atlas.
fn held(image: &RenderImage) -> u64 {
    let size = image.size(0);
    size.width.0.max(0) as u64 * size.height.0.max(0) as u64 * 4
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::texture_bytes;
    use diffz_core::media::{ImageFacts, ImageFormat};

    fn key(file: &str, side: Side) -> ImageKey {
        ImageKey::File {
            file: FileId(file.into()),
            side,
        }
    }

    pub(super) fn picture(width: u32, height: u32) -> Outcome {
        let decoded = diffz_core::media::Decoded {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width,
                height,
            },
            preview: PreviewSize { width, height },
            animated: false,
            rgba: vec![0; width as usize * height as usize * 4],
        };
        Outcome::Decoded(Ready {
            image: crate::design::texture(&decoded).unwrap(),
            facts: decoded.facts,
            preview: decoded.preview,
            animated: decoded.animated,
            source_digest: None,
            bytes: 100,
        })
    }

    fn finish_all(store: &mut MediaStore, jobs: Vec<Job>, outcome: impl Fn() -> Outcome) -> usize {
        let mut pending = jobs;
        let mut finished = 0;
        while let Some(job) = pending.pop() {
            assert!(store.in_flight() <= MAX_IN_FLIGHT);
            pending.extend(store.finish(job.generation, &job.key, outcome()));
            finished += 1;
        }
        finished
    }

    #[test]
    fn a_stale_load_action_cannot_grant_consent() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 2, RETAINED_BYTES);
        let file = FileId("portrait".into());
        store.select(&file);
        assert!(!store.allow(1, &file));
        assert!(!store.allow(2, &FileId("other".into())));
        assert!(!store.allowed(&file));
        assert!(store.allow(2, &file));
        assert!(store.allowed(&file));
        store.close();
        assert!(!store.allowed(&file));
        assert!(!store.allow(2, &file));
    }

    #[test]
    fn showing_a_file_asks_for_both_sides_and_nothing_else() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, RETAINED_BYTES);
        let jobs = store.show(&FileId("a.png".into()));
        let keys: Vec<_> = jobs.iter().map(|j| j.key.clone()).collect();
        assert_eq!(keys, [key("a.png", Side::Left), key("a.png", Side::Right)]);
        assert!(matches!(store.state(&keys[0]), Some(ImageState::Pending)));
        assert!(store.show(&FileId("a.png".into())).is_empty(), "asked once");
    }

    #[test]
    fn at_most_two_decodes_run_and_a_file_left_behind_is_not_read() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, RETAINED_BYTES);
        let first = store.show(&FileId("a.png".into()));
        assert_eq!(first.len(), 2);
        let second = store.show(&FileId("b.png".into()));
        assert!(second.is_empty(), "both slots are taken");
        // The reader moves on before b.png's turn comes.
        assert!(store.show(&FileId("c.png".into())).is_empty());
        let mut next = Vec::new();
        for job in first {
            next.extend(store.finish(job.generation, &job.key, picture(4, 4)));
        }
        let keys: Vec<_> = next.iter().map(|j| j.key.clone()).collect();
        assert_eq!(keys, [key("c.png", Side::Left), key("c.png", Side::Right)]);
        assert_eq!(store.state(&key("b.png", Side::Left)), None);
    }

    #[test]
    fn returning_before_cancelled_jobs_finish_retries_both_sides() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, RETAINED_BYTES);
        let file = FileId("first.gif".into());
        let old = store.show(&file);
        assert!(store.show(&FileId("second.webp".into())).is_empty());
        assert!(store.show(&file).is_empty());
        let mut retry = Vec::new();
        for job in old {
            assert!(job.selection.cancelled());
            retry.extend(store.finish(job.generation, &job.key, Outcome::Cancelled));
        }
        assert!(retry.iter().all(|job| !job.selection.cancelled()));
        assert_eq!(finish_all(&mut store, retry, || picture(4, 4)), 2);
        for side in [Side::Left, Side::Right] {
            assert!(store.ready(&key("first.gif", side)).is_some());
            assert!(store.state(&key("second.webp", side)).is_none());
        }
    }

    #[test]
    fn invalidation_discards_queued_work_and_late_pixels_and_sizes() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, RETAINED_BYTES);
        let file = FileId("a.png".into());
        let old = store.show(&file);
        store.invalidate(&file, true);
        assert!(old.iter().all(|job| job.selection.cancelled()));
        assert!(store.show(&file).is_empty());
        let queued = FileId("b.png".into());
        assert!(store.show(&queued).is_empty());
        store.invalidate(&queued, false);
        assert!(store.finish(1, &old[0].key, picture(4, 4)).is_empty());
        let late = Outcome::Refused {
            error: MediaError::Unsupported,
            bytes: Some(0),
            format: None,
        };
        assert!(store.finish(1, &old[1].key, late).is_empty());
        assert!(old.iter().all(|job| store.state(&job.key).is_none()));
        assert_eq!(store.retained(), 0);
        assert_eq!(store.show(&file).len(), 2);
    }

    #[test]
    fn a_result_for_another_review_is_dropped() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 2, RETAINED_BYTES);
        let jobs = store.show(&FileId("a.png".into()));
        let late = store.finish(1, &jobs[0].key, picture(4, 4));
        assert!(late.is_empty());
        assert!(matches!(
            store.state(&jobs[0].key),
            Some(ImageState::Pending)
        ));
        assert_eq!(store.live(), 0);
    }

    #[test]
    fn the_least_recently_shown_image_is_retired_first_and_the_shown_file_never() {
        let one = texture_bytes(10, 10);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, one * 4);
        for name in ["a.png", "b.png", "c.png"] {
            let jobs = store.show(&FileId(name.into()));
            finish_all(&mut store, jobs, || picture(10, 10));
        }
        // Six images do not fit in four; a.png went first, the shown c.png stays.
        assert_eq!(store.live(), 4);
        assert_eq!(store.state(&key("a.png", Side::Left)), None);
        assert!(store.ready(&key("c.png", Side::Right)).is_some());
        assert_eq!(store.take_retired().len(), 2);
        assert!(store.take_retired().is_empty());
    }

    #[test]
    fn playback_shares_the_cache_budget_and_never_evicts_the_current_pair() {
        let one = texture_bytes(10, 10);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, one * 4);
        for path in ["old.gif", "current.gif"] {
            let jobs = store.show(&FileId(path.into()));
            finish_all(&mut store, jobs, || picture(10, 10));
        }
        assert!(store.reserve_playback(one * 2));
        assert_eq!(store.retained(), one * 2);
        assert_eq!(store.take_retired().len(), 2);
        assert!(!store.reserve_playback(one * 3));
        for side in [Side::Left, Side::Right] {
            assert!(store.ready(&key("current.gif", side)).is_some());
        }
    }

    #[test]
    fn derived_and_playback_reservations_share_the_limit_in_either_order() {
        let one = texture_bytes(10, 10);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, one * 4);
        let jobs = store.show(&FileId("current.png".into()));
        finish_all(&mut store, jobs, || picture(10, 10));

        assert!(store.reserve_playback(one * 2));
        assert!(store.reserve(one).is_none());
        assert_eq!(store.retained(), one * 2);
        assert_eq!(store.playback_reserved(), one * 2);
        assert!(store.take_retired().is_empty());

        assert!(store.reserve_playback(0));
        let derived = store.reserve(one).unwrap();
        assert!(!store.reserve_playback(one * 2));
        assert_eq!(store.playback_reserved(), 0);
        assert!(store.reserve_playback(one));
        assert_eq!(store.retained() + store.playback_reserved(), store.limit);
        store.retire_derived(derived, None);
        assert_eq!(store.retained(), one * 2);
        assert_eq!(store.live(), 2);
    }

    #[test]
    fn both_reservation_orders_protect_the_pair_and_viewer_before_evicting_a_thumbnail() {
        let one = texture_bytes(10, 10);
        for playback_first in [false, true] {
            let mut store = MediaStore::new(SnapshotId("s".into()), 1, one * 5);
            let file = FileId("current.png".into());
            let jobs = store.show(&file);
            finish_all(&mut store, jobs, || picture(10, 10));
            let jobs = store.show_description(vec![0, 1]);
            finish_all(&mut store, jobs, || picture(10, 10));
            let viewer = store
                .ready(&ImageKey::Description(0))
                .unwrap()
                .image
                .clone();
            let thumbnail = store
                .ready(&ImageKey::Description(1))
                .unwrap()
                .image
                .clone();
            store.pin(Some(0));
            assert_eq!(store.available(), 2 * one);
            if playback_first {
                assert!(store.reserve_playback(one));
                assert!(store.reserve(one + 1).is_none());
            }
            let charge = store.reserve(one).unwrap();
            if !playback_first {
                assert!(!store.reserve_playback(one + 1));
                assert!(store.take_retired().is_empty());
                assert!(store.reserve_playback(one));
            }
            assert_eq!(store.retained() + store.playback_reserved(), store.limit);
            assert!(store.reserve(1).is_none());
            assert!(!store.reserve_playback(one + 1));
            assert_eq!(store.playback_reserved(), one);
            assert_eq!(store.take_retired(), [thumbnail]);
            assert!(store.show_description(vec![1]).is_empty());
            assert!(store.show(&file).is_empty());
            assert!(!store.invalidate(&FileId("unrelated.png".into()), false));
            assert_eq!(store.live(), 3);
            assert_eq!(
                store.ready(&ImageKey::Description(0)).unwrap().image,
                viewer
            );
            store.clear_description();
            assert_eq!(store.take_retired(), [viewer]);
            assert_eq!(store.retained(), 3 * one);
            assert!(store.invalidate(&file, true));
            assert_eq!(store.take_retired().len(), 2);
            assert_eq!(store.retained(), one);
            let Outcome::Decoded(output) = picture(10, 10) else {
                unreachable!()
            };
            store.retire_derived(charge, Some(output.image.clone()));
            assert_eq!(store.take_retired(), [output.image]);
            assert_eq!(store.retained(), 0);
            assert!(store.close().is_empty());
            assert!(store.reserve(one).is_none());
            assert!(!store.reserve_playback(one));
        }
    }

    #[test]
    fn fifty_files_and_back_stay_within_the_limit_and_closing_releases_every_image() {
        let one = texture_bytes(16, 16);
        let limit = one * 6;
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, limit);
        let names: Vec<String> = (0..50).map(|n| format!("shot-{n}.png")).collect();
        let mut decoded = 0;
        let mut released = 0;
        for name in names.iter().chain(names.iter().rev()) {
            let jobs = store.show(&FileId(name.clone()));
            decoded += finish_all(&mut store, jobs, || picture(16, 16));
            assert!(
                store.retained() <= limit,
                "{} over {limit}",
                store.retained()
            );
            assert!(store.live() <= 6);
            released += store.take_retired().len();
        }
        released += store.close().len();
        assert_eq!(store.live(), 0);
        assert_eq!(store.retained(), 0);
        assert_eq!(released, decoded, "every decoded image is released once");
        assert!(store.cancellation().cancelled());
        assert!(
            store.show(&FileId("shot-0.png".into())).is_empty(),
            "a closed store reads nothing"
        );
    }

    #[test]
    fn file_and_panel_requests_share_two_slots_but_switch_independently() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, RETAINED_BYTES);
        let file = store.show(&FileId("a.png".into()));
        assert!(store.show_description(vec![2, 4, 6, 8]).is_empty());
        let first = store.finish(1, &file[0].key, picture(10, 10));
        assert_eq!(first[0].key, ImageKey::Description(2));
        assert_eq!(store.in_flight(), 2);
        assert!(store.show(&FileId("b.png".into())).is_empty());
        assert!(!first[0].cancel.cancelled());
        assert!(store.show_description(vec![6, 8, 10]).is_empty());
        assert!(first[0].cancel.cancelled());
        assert!(store.state(&ImageKey::Description(4)).is_none());
        let next = store.finish(1, &first[0].key, picture(10, 10));
        assert!(
            store.state(&first[0].key).is_none(),
            "a late successful read was cancelled"
        );
        assert_eq!(finish_all(&mut store, next, || picture(10, 10)), 5);
        store.finish(1, &file[1].key, Outcome::Cancelled);
        for i in [6, 8, 10] {
            assert!(store.ready(&ImageKey::Description(i)).is_some());
        }
        for side in [Side::Left, Side::Right] {
            assert!(store.ready(&key("b.png", side)).is_some());
        }
    }

    #[test]
    fn viewer_and_file_pair_survive_pressure_and_visible_overflow_does_not_retry() {
        let one = texture_bytes(16, 16);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, one * 4 - 1);
        let jobs = store.show_description(vec![1, 2, 3]);
        assert_eq!(finish_all(&mut store, jobs, || picture(16, 16)), 3);
        store.pin(Some(1));
        let jobs = store.show_description(vec![2, 3, 4]);
        finish_all(&mut store, jobs, || picture(16, 16));
        let jobs = store.show(&FileId("b.png".into()));
        finish_all(&mut store, jobs, || picture(16, 16));
        assert_eq!(store.retained(), 3 * one);
        assert_eq!(store.take_retired().len(), 3);
        for i in [2, 3, 4] {
            assert!(matches!(
                store.state(&ImageKey::Description(i)),
                Some(ImageState::Failed(_))
            ));
        }
        assert!(store.show_description(vec![2, 3, 4]).is_empty());
        assert!(store.ready(&ImageKey::Description(1)).is_some());
        for side in [Side::Left, Side::Right] {
            assert!(store.ready(&key("b.png", side)).is_some());
        }
        store.pin(None);
        let jobs = store.show_description(vec![5]);
        finish_all(&mut store, jobs, || picture(16, 16));
        assert!(store.state(&ImageKey::Description(1)).is_none());
        assert_eq!(store.take_retired().len(), 1);
        store.select(&FileId("notes.txt".into()));
        let jobs = store.show_description(vec![2, 3, 4]);
        assert_eq!(finish_all(&mut store, jobs, || picture(16, 16)), 3);
        for i in [2, 3, 4] {
            assert!(store.ready(&ImageKey::Description(i)).is_some());
        }
        assert_eq!(store.take_retired().len(), 3);
        assert_eq!(store.close().len(), 3);
    }

    #[test]
    fn only_pressure_retries_on_return_or_when_a_pin_leaves() {
        let one = texture_bytes(8, 8);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, one);
        let failures = store.show_description(vec![0, 1]);
        store.finish(1, &failures[0].key, Outcome::Failed("Denied.".into()));
        store.finish(
            1,
            &failures[1].key,
            Outcome::Refused {
                error: MediaError::Corrupt,
                bytes: None,
                format: None,
            },
        );
        let jobs = store.show_description(vec![2]);
        finish_all(&mut store, jobs, || picture(8, 8));
        store.pin(Some(2));
        for visible in [vec![0, 1, 3], vec![], vec![0, 1, 3]] {
            let jobs = store.show_description(visible.clone());
            assert_eq!(jobs.len(), usize::from(!visible.is_empty()));
            assert!(jobs.iter().all(|j| j.key == ImageKey::Description(3)));
            finish_all(&mut store, jobs, || picture(8, 8));
            assert!(store.show_description(visible).is_empty());
        }
        store.pin(None);
        let jobs = store.show_description(vec![0, 1, 3]);
        assert_eq!(finish_all(&mut store, jobs, || picture(8, 8)), 1);
        assert!(store.ready(&ImageKey::Description(3)).is_some());
    }

    #[test]
    fn pressure_reclaims_only_the_shortfall_for_a_current_picture() {
        let one = texture_bytes(8, 8);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, 4 * one);
        let jobs = store.show_description(vec![0]);
        finish_all(&mut store, jobs, || picture(8, 8));
        let old = store.reserve(one).unwrap();
        let running = store.reserve(one).unwrap();
        assert!(store.reserve_playback(one));
        let job = store.show_description(vec![1]).pop().unwrap();
        // The offscreen picture can cover one texture without losing the blend.
        assert!(!store.fits_only_after_release(one, &old));
        assert!(store.fits_only_after_release(2 * one, &old));
        assert!(!store.fits_only_after_release(2 * one + 1, &old));

        store.suspend_panel();
        assert!(store.show_description(vec![1]).is_empty());
        let retry = store.finish_with_reclaim(1, &job.key, picture(18, 8), |_, _| {
            panic!("cancelled picture reclaimed a blend")
        });
        assert_eq!(retry.len(), 1);
        store.finish_with_reclaim(
            1,
            &retry[0].key,
            Outcome::Failed("Denied.".into()),
            |_, _| panic!("failed picture reclaimed a blend"),
        );
        assert!(store.take_retired().is_empty());
        store.retire_derived(old, None);
        store.retire_derived(running, None);
        assert_eq!(store.retained(), one);
    }

    #[test]
    fn pressure_retries_only_what_fits_after_competing_work_settles() {
        let one = texture_bytes(8, 8);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, 3 * one);
        let jobs = store.show_description(vec![0, 1, 2]);
        finish_all(&mut store, jobs, || picture(8, 8));
        let first = store.ready(&ImageKey::Description(0)).unwrap().image.id;
        assert!(store.reserve_playback(2 * one));
        assert_eq!(
            store.ready(&ImageKey::Description(0)).unwrap().image.id,
            first
        );
        assert!(store.reserve(2 * one).is_none());
        assert_eq!(store.take_retired().len(), 2);
        assert!(store.reserve_playback(0));
        let charge = store.reserve(2 * one).unwrap();
        assert!(store.show_description(vec![0, 1, 2]).is_empty());
        store.retire_derived(charge, None);
        assert!(store.reserve_playback(one));
        let jobs = store.show_description(vec![0, 1, 2]);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].key, ImageKey::Description(1));
        assert!(store.show_description(vec![0, 1, 2]).is_empty());
        assert_eq!(finish_all(&mut store, jobs, || picture(8, 8)), 1);
        assert!(store.show_description(vec![0, 1, 2]).is_empty());
        assert!(store.reserve_playback(0));
        let jobs = store.show_description(vec![0, 1, 2]);
        assert_eq!(finish_all(&mut store, jobs, || picture(8, 8)), 1);
        assert_eq!(store.live(), 3);
        assert!(store.take_retired().is_empty());
    }

    #[test]
    fn closing_cancels_transport_and_rejects_the_previous_generation_at_the_same_id() {
        let mut store = MediaStore::new(SnapshotId("same".into()), 1, RETAINED_BYTES);
        let old = store.show_description(vec![0, 1, 2]);
        store.close();
        assert!(old.iter().all(|j| j.cancel.cancelled()));
        let mut store = MediaStore::new(SnapshotId("same".into()), 2, RETAINED_BYTES);
        store.show_description(vec![0, 1, 2]);
        for j in old {
            assert!(store.finish(j.generation, &j.key, picture(4, 4)).is_empty());
        }
        assert_eq!(store.in_flight(), 2);
        assert_eq!(store.live(), 0);
    }

    #[test]
    fn replacing_both_sources_while_busy_retries_only_current_demand() {
        let mut store = MediaStore::new(SnapshotId("same".into()), 1, RETAINED_BYTES);
        let file = FileId("a.png".into());
        let pair = store.show(&file);
        assert!(store.show_description(vec![0, 1, 2]).is_empty());
        let old = store.finish(1, &pair[0].key, picture(4, 4));
        assert_eq!(old[0].key, ImageKey::Description(0));
        store.invalidate(&file, true);
        store.clear_description();
        assert!(pair[1].selection.cancelled() && old[0].cancel.cancelled());
        for _ in 0..3 {
            assert!(store.show(&file).is_empty());
            assert!(store.show_description(vec![0, 3, 4]).is_empty());
        }
        let mut next = store.finish(1, &old[0].key, picture(8, 8));
        next.extend(store.finish(1, &pair[1].key, picture(8, 8)));
        assert_eq!(store.live(), 0);
        assert_eq!(store.in_flight(), 2);
        assert_eq!(finish_all(&mut store, next, || picture(4, 4)), 5);
        assert_eq!(store.live(), 5);
        assert_eq!(store.retained(), 5 * texture_bytes(4, 4));
        assert!(store.show(&file).is_empty());
        assert!(store.show_description(vec![0, 3, 4]).is_empty());
        assert!(store.waiting.is_empty());
        assert_eq!(store.in_flight(), 0);
    }

    #[test]
    fn evidence_scrolling_pair_pressure_and_quick_close_share_one_budget() {
        let one = texture_bytes(8, 8);
        let mut store = MediaStore::new(SnapshotId("mixed".into()), 1, 4 * one);
        let file = FileId("file.png".into());
        let jobs = store.show(&file);
        let mut decoded = finish_all(&mut store, jobs, || picture(8, 8));
        let mut retired = 0;
        for i in 4..30 {
            let jobs = store.show_description(vec![i, i + 1, i + 2]);
            decoded += finish_all(&mut store, jobs, || picture(8, 8));
            assert!(store.retained() <= store.limit);
            retired += store.take_retired().len();
            for side in [Side::Left, Side::Right] {
                assert!(store.ready(&key("file.png", side)).is_some());
            }
        }
        let jobs = store.pin_pair([0, 1]);
        assert_eq!(jobs.len(), 2);
        decoded += finish_all(&mut store, jobs, || picture(8, 8));
        assert_eq!(store.viewer_pair(), Some([0, 1]));
        assert_eq!(store.retained(), store.limit);
        assert!(store.reserve(one).is_none());
        for i in 0..2 {
            assert!(store.ready(&ImageKey::Description(i)).is_some());
        }
        store.pin(None);
        let pending = store.pin_pair([2, 3]);
        assert_eq!(pending.len(), 2);
        retired += store.close().len();
        assert_eq!(retired, decoded);
        for job in pending {
            assert!(job.cancel.cancelled());
            assert!(store.finish(1, &job.key, picture(8, 8)).is_empty());
        }
        assert_eq!(store.retained(), 0);
    }

    #[test]
    fn late_file_sides_cannot_evict_the_open_picture_or_overcommit() {
        let one = texture_bytes(8, 8);
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, 3 * one - 1);
        let picture_jobs = store.show_description(vec![0]);
        finish_all(&mut store, picture_jobs, || picture(8, 8));
        store.pin(Some(0));
        store.suspend_panel();
        let file = FileId("file.png".into());
        let jobs = store.show(&file);
        assert_eq!(finish_all(&mut store, jobs, || picture(8, 8)), 2);
        assert!(!store.reserve_playback(one));
        assert!(store.ready(&ImageKey::Description(0)).is_some());
        assert_eq!(store.retained(), 2 * one);
        assert_eq!(store.playback_reserved(), 0);
        assert!(store.show(&file).is_empty());
        assert_eq!(store.take_retired().len(), 1);
        assert_eq!(store.close().len(), 2);
    }

    #[test]
    fn suspension_keeps_queued_files_and_service_cancellation_does_not_spin() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, RETAINED_BYTES);
        let old = store.show_description(vec![0, 1, 2]);
        let file = FileId("file.png".into());
        assert!(store.show(&file).is_empty());
        store.suspend_panel();
        let mut jobs = Vec::new();
        for job in old {
            assert!(job.cancel.cancelled());
            jobs.extend(store.finish(1, &job.key, picture(4, 4)));
        }
        assert_eq!(jobs.len(), 2);
        for job in jobs {
            assert!(matches!(job.key, ImageKey::File { .. }));
            assert!(store.finish(1, &job.key, Outcome::Cancelled).is_empty());
            assert!(matches!(store.state(&job.key), Some(ImageState::Failed(_))));
        }
        assert!(store.show(&file).is_empty());
        assert_eq!(store.in_flight(), 0);
        assert_eq!(store.retained(), 0);
    }

    #[test]
    fn a_missing_or_refused_side_holds_no_pixels() {
        let mut store = MediaStore::new(SnapshotId("s".into()), 1, RETAINED_BYTES);
        let jobs = store.show(&FileId("a.png".into()));
        store.finish(1, &jobs[0].key, Outcome::Missing);
        store.finish(
            1,
            &jobs[1].key,
            Outcome::Refused {
                error: MediaError::TooManyBytes { bytes: 20 << 20 },
                bytes: Some(20 << 20),
                format: None,
            },
        );
        assert_eq!(store.retained(), 0);
        assert!(matches!(
            store.state(&jobs[0].key),
            Some(ImageState::Missing)
        ));
        assert!(matches!(
            store.state(&jobs[1].key),
            Some(ImageState::Refused { .. })
        ));
    }
}
