//! Silent preview from already approved bytes. No paths, requests or persistent state.
use crate::provider::Cancellation;
use std::{sync::Arc, time::Duration};

pub const WIDTH: usize = 640;
pub const HEIGHT: usize = 360;
pub const FRAME_BYTES: usize = WIDTH * HEIGHT * 4;
pub const INPUT_LIMIT: usize = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    Unsupported,
    Corrupt,
    Limit,
    Decoder,
    Timeout,
    Cancelled,
    InvalidRequest,
    /// No pass reserved. The same opening can prepare again after this wait.
    Throttled(Duration),
}

pub trait Decoder: Send + Sync {
    /// Move the bounded allocation into the worker. Returns only after child cleanup.
    fn poster(&self, bytes: Vec<u8>, cancel: &Cancellation) -> Result<Poster, Failure>;
}

pub struct Poster {
    /// One tightly packed, opaque BGRA canvas, without the renderer's border.
    pub bgra: Box<[u8]>,
    /// Absent if the container cannot confirm the timeline. No source retained then.
    pub clip: Option<Arc<dyn Clip>>,
}

pub trait Clip: Send + Sync {
    fn source_capacity(&self) -> usize;
    /// Strictly increasing presentation starts in milliseconds, beginning at zero,
    /// followed by the exclusive end. Every clip has at least one picture.
    fn boundaries_ms(&self) -> &[u32];
    /// One per viewer opening, not one per seek.
    fn open(self: Arc<Self>) -> Box<dyn Playback>;
}

impl dyn Clip {
    pub fn duration_ms(&self) -> u32 {
        *self.boundaries_ms().last().unwrap()
    }

    pub fn frame_at(&self, ms: u32) -> usize {
        let times = self.boundaries_ms();
        times
            .partition_point(|&t| t <= ms)
            .saturating_sub(1)
            .min(times.len() - 2)
    }
}

pub trait Playback: Send {
    /// Schedule one pass with credit for its first frame. No process starts here.
    /// At 16 starts in the last second (including cancellations), return
    /// [`Failure::Throttled`] without advancing the serial.
    fn prepare(&mut self, index: usize) -> Result<Box<dyn Frames>, Failure>;
    /// Run on a worker under the decode permit. Only success means clean end of stream.
    /// Drop the reader to cancel. Reuse this owner only after return (including reap).
    fn run(&mut self) -> Result<(), Failure>;
}

pub trait Frames: Send {
    /// Wait off the interface thread, or use zero for a nonblocking read. `None`
    /// means no picture yet. A closed channel cannot tell success from failure;
    /// always take the terminal result from [`Playback::run`].
    fn receive(&mut self, timeout: Duration) -> Result<Option<Frame>, Failure>;
    /// Grant one more frame after consuming and presenting the previous one.
    fn advance(&mut self) -> Result<(), Failure>;
}

pub struct Frame {
    /// Strictly increasing pass number within this opening, even for repeated indices.
    pub serial: u64,
    pub index: usize,
    pub start_ms: u32,
    pub delay_ms: u32,
    pub bgra: Box<[u8]>,
}
