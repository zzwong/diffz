use super::{Decoded, ImageFacts, ImageFormat, MediaError, MediaError::Corrupt, sized};
use crate::provider::Cancellation;
use gif::{DecodeOptions, MemoryLimit};
use std::io::Read;

pub(super) fn facts(mut reader: impl Read) -> Result<ImageFacts, MediaError> {
    let mut size = [0; 4];
    reader.read_exact(&mut size).map_err(|_| Corrupt)?;
    sized(
        ImageFormat::Gif,
        u16::from_le_bytes([size[0], size[1]]).into(),
        u16::from_le_bytes([size[2], size[3]]).into(),
    )
}

pub(super) fn decode(
    bytes: &[u8],
    facts: ImageFacts,
    cancel: &Cancellation,
) -> Result<Decoded, MediaError> {
    let len = facts.rgba_len()?;
    let mut options = DecodeOptions::new();
    // Reject rectangles outside the logical screen before reading their pixels. Metadata
    // (such as an ICC profile) and the indexed frame each fit in one of these bounds.
    options.check_frame_consistency(true);
    let limit = facts.pixels().max(bytes.len() as u64);
    options.set_memory_limit(MemoryLimit::Bytes(limit.try_into().map_err(|_| Corrupt)?));
    let mut decoder = options.read_info(bytes).map_err(|_| Corrupt)?;
    if u32::from(decoder.width()) != facts.width || u32::from(decoder.height()) != facts.height {
        return Err(Corrupt);
    }
    decoder
        .next_frame_info()
        .map_err(|_| Corrupt)?
        .ok_or(Corrupt)?;
    let mut rgba = vec![0; len];
    draw(&mut decoder, facts, &mut rgba, cancel)?;
    // A loop extension is not evidence of another image. Stop at its descriptor.
    let animated = match decoder.next_frame_info().map_err(|_| Corrupt)? {
        Some(frame) if frame.width == 0 || frame.height == 0 => return Err(Corrupt),
        next => next.is_some(),
    };
    Ok(Decoded {
        facts,
        preview: facts.full_size(),
        rgba,
        animated,
    })
}

/// Paint the current rectangle onto the canvas left by the previous disposal.
pub(super) fn draw(
    decoder: &mut gif::Decoder<impl Read>,
    facts: ImageFacts,
    rgba: &mut [u8],
    cancel: &Cancellation,
) -> Result<(), MediaError> {
    let frame = decoder.current_frame_info().ok_or(Corrupt)?;
    let (left, top) = (usize::from(frame.left), usize::from(frame.top));
    let (width, height) = (usize::from(frame.width), usize::from(frame.height));
    let transparent = frame.transparent;
    if width == 0 || height == 0 {
        return Err(Corrupt);
    }
    if cancel.cancelled() {
        return Err(MediaError::Cancelled);
    }
    let mut indices = vec![0; width * height];
    decoder
        .read_into_buffer(&mut indices)
        .map_err(|_| Corrupt)?;
    let palette = decoder.palette().map_err(|_| Corrupt)?;
    let (canvas, _) = rgba.as_chunks_mut::<4>();
    for (y, row) in indices.chunks_exact(width).enumerate() {
        if cancel.cancelled() {
            return Err(MediaError::Cancelled);
        }
        let start = (top + y) * facts.width as usize + left;
        for (&index, pixel) in row.iter().zip(&mut canvas[start..]) {
            if Some(index) != transparent {
                let i = usize::from(index) * 3;
                pixel[..3].copy_from_slice(palette.get(i..i + 3).ok_or(Corrupt)?);
                pixel[3] = 255;
            }
        }
    }
    Ok(())
}
