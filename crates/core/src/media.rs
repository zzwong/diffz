//! Bounded decoding of PNG and JPEG files.
//!
//! A decode is refused from the header alone when the file would need more memory than its
//! [`Budget`] allows, and the decoder gets its own allocation limit so a file whose header
//! understates what it holds is refused too. Nothing here knows about the interface.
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
}

const PNG_SIGNATURE: [u8; 8] = *b"\x89PNG\r\n\x1a\n";

/// The format `head` begins with, from its magic bytes. A file name is never consulted: it says
/// nothing about what the bytes are.
pub fn sniff(head: &[u8]) -> Option<ImageFormat> {
    if head.starts_with(&PNG_SIGNATURE) {
        Some(ImageFormat::Png)
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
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
    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// How much a decode may use. A file over any limit is refused before it is decoded.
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
    #[error("Only PNG and JPEG images can be shown.")]
    Unsupported,
    #[error("The image file is damaged.")]
    Corrupt,
    #[error("The image was no longer needed.")]
    Cancelled,
}

/// A decoded image: straight-alpha RGBA, four bytes per pixel, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    pub facts: ImageFacts,
    pub rgba: Vec<u8>,
}

/// The format and size `bytes` declare.
pub fn facts(bytes: &[u8]) -> Result<ImageFacts, MediaError> {
    facts_from(bytes)
}

/// [`facts`] over a reader. It reads the signature and the one header that holds the size, and
/// nothing after it, so a hostile file cannot make it read or allocate more than a header's
/// worth: a PNG's size is at a fixed offset, and a JPEG's is in the first frame header, which
/// is found by skipping the segments before it without keeping them.
pub fn facts_from(mut reader: impl Read) -> Result<ImageFacts, MediaError> {
    let mut head = [0u8; 8];
    let got = read_up_to(&mut reader, &mut head).map_err(|_| MediaError::Corrupt)?;
    match sniff(&head[..got]) {
        Some(ImageFormat::Png) => png_facts(reader),
        Some(ImageFormat::Jpeg) => jpeg_facts((&head[..got]).chain(reader)),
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

/// Decodes `bytes` if they fit `budget`. The checks run in order of cost: the encoded size,
/// then the header's size, and only then the decoder, which is also given an allocation limit
/// of twice the pixel budget's output so a header that understates the file is refused there.
/// A PNG with animation frames decodes as its default image.
pub fn decode(bytes: &[u8], budget: &Budget, cancel: &Cancellation) -> Result<Decoded, MediaError> {
    let len = bytes.len() as u64;
    if len > budget.source_bytes {
        return Err(MediaError::TooManyBytes { bytes: len });
    }
    let facts = facts(bytes)?;
    if facts.width > budget.side || facts.height > budget.side || facts.pixels() > budget.pixels {
        return Err(MediaError::TooLarge { facts });
    }
    if cancel.cancelled() {
        return Err(MediaError::Cancelled);
    }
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
    let image = match facts.format {
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(refused)?;
            image::DynamicImage::from_decoder(decoder).map_err(refused)?
        }
        ImageFormat::Jpeg => {
            let mut decoder = JpegDecoder::new(Cursor::new(bytes)).map_err(refused)?;
            decoder.set_limits(limits).map_err(refused)?;
            image::DynamicImage::from_decoder(decoder).map_err(refused)?
        }
    };
    let rgba = image.into_rgba8();
    if rgba.dimensions() != (facts.width, facts.height) {
        return Err(MediaError::Corrupt);
    }
    Ok(Decoded {
        facts,
        rgba: rgba.into_raw(),
    })
}
