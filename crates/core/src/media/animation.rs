//! One forward pass. The caller pulls one canvas at a time, never a list of frames.
use super::{Budget, Decoded, ImageFacts, ImageFormat, MediaError, facts};
use crate::provider::Cancellation;
use gif::{DecodeOptions, Decoder, DisposalMethod, MemoryLimit};
use std::{
    io::{self, Cursor, Read},
    time::Duration,
};

/// Includes the source, codec scratch, two canvases, and two bordered presentation buffers.
pub const RESERVATION: u64 = 64 << 20;
const CANVAS: u64 = 2_100_000;
const WORK: u64 = 250_000_000;
const FRAMES: u32 = 300;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("WebP playback can exceed the memory limit.")]
    Format,
    #[error("Playback supports up to 2.1 million pixels per frame.")]
    Canvas,
    #[error("Playback supports up to 300 frames and 250 million pixels in total.")]
    Work,
    #[error("GIF metadata exceeds the playback memory limit.")]
    Metadata,
    #[error(transparent)]
    Image(#[from] MediaError),
}

/// Check the still's header before asking for the source again.
pub fn eligible(facts: ImageFacts) -> Result<(), Refusal> {
    if facts.format != ImageFormat::Gif {
        // image-webp checks VP8 dimensions after decode, and its memory limit only
        // covers metadata. Even a checked still can need 128 MiB of scratch.
        return Err(Refusal::Format);
    }
    let side = Budget::default().side;
    if facts.width > side || facts.height > side || facts.pixels() > CANVAS {
        return Err(Refusal::Canvas);
    }
    Ok(())
}

struct Source {
    bytes: Cursor<Box<[u8]>>,
    cancel: Cancellation,
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.cancelled() {
            return Err(io::ErrorKind::Other.into());
        }
        self.bytes.read(buf)
    }
}

pub struct Animation {
    decoder: Decoder<Source>,
    facts: ImageFacts,
    canvas: Vec<u8>,
    cancel: Cancellation,
    number: u32,
    done: bool,
}

pub struct Frame {
    pub image: Decoded,
    pub number: u32,
    pub delay: Duration,
    pub last: bool,
}

impl Animation {
    pub fn new(bytes: Vec<u8>, cancel: Cancellation) -> Result<Self, Refusal> {
        if cancel.cancelled() {
            return Err(MediaError::Cancelled.into());
        }
        let len = bytes.len() as u64;
        if len > Budget::default().source_bytes {
            return Err(MediaError::TooManyBytes { bytes: len }.into());
        }
        let facts = facts(&bytes)?;
        eligible(facts)?;
        let source = Source {
            bytes: Cursor::new(bytes.into_boxed_slice()),
            cancel: cancel.clone(),
        };
        let mut options = DecodeOptions::new();
        options.check_frame_consistency(true);
        // gif 0.14.2 accumulates XMP and ICC separately. Bound each even for a tiny
        // canvas. read_into_buffer uses our own, rectangle-sized index buffer.
        options.set_memory_limit(MemoryLimit::Bytes((1 << 20).try_into().unwrap()));
        let mut decoder = options.read_info(source).map_err(|error| match error {
            _ if cancel.cancelled() => Refusal::Image(MediaError::Cancelled),
            gif::DecodingError::MemoryLimit => Refusal::Metadata,
            _ => Refusal::Image(MediaError::Corrupt),
        })?;
        if u32::from(decoder.width()) != facts.width || u32::from(decoder.height()) != facts.height
        {
            return Err(MediaError::Corrupt.into());
        }
        decoder
            .next_frame_info()
            .map_err(|_| MediaError::Corrupt)?
            .ok_or(MediaError::Corrupt)?;
        Ok(Self {
            decoder,
            facts,
            canvas: vec![0; facts.rgba_len()?],
            cancel,
            number: 0,
            done: false,
        })
    }

    fn draw(&mut self) -> Result<Frame, Refusal> {
        if self.cancel.cancelled() {
            return Err(MediaError::Cancelled.into());
        }
        self.number += 1;
        // Charge the entire canvas even for a one-pixel delta: presentation and
        // composition both touch the whole image. Never honour loop extensions.
        if self.number > FRAMES || u64::from(self.number) * self.facts.pixels() > WORK {
            return Err(Refusal::Work);
        }
        let frame = self
            .decoder
            .current_frame_info()
            .ok_or(MediaError::Corrupt)?;
        let delay = Duration::from_millis((u64::from(frame.delay) * 10).max(40));
        let dispose = frame.dispose;
        let left = usize::from(frame.left) * 4;
        let top = usize::from(frame.top);
        let width = usize::from(frame.width) * 4;
        let height = usize::from(frame.height);
        let mut rgba = self.canvas.clone();
        super::gif::draw(&mut self.decoder, self.facts, &mut rgba, &self.cancel)?;
        if dispose != DisposalMethod::Previous {
            self.canvas.copy_from_slice(&rgba);
            if dispose == DisposalMethod::Background {
                let stride = self.facts.width as usize * 4;
                for row in self.canvas.chunks_exact_mut(stride).skip(top).take(height) {
                    row[left..left + width].fill(0);
                }
            }
        }
        // Only look at the following descriptor, not its pixel data.
        let last = self
            .decoder
            .next_frame_info()
            .map_err(|_| MediaError::Corrupt)?
            .is_none();
        Ok(Frame {
            image: Decoded {
                facts: self.facts,
                preview: self.facts.full_size(),
                rgba,
                animated: true,
            },
            number: self.number,
            delay,
            last,
        })
    }
}

impl Iterator for Animation {
    type Item = Result<Frame, Refusal>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let mut frame = self.draw();
        if self.cancel.cancelled() {
            frame = Err(MediaError::Cancelled.into());
        }
        self.done = !matches!(&frame, Ok(frame) if !frame.last);
        Some(frame)
    }
}
