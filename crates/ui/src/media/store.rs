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
use diffz_core::{
    domain::{FileId, Side, SnapshotId},
    media::{ImageFacts, ImageFormat, MediaError},
    provider::Cancellation,
};
use gpui_kit::{RenderImage, SharedString};
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

/// Decoded pixels a review keeps before it retires the image shown least recently.
pub(crate) const RETAINED_BYTES: u64 = 192 * 1024 * 1024;
/// Reads and decodes that may run at once.
pub(crate) const MAX_IN_FLIGHT: usize = 2;

/// A store limits what it dispatches. Only the background task knows when a
/// synchronous codec has actually stopped, even after its store has gone away.
#[derive(Clone)]
pub(super) struct DecodeSlots(Arc<smol::lock::Semaphore>);

impl gpui_kit::Global for DecodeSlots {}

impl Default for DecodeSlots {
    fn default() -> Self {
        Self(Arc::new(smol::lock::Semaphore::new(MAX_IN_FLIGHT)))
    }
}

impl DecodeSlots {
    pub async fn run<T>(&self, work: impl FnOnce() -> T) -> T {
        let _permit = self.0.acquire().await;
        work()
    }
}

#[cfg(test)]
pub(crate) fn hold_decode_slots(
    cx: &mut gpui_kit::App,
) -> [smol::lock::SemaphoreGuardArc; MAX_IN_FLIGHT] {
    let slots = cx.default_global::<DecodeSlots>();
    std::array::from_fn(|_| slots.0.try_acquire_arc().unwrap())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ImageKey {
    File {
        file: FileId,
        side: Side,
    },
    /// Index in this generation's projection, never an address or file path.
    Description(usize),
}

/// A decoded image ready to paint.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ready {
    pub image: Arc<RenderImage>,
    pub facts: ImageFacts,
    pub animated: bool,
    /// The size of the file the image was decoded from.
    pub bytes: u64,
}

/// What one side of an image file is, as far as the store knows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ImageState {
    Pending,
    Ready(Ready),
    /// The file does not exist on this side.
    Missing,
    /// The file is over a limit or is not a drawable image. `bytes` is its size when known,
    /// `format` the one its first bytes declare.
    Refused {
        error: MediaError,
        bytes: Option<u64>,
        format: Option<ImageFormat>,
    },
    /// The file could not be read, with the reason the read gave.
    Failed(SharedString),
}

/// What one read and decode produced, on its way to the store.
#[derive(Debug)]
pub(crate) enum Outcome {
    Decoded(Ready),
    Missing,
    Refused {
        error: MediaError,
        bytes: Option<u64>,
        format: Option<ImageFormat>,
    },
    Failed(String),
    /// The review closed, or the reader left the file before its read started.
    Cancelled,
}

/// A read and decode to start.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub key: ImageKey,
    pub generation: u64,
    pub cancel: Cancellation,
    /// A file switch invalidates work waiting for a permit, not a read already underway.
    pub selection: Cancellation,
}

struct Entry {
    state: ImageState,
    /// When the image was last on screen, from the store's own clock.
    shown: u64,
}

pub(crate) struct MediaStore {
    snapshot: SnapshotId,
    generation: u64,
    cancel: Cancellation,
    limit: u64,
    entries: HashMap<ImageKey, Entry>,
    waiting: VecDeque<ImageKey>,
    in_flight: usize,
    on_screen: Option<FileId>,
    visible: Vec<usize>,
    viewer: Option<usize>,
    reading: HashMap<usize, Cancellation>,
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
            entries: HashMap::new(),
            waiting: VecDeque::new(),
            in_flight: 0,
            on_screen: None,
            visible: Vec::new(),
            viewer: None,
            reading: HashMap::new(),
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
        self.in_flight
    }

    /// Invalidate both queues at selection time, even when the next file has no image.
    pub fn select(&mut self, file: &FileId) {
        if self.on_screen.as_ref() == Some(file) {
            return;
        }
        self.selection.cancel();
        self.selection = Cancellation::default();
        self.on_screen = Some(file.clone());
        self.prune();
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
            ImageKey::Description(i) => self.visible.contains(i) || self.viewer == Some(*i),
        }
    }

    fn prune(&mut self) {
        for key in std::mem::take(&mut self.waiting) {
            if self.needed(&key) {
                self.waiting.push_back(key);
            } else {
                self.entries.remove(&key);
            }
        }
        for (&i, cancel) in &self.reading {
            if !self.needed(&ImageKey::Description(i)) {
                cancel.cancel();
            }
        }
    }

    fn request(&mut self, key: ImageKey) {
        self.entries
            .entry(key.clone())
            .and_modify(|e| e.shown = self.clock)
            .or_insert_with(|| {
                self.waiting.push_back(key);
                Entry {
                    state: ImageState::Pending,
                    shown: self.clock,
                }
            });
    }

    pub fn pin(&mut self, viewer: Option<usize>) {
        self.viewer = viewer;
    }

    /// Replace just the panel's demand. Scrolling must not unpin an open picture.
    pub fn show_description(&mut self, visible: Vec<usize>) -> Vec<Job> {
        if self.closed || self.cancel.cancelled() {
            return Vec::new();
        }
        self.clock += 1;
        self.visible = visible;
        self.prune();
        for i in 0..self.visible.len() {
            self.request(ImageKey::Description(self.visible[i]));
        }
        self.start()
    }

    fn start(&mut self) -> Vec<Job> {
        let mut jobs = Vec::new();
        while self.in_flight < MAX_IN_FLIGHT {
            let Some(key) = self.waiting.pop_front() else {
                break;
            };
            self.in_flight += 1;
            let (cancel, selection) = match key {
                ImageKey::File { .. } => (self.cancel.clone(), self.selection.clone()),
                ImageKey::Description(i) => {
                    let token = Cancellation::default();
                    self.reading.insert(i, token.clone());
                    (token.clone(), token)
                }
            };
            jobs.push(Job {
                key,
                generation: self.generation,
                cancel,
                selection,
            });
        }
        jobs
    }

    /// Takes the result of a job and returns the work that may start next. A result for
    /// another generation, or for a closed store, is dropped.
    pub fn finish(&mut self, generation: u64, key: &ImageKey, outcome: Outcome) -> Vec<Job> {
        if generation != self.generation || self.closed {
            return Vec::new();
        }
        self.in_flight = self.in_flight.saturating_sub(1);
        let outcome = match key {
            ImageKey::Description(i) if self.reading.remove(i).is_some_and(|c| c.cancelled()) => {
                Outcome::Cancelled
            }
            _ => outcome,
        };
        let state = match outcome {
            Outcome::Decoded(ready) => {
                self.retained += held(&ready.image);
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
                self.waiting.push_back(key.clone());
                Some(ImageState::Pending)
            }
            Outcome::Cancelled => None,
        };
        match state {
            Some(state) => {
                let shown = self.clock;
                let entry = self.entries.entry(key.clone()).or_insert(Entry {
                    state: ImageState::Pending,
                    shown,
                });
                if let ImageState::Ready(old) = std::mem::replace(&mut entry.state, state) {
                    self.retained -= held(&old.image);
                    self.retired.push(old.image);
                }
            }
            None => {
                self.entries.remove(key);
            }
        }
        self.trim();
        self.start()
    }

    /// Prefer cold entries, then visible thumbnails, preserving the central pair and
    /// the viewer. Even those yield to the hard cap. Leave a stable notice instead
    /// of continuously requesting a visible picture that cannot fit.
    fn trim(&mut self) {
        while self.retained > self.limit {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, entry)| matches!(entry.state, ImageState::Ready(_)))
                .min_by_key(|(key, entry)| {
                    let pinned = match key {
                        ImageKey::File { .. } => true,
                        ImageKey::Description(i) => self.viewer == Some(*i),
                    };
                    (self.needed(key), pinned, entry.shown)
                })
                .map(|(key, _)| key.clone());
            let Some(key) = oldest else { break };
            if let Some(Entry {
                state: ImageState::Ready(ready),
                ..
            }) = self.entries.remove(&key)
            {
                self.retained -= held(&ready.image);
                self.retired.push(ready.image);
                if self.needed(&key) {
                    self.entries.insert(
                        key,
                        Entry {
                            shown: self.clock,
                            state: ImageState::Failed(
                                "The image preview would exceed the memory limit.".into(),
                            ),
                        },
                    );
                }
            }
        }
    }

    pub fn state(&self, key: &ImageKey) -> Option<&ImageState> {
        self.entries.get(key).map(|entry| &entry.state)
    }

    #[cfg(test)]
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
            .filter(|entry| matches!(entry.state, ImageState::Ready(_)))
            .count()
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
        for (_, token) in self.reading.drain() {
            token.cancel();
        }
        self.waiting.clear();
        self.in_flight = 0;
        let mut out = std::mem::take(&mut self.retired);
        for (_, entry) in self.entries.drain() {
            if let ImageState::Ready(ready) = entry.state {
                out.push(ready.image);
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

    fn picture(width: u32, height: u32) -> Outcome {
        let decoded = diffz_core::media::Decoded {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width,
                height,
            },
            animated: false,
            rgba: vec![0; width as usize * height as usize * 4],
        };
        Outcome::Decoded(Ready {
            image: crate::design::texture(&decoded).unwrap(),
            facts: decoded.facts,
            animated: decoded.animated,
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
        assert_eq!(store.close().len(), 3);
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
