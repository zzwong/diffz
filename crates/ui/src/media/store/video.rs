//! Poster approvals are single-use demand, never a cache of permitted URLs.
#[cfg(test)]
mod tests;
use super::*;
use crate::design::{PosterMat, texture_bytes};
use diffz_core::{
    domain::Snapshot,
    media::video::{self, Clip},
    provider::WorkbenchServices,
    review_details::description::{VideoFailure, VideoPrompt, VideoSource},
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Weak,
        atomic::{AtomicU64, Ordering},
    },
};

// A moving transport realloc can briefly hold 8 + 16 MiB. The decoder
// instead shares one input, plus a raw canvas and one bordered texture.
const JOB_BYTES: u64 = 26 << 20;
const BOOKKEEPING: u64 = 4096;
const RETIRE_CHECKS: u8 = 4;
pub(crate) const RETIRE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(25);
const PRESSURE: &str = "The video preview would exceed the memory limit.";
const DEVICE: &str = "This device couldn’t display the preview.";

struct Retired {
    image: Weak<RenderImage>,
    bytes: u64,
    poster: bool,
}

type RetiredClips = Rc<RefCell<Vec<(Weak<dyn Clip>, u64)>>>;

const PLAYER_BYTES: u64 = 3 << 20;

// Neither a cancelled worker nor a renderer reference can outlive its charge.
#[derive(Clone, Default)]
pub(crate) struct PlayerLease {
    pub worker: Arc<()>,
    frames: Rc<RefCell<Vec<Weak<RenderImage>>>>,
}

impl PlayerLease {
    pub fn texture(&self, raw: &[u8]) -> Option<Arc<RenderImage>> {
        let mut frames = self.frames.borrow_mut();
        frames.retain(|f| f.strong_count() != 0);
        if frames.len() >= 2 {
            return None;
        }
        let image = crate::design::video_texture(raw)?;
        frames.push(Arc::downgrade(&image));
        Some(image)
    }

    fn live(&self) -> bool {
        Arc::strong_count(&self.worker) > 1
            || self.frames.borrow().iter().any(|f| f.strong_count() != 0)
    }
}

/// A replacement review can start before the old worker returns or the
/// renderer lets go of its last reference. Both still count against the limit.
#[derive(Clone, Default)]
pub(crate) struct VideoBudget {
    busy: Arc<AtomicU64>,
    retired: Rc<RefCell<Vec<Retired>>>,
    clips: RetiredClips,
    players: Rc<RefCell<Vec<PlayerLease>>>,
}

impl VideoBudget {
    pub(super) fn outstanding(&self) -> u64 {
        // Still replacements can reuse the outgoing still's space. A new
        // video transfer or pass must count all outgoing textures instead.
        self.active_bytes() + self.retired_bytes(true)
    }

    fn active_bytes(&self) -> u64 {
        let mut players = self.players.borrow_mut();
        players.retain(PlayerLease::live);
        self.busy.load(Ordering::Acquire) + players.len() as u64 * PLAYER_BYTES
    }

    fn retired_bytes(&self, posters_only: bool) -> u64 {
        let mut retired = self.retired.borrow_mut();
        retired.retain(|r| r.image.strong_count() != 0);
        let mut clips = self.clips.borrow_mut();
        clips.retain(|(clip, _)| clip.strong_count() != 0);
        retired
            .iter()
            .filter(|r| !posters_only || r.poster)
            .map(|r| r.bytes)
            .sum::<u64>()
            + clips.iter().map(|(_, bytes)| bytes).sum::<u64>()
    }

    pub(super) fn retiring(&self, image: &Arc<RenderImage>, poster: bool) {
        self.retired.borrow_mut().push(Retired {
            image: Arc::downgrade(image),
            bytes: held(image),
            poster,
        });
    }

    pub(super) fn retire_poster(&self, poster: &StoredPoster) {
        let image = &poster.image;
        if let Some(clip) = &poster.clip {
            self.clips
                .borrow_mut()
                .push((Arc::downgrade(clip), poster.bytes - held(image)));
        }
        self.retiring(image, true);
    }
}

#[derive(Debug)]
struct Charge(Arc<AtomicU64>);
impl Drop for Charge {
    fn drop(&mut self) {
        self.0.fetch_sub(JOB_BYTES, Ordering::Release);
    }
}

pub(crate) struct VideoLoad {
    generation: u64,
    key: ImageKey,
    source: VideoSource,
    approved: VideoPrompt,
    charge: Option<Charge>,
    checks: u8,
    sleeping: bool,
}

impl VideoLoad {
    pub fn run(
        self,
        services: &dyn WorkbenchServices,
        snapshot: &Arc<Snapshot>,
        job: &Job,
    ) -> Outcome {
        let Some(charge) = self.charge else {
            return Outcome::Cancelled;
        };
        if self.generation != job.generation
            || self.key != job.key
            || job.cancel.cancelled()
            || self.source.address(snapshot).is_none()
        {
            return Outcome::Cancelled;
        }
        if services.video_prompt(snapshot, &self.source).as_ref() != Some(&self.approved) {
            return Outcome::Failed(
                reason(VideoFailure::Preview(video::Failure::Unavailable)).into(),
            );
        }
        if job.cancel.cancelled() {
            return Outcome::Cancelled;
        }
        let result =
            services.read_video_poster(snapshot, &self.source, self.approved, job.cancel.clone());
        if job.cancel.cancelled() {
            return Outcome::Cancelled;
        }
        match result {
            Err(error) => Outcome::Failed(reason(error).into()),
            Ok(poster) => match StoredPoster::new(poster) {
                Some(poster) => Outcome::Poster(VideoResult { poster, charge }),
                None => {
                    Outcome::Failed(reason(VideoFailure::Preview(video::Failure::Decoder)).into())
                }
            },
        }
    }
}

fn reason(error: VideoFailure) -> &'static str {
    use video::Failure::*;
    match error {
        VideoFailure::Request => "Couldn’t load this video.",
        VideoFailure::Preview(Unsupported) => "This video format or timing isn’t supported.",
        VideoFailure::Preview(Limit) => "This video exceeds the preview limits.",
        VideoFailure::Preview(Unavailable) => "The video decoder is unavailable.",
        VideoFailure::Preview(Timeout) => "The video preview timed out.",
        VideoFailure::Preview(_) => "Couldn’t decode this video preview.",
    }
}

#[derive(Debug)]
pub(crate) struct VideoResult {
    poster: StoredPoster,
    charge: Charge,
}

#[derive(Clone)]
pub(crate) struct StoredPoster {
    pub(crate) image: Arc<RenderImage>,
    pub(crate) clip: Option<Arc<dyn Clip>>,
    pub(super) bytes: u64,
}

impl PartialEq for StoredPoster {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.image, &other.image)
    }
}
impl std::fmt::Debug for StoredPoster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredPoster")
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

pub(crate) const CANVAS: PreviewSize = PreviewSize {
    width: video::WIDTH as u32,
    height: video::HEIGHT as u32,
};
impl StoredPoster {
    pub(super) fn reclaimable(&self) -> u64 {
        if self.clip.as_ref().is_some_and(|c| Arc::strong_count(c) > 1) {
            0
        } else {
            self.bytes - held(&self.image)
        }
    }

    fn new(video::Poster { bgra, clip }: video::Poster) -> Option<Self> {
        let mut bytes = texture_bytes(CANVAS.width, CANVAS.height) + BOOKKEEPING;
        if let Some(clip) = &clip {
            let timeline = clip.boundaries_ms();
            if clip.source_capacity() > video::INPUT_LIMIT || !(2..=301).contains(&timeline.len()) {
                return None;
            }
            bytes += clip.source_capacity() as u64 + std::mem::size_of_val(timeline) as u64;
        }
        let image = crate::design::video_texture(&bgra)?;
        Some(Self { image, clip, bytes })
    }
}

impl MediaStore {
    pub fn pin_video(&mut self, key: Option<ImageKey>) {
        self.video_pin = key;
    }

    pub fn reserve_player(&mut self) -> Option<PlayerLease> {
        if self.closed || self.video_pin.is_none() || self.video_used() + PLAYER_BYTES > self.limit
        {
            return None;
        }
        let lease = PlayerLease::default();
        self.video_budget.players.borrow_mut().push(lease.clone());
        Some(lease)
    }

    pub fn poster(&self, epoch: u64, prompt: &VideoPrompt) -> PosterMat {
        let key = ImageKey::Video(epoch, prompt.source.offset());
        match self.state(&key) {
            None => PosterMat::Load(prompt.route),
            Some(ImageState::Pending) => PosterMat::Pending,
            Some(ImageState::Poster(p)) => PosterMat::Ready {
                image: p.image.clone(),
                preview: CANVAS,
                presentation: self.presentation(&key),
                duration: p.clip.as_ref().map(|clip| clip.duration_ms()),
            },
            Some(ImageState::Failed(reason)) => PosterMat::Failed(reason.clone()),
            _ => unreachable!("video state"),
        }
    }

    pub fn approve_video(
        &mut self,
        epoch: u64,
        source: &VideoSource,
        approved: VideoPrompt,
    ) -> Vec<Job> {
        let key = ImageKey::Video(epoch, source.offset());
        if self.closed
            || approved.source != *source
            || self.entries.contains_key(&key)
            || self.in_flight.contains_key(&key)
        {
            return vec![];
        }
        self.pressure.remove(&key);
        self.clock += 1;
        self.video_loads.insert(
            key.clone(),
            VideoLoad {
                generation: self.generation,
                key: key.clone(),
                source: source.clone(),
                approved,
                charge: None,
                checks: 0,
                sleeping: false,
            },
        );
        self.request(key);
        self.start()
    }

    fn cold_media(&self) -> impl Iterator<Item = (&ImageKey, u64, u64)> {
        self.entries.iter().filter_map(|(key, e)| {
            let bytes = match &e.state {
                ImageState::Poster(p) => p.bytes,
                ImageState::Ready(r) => held(&r.image),
                _ => return None,
            };
            (!self.protected(key)).then_some((key, e.shown, bytes))
        })
    }

    // Plan with the bytes that retirement can release, but never start a
    // transfer on that estimate. Atlas owners can outlive the store entry.
    fn video_demand(&self) -> u64 {
        self.retained + self.reserved + self.video_budget.active_bytes() + JOB_BYTES
    }

    fn fits_after_retirement(&self) -> bool {
        self.video_demand() <= self.limit
    }

    fn video_used(&self) -> u64 {
        self.retained
            + self.reserved
            + self.video_budget.active_bytes()
            + self.video_budget.retired_bytes(false)
    }

    fn video_fits(&self, reclaimable: u64) -> bool {
        self.video_used() + JOB_BYTES <= self.limit + reclaimable
    }

    pub(super) fn reserve_video(&mut self, key: &ImageKey) -> bool {
        if self.video_loads[key].sleeping {
            return false;
        }
        if !self.fits_after_retirement() {
            let mut cold: Vec<_> = self
                .cold_media()
                .map(|(k, shown, bytes)| (k.clone(), shown, bytes))
                .collect();
            // Don't displace anything if even the entire cold set falls short.
            if self.video_demand()
                <= self.limit + cold.iter().map(|(_, _, bytes)| bytes).sum::<u64>()
            {
                cold.sort_unstable_by_key(|(_, shown, _)| *shown);
                for (key, _, _) in cold {
                    if self.fits_after_retirement() {
                        break;
                    }
                    self.evict(key);
                }
            }
        }
        if !self.video_fits(0) {
            if self.fits_after_retirement() && self.video_loads[key].checks < RETIRE_CHECKS {
                self.video_loads.get_mut(key).unwrap().checks += 1;
                return false;
            }
            self.video_loads.remove(key);
            if self.protected(key) {
                self.pressure.insert(key.clone(), JOB_BYTES);
                self.entries.get_mut(key).unwrap().state = ImageState::Failed(PRESSURE.into());
            } else {
                self.entries.remove(key);
            }
            return false;
        }
        let busy = &self.video_budget.busy;
        busy.fetch_add(JOB_BYTES, Ordering::AcqRel);
        self.video_loads.get_mut(key).unwrap().charge = Some(Charge(busy.clone()));
        true
    }

    pub(crate) fn video_check(&mut self) -> Option<ImageKey> {
        let key = self.waiting.front()?;
        let load = self.video_loads.get_mut(key)?;
        if load.checks == 0 || load.sleeping {
            return None;
        }
        load.sleeping = true;
        Some(key.clone())
    }

    pub(crate) fn resume_video(&mut self, key: &ImageKey) -> Vec<Job> {
        if let Some(load) = self.video_loads.get_mut(key)
            && load.sleeping
        {
            load.sleeping = false;
            return self.start();
        }
        vec![]
    }

    pub fn reoffer_videos(&mut self) {
        let cards = self
            .video_visible
            .iter()
            .filter(|key| self.pressure.contains_key(*key));
        if !cards.clone().any(|key| self.entries.contains_key(key)) {
            return;
        }
        // Keep the pressure marker until Load or scroll-away. Otherwise every
        // repaint would spend the same room again on a different card.
        let offered = cards
            .clone()
            .filter(|key| !self.entries.contains_key(*key))
            .count();
        let queued = self
            .video_loads
            .values()
            .filter(|load| load.charge.is_none())
            .count();
        let cold = self.cold_media().map(|(_, _, bytes)| bytes).sum::<u64>();
        let slots = (self.limit + cold).saturating_sub(self.video_used()) / JOB_BYTES;
        let mut remaining = (slots as usize).saturating_sub(offered + queued);
        for key in cards {
            if remaining == 0 {
                break;
            }
            if self.entries.remove(key).is_some() {
                remaining -= 1;
            }
        }
    }

    pub fn take_video(&mut self, key: &ImageKey) -> Option<VideoLoad> {
        self.video_loads.remove(key)
    }

    pub(super) fn publish(&mut self, result: VideoResult) -> ImageState {
        self.retained += result.poster.bytes;
        drop(result.charge);
        ImageState::Poster(result.poster)
    }

    pub fn retire_failed_posters(&mut self) {
        for entry in self.entries.values_mut() {
            if let ImageState::Poster(p) = &entry.state
                && entry.presentation.failed()
            {
                self.retained -= p.bytes;
                self.video_budget.retire_poster(p);
                self.retired.push(p.image.clone());
                entry.state = ImageState::Failed(DEVICE.into());
            }
        }
    }

    pub fn visible_videos(&mut self, keys: Vec<ImageKey>) {
        self.suspended.clear();
        self.video_visible = keys;
        self.clock += 1;
        for key in &self.video_visible {
            if let Some(entry) = self.entries.get_mut(key) {
                entry.shown = self.clock;
            }
        }
        self.prune();
    }
}
