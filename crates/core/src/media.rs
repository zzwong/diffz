//! Bounded previews of PNG, JPEG, GIF and WebP files.
//!
//! [`decode`] requires full resolution. [`decode_preview`] can also sample an oversized PNG
//! by row. The decoder must report the same size as the header before it
//! allocates anything, so a file that shows one size to the header reader and another to the
//! decoder is refused as damaged. The PNG decoder also gets an allocation limit, so a header
//! that understates what the file expands to is refused there. The JPEG decoder takes no
//! allocation limit, only the limit on each side. Nothing here knows about the interface.
pub mod animation;
mod gif;
mod reduction;
pub mod video;
mod webp;

use crate::provider::Cancellation;
use image::{
    ImageDecoder, ImageError, Limits,
    codecs::{jpeg::JpegDecoder, png::PngDecoder},
};
use std::io::{self, Cursor, Read};

/// The formats that can be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    WebP,
}

/// A hint for choosing files to preview. Only the bytes establish the format.
pub fn format_from_path(path: &str) -> Option<ImageFormat> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "gif" => Some(ImageFormat::Gif),
        "webp" => Some(ImageFormat::WebP),
        _ => None,
    }
}

const PNG_SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";

/// The format `head` begins with, from its magic bytes. A file name is never consulted: it says
/// nothing about what the bytes are.
pub fn sniff(head: &[u8]) -> Option<ImageFormat> {
    if head.starts_with(&PNG_SIGNATURE) {
        Some(ImageFormat::Png)
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some(ImageFormat::Gif)
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Some(ImageFormat::WebP)
    } else {
        None
    }
}

/// What a file's header declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageFacts {
    pub format: ImageFormat,
    pub width: u32,
    pub height: u32,
}
impl ImageFacts {
    pub fn full_size(self) -> PreviewSize {
        PreviewSize {
            width: self.width,
            height: self.height,
        }
    }

    fn rgba_len(&self) -> Result<usize, MediaError> {
        self.pixels()
            .checked_mul(4)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n <= isize::MAX as usize)
            .ok_or(MediaError::TooLarge { facts: *self })
    }

    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// Dimensions of the decoded pixels, without any texture padding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewSize {
    pub width: u32,
    pub height: u32,
}

/// Limits on the encoded file and the decoded output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// The size of the encoded file.
    pub source_bytes: u64,
    /// The longest allowed width or height.
    pub side: u32,
    /// The largest allowed width times height.
    pub pixels: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            source_bytes: 16 * 1024 * 1024,
            side: 8192,
            pixels: 16_000_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
    #[error("The file is {bytes} bytes, over the limit for images.")]
    TooManyBytes { bytes: u64 },
    #[error("The image is {} by {} pixels, over the limit for images.", .facts.width, .facts.height)]
    TooLarge { facts: ImageFacts },
    #[error("diffz can’t reduce an interlaced PNG.")]
    InterlacedPng { facts: ImageFacts },
    #[error("This PNG exceeds the limits for a reduced preview.")]
    PngLimit { facts: ImageFacts },
    /// Reduction failed after the decoder verified the PNG header and its checksum.
    #[error("Couldn't decode this PNG.")]
    CorruptPng { facts: ImageFacts },
    #[error("diffz can’t safely preview this WebP within its memory limit.")]
    WebPWorkspace { facts: ImageFacts },
    #[error("Only PNG, JPEG, GIF and WebP images can be shown.")]
    Unsupported,
    #[error("The image file is damaged.")]
    Corrupt,
    /// The caller no longer needs the image. It is never shown, so it has no sentence.
    #[error("The decode was cancelled.")]
    Cancelled,
}

/// A decoded image: straight-alpha RGBA, four bytes per pixel, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// The original file, even when the preview is reduced.
    pub facts: ImageFacts,
    /// The dimensions of `rgba`. Only `facts.full_size()` represents full resolution.
    pub preview: PreviewSize,
    pub rgba: Vec<u8>,
    /// A PNG or WebP with animation metadata, or a GIF with another image.
    /// The default PNG image need not be part of the animation.
    pub animated: bool,
}

/// The format and size `bytes` declare.
pub fn facts(bytes: &[u8]) -> Result<ImageFacts, MediaError> {
    facts_from(bytes)
}

/// [`facts`] over a reader. It reads the signature and the one header that holds the size, and
/// nothing after it, and it allocates nothing whatever the file holds. GIF and WebP report
/// canvas size, not a frame's rectangle. A JPEG's size is in the first frame header, found
/// by skipping earlier segments without keeping them. That can take most of the file.
pub fn facts_from(mut reader: impl Read) -> Result<ImageFacts, MediaError> {
    let mut head = [0u8; 12];
    let mut got = read_up_to(&mut reader, &mut head[..8]).map_err(|_| MediaError::Corrupt)?;
    if got == 8 && head.starts_with(b"RIFF") {
        got += read_up_to(&mut reader, &mut head[8..]).map_err(|_| MediaError::Corrupt)?;
    }
    match sniff(&head[..got]) {
        Some(ImageFormat::Png) => png_facts(reader),
        Some(ImageFormat::Jpeg) => jpeg_facts((&head[..got]).chain(reader)),
        Some(ImageFormat::Gif) => gif::facts((&head[6..got]).chain(reader)),
        Some(ImageFormat::WebP) => webp::facts(reader),
        None => Err(MediaError::Unsupported),
    }
}

fn read_up_to(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match reader.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn png_facts(mut reader: impl Read) -> Result<ImageFacts, MediaError> {
    // The first chunk is the 13-byte IHDR: length, type, width, height.
    let mut ihdr = [0u8; 16];
    reader
        .read_exact(&mut ihdr)
        .map_err(|_| MediaError::Corrupt)?;
    if ihdr[..8] != [0, 0, 0, 13, b'I', b'H', b'D', b'R'] {
        return Err(MediaError::Corrupt);
    }
    let width = u32::from_be_bytes([ihdr[8], ihdr[9], ihdr[10], ihdr[11]]);
    let height = u32::from_be_bytes([ihdr[12], ihdr[13], ihdr[14], ihdr[15]]);
    sized(ImageFormat::Png, width, height)
}

fn sized(format: ImageFormat, width: u32, height: u32) -> Result<ImageFacts, MediaError> {
    if width == 0 || height == 0 {
        return Err(MediaError::Corrupt);
    }
    Ok(ImageFacts {
        format,
        width,
        height,
    })
}

/// `reader` starts at the first byte of the file.
fn jpeg_facts(mut reader: impl Read) -> Result<ImageFacts, MediaError> {
    let mut byte = || -> Result<u8, MediaError> {
        let mut b = [0u8];
        reader.read_exact(&mut b).map_err(|_| MediaError::Corrupt)?;
        Ok(b[0])
    };
    loop {
        // Segments start with 0xFF, which may be repeated as padding.
        if byte()? != 0xFF {
            return Err(MediaError::Corrupt);
        }
        let mut marker = byte()?;
        while marker == 0xFF {
            marker = byte()?;
        }
        match marker {
            // Markers that carry no length: a stuffed zero, TEM, RSTn and SOI.
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            // The scan or the end of the image before any frame header.
            0xD9 | 0xDA => return Err(MediaError::Corrupt),
            _ => {}
        }
        let length = u16::from_be_bytes([byte()?, byte()?]);
        let length = usize::from(length)
            .checked_sub(2)
            .ok_or(MediaError::Corrupt)?;
        // SOF0..SOF15 except DHT (C4), JPG (C8) and DAC (CC).
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            if length < 5 {
                return Err(MediaError::Corrupt);
            }
            let _precision = byte()?;
            let height = u16::from_be_bytes([byte()?, byte()?]);
            let width = u16::from_be_bytes([byte()?, byte()?]);
            return sized(ImageFormat::Jpeg, width.into(), height.into());
        }
        for _ in 0..length {
            byte()?;
        }
    }
}

/// The JPEG decoder takes no allocation limit, and its parser can disagree with [`facts`] about
/// which marker starts a frame header, so this is the only thing that holds it to the budget.
fn agree(decoder: &impl ImageDecoder, facts: &ImageFacts) -> Result<(), MediaError> {
    if decoder.dimensions() == (facts.width, facts.height) {
        Ok(())
    } else {
        Err(MediaError::Corrupt)
    }
}

/// Decodes `bytes` if they fit `budget`. The checks run in order of cost: the encoded size,
/// then the header's size, and only then the decoder. Decoders are not trusted to agree with
/// [`facts`] about where the size is, so each is asked its dimensions and the file is refused
/// as corrupt on a mismatch before any pixel buffer exists. The PNG decoder is also given an
/// allocation limit of twice the pixel budget's output. The JPEG decoder ignores that limit.
/// A PNG with animation frames decodes as its default image. GIF and WebP show only
/// the first canvas, before disposal.
pub fn decode(bytes: &[u8], budget: &Budget, cancel: &Cancellation) -> Result<Decoded, MediaError> {
    decode_with(bytes, budget, cancel, false)
}

/// Like [`decode`], but allow a smaller raster for oversized, non-interlaced PNGs.
/// Check `preview` against `facts.full_size()` before offering original pixels.
pub fn decode_preview(
    bytes: &[u8],
    budget: &Budget,
    cancel: &Cancellation,
) -> Result<Decoded, MediaError> {
    decode_with(bytes, budget, cancel, true)
}

fn decode_with(
    bytes: &[u8],
    budget: &Budget,
    cancel: &Cancellation,
    allow_reduction: bool,
) -> Result<Decoded, MediaError> {
    let len = bytes.len() as u64;
    if len > budget.source_bytes {
        return Err(MediaError::TooManyBytes { bytes: len });
    }
    let facts = facts(bytes)?;
    if cancel.cancelled() {
        return Err(MediaError::Cancelled);
    }
    let result = if facts.width > budget.side
        || facts.height > budget.side
        || facts.pixels() > budget.pixels
    {
        if !allow_reduction || facts.format != ImageFormat::Png {
            return Err(MediaError::TooLarge { facts });
        }
        reduction::decode(bytes, facts, budget, || cancel.cancelled())
    } else {
        decode_checked(bytes, facts, budget, cancel)
    };
    if cancel.cancelled() {
        Err(MediaError::Cancelled)
    } else {
        result
    }
}

fn decode_checked(
    bytes: &[u8],
    facts: ImageFacts,
    budget: &Budget,
    cancel: &Cancellation,
) -> Result<Decoded, MediaError> {
    let limits = {
        let mut limits = Limits::no_limits();
        limits.max_image_width = Some(budget.side);
        limits.max_image_height = Some(budget.side);
        limits.max_alloc = Some(budget.pixels.saturating_mul(4).saturating_mul(2));
        limits
    };
    let refused = |e: ImageError| match e {
        ImageError::Limits(_) => MediaError::TooLarge { facts },
        ImageError::Unsupported(_) => MediaError::Unsupported,
        _ => MediaError::Corrupt,
    };
    let mut animated = false;
    let image = match facts.format {
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(refused)?;
            agree(&decoder, &facts)?;
            animated = decoder.is_apng().map_err(refused)?;
            image::DynamicImage::from_decoder(decoder).map_err(refused)?
        }
        ImageFormat::Jpeg => {
            let mut decoder = JpegDecoder::new(Cursor::new(bytes)).map_err(refused)?;
            agree(&decoder, &facts)?;
            decoder.set_limits(limits).map_err(refused)?;
            image::DynamicImage::from_decoder(decoder).map_err(refused)?
        }
        ImageFormat::Gif => return gif::decode(bytes, facts, cancel),
        ImageFormat::WebP => return webp::decode(bytes, facts, cancel),
    };
    let rgba = image.into_rgba8();
    if rgba.dimensions() != (facts.width, facts.height) {
        return Err(MediaError::Corrupt);
    }
    Ok(Decoded {
        facts,
        preview: facts.full_size(),
        rgba: rgba.into_raw(),
        animated,
    })
}
