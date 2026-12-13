use super::{Result, mp4, process};
use diffz_core::{
    media::video::{self, Failure::*, *},
    provider::Cancellation,
};
use std::{
    io::Write,
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, mpsc},
    time::Duration,
};

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(super) struct Ffmpeg {
    pub path: PathBuf,
    pub codec: &'static str,
}

impl video::Decoder for Ffmpeg {
    fn poster(&self, bytes: Vec<u8>, cancel: &Cancellation) -> Result<Poster> {
        if cancel.cancelled() {
            return Err(Cancelled);
        }
        if bytes.capacity() > INPUT_LIMIT {
            return Err(Limit);
        }
        let times = mp4::inspect(&bytes)?;
        let bgra = process::decode(self, &bytes, Output::Poster(cancel))?;
        let clip = times.map(|times| {
            Arc::new(Movie {
                program: self.clone(),
                bytes,
                times,
            }) as Arc<dyn Clip>
        });
        Ok(Poster { bgra, clip })
    }
}

struct Movie {
    program: Ffmpeg,
    bytes: Vec<u8>,
    times: Box<[u32]>,
}
impl Clip for Movie {
    fn source_capacity(&self) -> usize {
        self.bytes.capacity()
    }
    fn boundaries_ms(&self) -> &[u32] {
        &self.times
    }
    fn open(self: Arc<Self>) -> Box<dyn Playback> {
        Box::new(Opening {
            movie: self,
            serial: 0,
            pending: None,
        })
    }
}

struct Opening {
    movie: Arc<Movie>,
    serial: u64,
    pending: Option<Pass>,
}

pub(super) struct Pass {
    pub control: UnixStream,
    pub index: usize,
    serial: u64,
    tx: mpsc::SyncSender<Frame>,
}

impl Playback for Opening {
    fn prepare(&mut self, index: usize) -> Result<Box<dyn Frames>> {
        if index >= self.movie.times.len() - 1 || self.pending.is_some() {
            return Err(InvalidRequest);
        }
        if self.serial >= 16 {
            return Err(Limit);
        }
        // The socket makes both a new credit and reader destruction visible to
        // poll, including while stdin blocks or no output is requested.
        let (control, reader) = UnixStream::pair().map_err(|_| Unavailable)?;
        control.set_nonblocking(true).map_err(|_| Unavailable)?;
        reader.set_nonblocking(true).map_err(|_| Unavailable)?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.serial += 1;
        self.pending = Some(Pass {
            control,
            index,
            serial: self.serial,
            tx,
        });
        Ok(Box::new(Reader {
            control: reader,
            rx,
            received: false,
        }))
    }
    fn run(&mut self) -> Result<()> {
        let mut pass = self.pending.take().ok_or(InvalidRequest)?;
        let times = &self.movie.times;
        let last = process::decode(
            &self.movie.program,
            &self.movie.bytes,
            Output::Stream(&mut pass, times),
        )?;
        // A final picture is not evidence of clean EOF, complete input or successful exit.
        pass.send(times, last)
    }
}

pub(super) enum Output<'a> {
    Poster(&'a Cancellation),
    Stream(&'a mut Pass, &'a [u32]),
}

impl Pass {
    pub fn send(&mut self, times: &[u32], bgra: Box<[u8]>) -> Result<()> {
        let index = self.index;
        self.tx
            .try_send(Frame {
                serial: self.serial,
                index,
                start_ms: times[index],
                delay_ms: times[index + 1] - times[index],
                bgra,
            })
            .map_err(|_| Cancelled)?;
        self.index += 1;
        Ok(())
    }
}

struct Reader {
    control: UnixStream,
    rx: mpsc::Receiver<Frame>,
    received: bool,
}
impl Frames for Reader {
    fn receive(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        match self.rx.recv_timeout(timeout) {
            Ok(frame) => {
                self.received = true;
                Ok(Some(frame))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(Cancelled),
        }
    }
    fn advance(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.received) {
            return Err(InvalidRequest);
        }
        self.control.write_all(&[1]).map_err(|_| Cancelled)
    }
}
