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
const PRESSURE: &str = "The video preview would exceed the memory limit.";
const DEVICE: &str = "This device couldn’t display the preview.";

type Retired = Vec<(Weak<RenderImage>, u64)>;

/// A replacement review can start before the old worker returns or the
/// renderer lets go of its last reference. Both still count against the limit.
#[derive(Clone, Default)]
pub(crate) struct VideoBudget {
    busy: Arc<AtomicU64>,
    retired: Rc<RefCell<Retired>>,
}

impl VideoBudget {
    pub(super) fn outstanding(&self) -> u64 {
        let mut retired = self.retired.borrow_mut();
        retired.retain(|(image, _)| image.strong_count() != 0);
        self.busy.load(Ordering::Acquire) + retired.iter().map(|(_, bytes)| bytes).sum::<u64>()
    }

    pub(super) fn retiring(&self, image: &Arc<RenderImage>) {
        self.retired
            .borrow_mut()
            .push((Arc::downgrade(image), held(image)));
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
                None => Outcome::Failed(PRESSURE.into()),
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
    clip: Option<Arc<dyn Clip>>,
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

const CANVAS: PreviewSize = PreviewSize {
    width: video::WIDTH as u32,
    height: video::HEIGHT as u32,
};
impl StoredPoster {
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
        self.clock += 1;
        self.video_loads.insert(
            key.clone(),
            VideoLoad {
                generation: self.generation,
                key: key.clone(),
                source: source.clone(),
                approved,
                charge: None,
            },
        );
        self.request(key);
        self.start()
    }

    pub(super) fn reserve_video(&mut self, key: &ImageKey) -> bool {
        // Retiring a poster releases the clip now, but not the texture. Never
        // count a still or an atlas reference as free space for a new read.
        let reclaimable = self
            .entries
            .values()
            .filter_map(|e| match &e.state {
                ImageState::Poster(p) => Some(p.bytes - held(&p.image)),
                _ => None,
            })
            .sum::<u64>();
        if self.used() - reclaimable + JOB_BYTES > self.limit {
            self.video_loads.remove(key);
            self.entries.get_mut(key).unwrap().state = ImageState::Failed(PRESSURE.into());
            return false;
        }
        while self.used() + JOB_BYTES > self.limit {
            let cold = self
                .entries
                .iter()
                .filter(|(_, e)| matches!(e.state, ImageState::Poster(_)))
                .min_by_key(|(key, entry)| (self.needed(key), entry.shown))
                .map(|(key, _)| key.clone());
            self.retire(&cold.expect("reclaimable poster"));
        }
        let busy = &self.video_budget.busy;
        busy.fetch_add(JOB_BYTES, Ordering::AcqRel);
        self.video_loads.get_mut(key).unwrap().charge = Some(Charge(busy.clone()));
        true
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
                self.video_budget.retiring(&p.image);
                self.retired.push(p.image.clone());
                entry.state = ImageState::Failed(DEVICE.into());
            }
        }
    }

    pub fn visible_videos(&mut self, keys: Vec<ImageKey>) {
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
