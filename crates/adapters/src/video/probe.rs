//! Only discovery waits for initialization. A cache read can miss an in-flight probe.
use super::{ffmpeg_in, process, stream::Ffmpeg};
use diffz_core::{media::video::Decoder, provider::Cancellation};
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub(super) static PROBE: Probe = Probe(OnceLock::new());

#[derive(Default)]
pub(super) struct Probe(OnceLock<Option<Installation>>);

struct Installation {
    path: PathBuf,
    decoder: Option<Arc<Ffmpeg>>,
}

impl Probe {
    pub(super) fn pending(&self) -> bool {
        self.0.get().is_none()
    }

    pub(super) fn discover(
        &self,
        path: &OsStr,
        shutdown: &Cancellation,
    ) -> Option<(&Path, Option<&'static str>)> {
        let found = self
            .0
            .get_or_init(|| {
                let path = ffmpeg_in(path)?;
                let decoder = process::decoders(&path, shutdown)
                    .ok()
                    .and_then(|list| select(&list))
                    .map(|codec| {
                        Arc::new(Ffmpeg {
                            path: path.clone(),
                            codec,
                        })
                    });
                Some(Installation { path, decoder })
            })
            .as_ref()?;
        Some((&found.path, found.decoder.as_ref().map(|d| d.codec)))
    }

    pub(super) fn decoder(&self) -> Option<Arc<dyn Decoder>> {
        Some(self.0.get()?.as_ref()?.decoder.as_ref()?.clone())
    }
}

fn select(list: &[u8]) -> Option<&'static str> {
    let list = std::str::from_utf8(list).ok()?;
    if list
        .bytes()
        .any(|b| b.is_ascii_control() && !b.is_ascii_whitespace())
    {
        return None;
    }
    let mut selected = None;
    for line in list.lines() {
        let mut fields = line.split_ascii_whitespace();
        let Some(flags) = fields.next() else { continue };
        // Match the six decoder flags, not codec aliases in the description.
        if !matches!(
            flags.as_bytes(),
            [
                b'V',
                b'F' | b'.',
                b'S' | b'.',
                b'X' | b'.',
                b'B' | b'.',
                b'D' | b'.'
            ]
        ) {
            continue;
        }
        match fields.next() {
            Some("h264") => return Some("h264"),
            Some("libopenh264") => selected = Some("libopenh264"),
            _ => (),
        }
    }
    selected
}
