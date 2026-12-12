//! Sample the default PNG image in one forward pass. Never ask for a frame buffer.
use super::{Budget, Decoded, ImageFacts, MediaError, MediaError::Corrupt, PreviewSize};
use png::{BitDepth, ColorType, Decoder, DecodingError, Limits, Transformations};
use std::io::Cursor;

// Bound the rolling inflate/filter buffer by the widest raw row (RGBA16 plus a filter byte).
const MAX_ROW_BYTES: u64 = 256 * 1024;
const MAX_ROWS: u32 = 131_072;
const MAX_SOURCE_PIXELS: u64 = 64_000_000;

// png 0.18.1 charges chunk buffer growth and the output row to Limits. Its stream
// decoder starts with 128 uncharged bytes and can clone one eXIf into Info, at
// most the buffer size. With text and ICC skipped, start_chunk caps the remaining
// copies (PLTE, tRNS, sBIT, bKGD) at 768 + 256 + 4 + 6 bytes. Allow 2 MiB + 2 KiB
// for these payloads together, not counting the preview or rolling buffers.
const PNG_LIMIT_BYTES: usize = 1024 * 1024;

// Leave room for a padded copy and keep even the long edge below an 8192-texel atlas.
const PREVIEW_SIDE: u32 = 4096;
const PREVIEW_PIXELS: u64 = 4_000_000;

fn fit(facts: ImageFacts, budget: &Budget) -> Result<PreviewSize, MediaError> {
    let pixels = budget.pixels.min(PREVIEW_PIXELS);
    let side = budget.side.min(PREVIEW_SIDE);
    if pixels == 0
        || side == 0
        || facts.pixels() > MAX_SOURCE_PIXELS
        || facts.height > MAX_ROWS
        || u64::from(facts.width) * 8 > MAX_ROW_BYTES
    {
        return Err(MediaError::PngLimit { facts });
    }
    let long = facts.width.max(facts.height);
    let short = facts.width.min(facts.height);
    // Solve for the longer edge first. Round the other to the nearest pixel, but never
    // round past the area limit (including the case of a single row or column).
    let length = (pixels * u64::from(long) / u64::from(short))
        .isqrt()
        .clamp(1, pixels.min(u64::from(side)));
    let breadth = ((length * u64::from(short) + u64::from(long / 2)) / u64::from(long))
        .clamp(1, pixels / length);
    let (width, height) = if facts.width >= facts.height {
        (length, breadth)
    } else {
        (breadth, length)
    };
    Ok(PreviewSize {
        width: width as u32,
        height: height as u32,
    })
}

/// Nearest source pixel to the centre of an output pixel. Sampling, rather than
/// mixing straight-alpha colours, keeps transparent edges free of colour fringes.
fn sample(at: u32, source: u32, output: u32) -> u32 {
    ((2 * at + 1) * source) / (2 * output)
}

pub(super) fn decode(
    bytes: &[u8],
    facts: ImageFacts,
    budget: &Budget,
    mut cancelled: impl FnMut() -> bool,
) -> Result<Decoded, MediaError> {
    let mut decoder = Decoder::new_with_limits(
        Cursor::new(bytes),
        Limits {
            bytes: PNG_LIMIT_BYTES,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.ignore_checksums(false);
    decoder.set_transformations(Transformations::ALPHA | Transformations::STRIP_16);
    // The cheap size probe stops before the rest of IHDR and its checksum.
    let header = decoder.read_header_info().map_err(|_| Corrupt)?;
    if header.size() != (facts.width, facts.height) {
        return Err(Corrupt);
    }
    let preview = fit(facts, budget)?;
    if header.interlaced {
        return Err(MediaError::InterlacedPng { facts });
    }
    let damaged = || MediaError::CorruptPng { facts };
    let refused = |error| match error {
        DecodingError::LimitsExceeded => MediaError::PngLimit { facts },
        _ => damaged(),
    };
    let mut reader = decoder.read_info().map_err(refused)?;
    let animated = reader.info().animation_control.is_some();
    let channels = match reader.output_color_type() {
        (ColorType::Rgba, BitDepth::Eight) => 4,
        (ColorType::GrayscaleAlpha, BitDepth::Eight) => 2,
        _ => return Err(damaged()),
    };
    let len = (preview.width * preview.height * 4) as usize;
    let mut rgba = Vec::with_capacity(len);
    let mut next = 0;
    for y in 0..facts.height {
        if cancelled() {
            return Err(MediaError::Cancelled);
        }
        let row = reader.next_row().map_err(refused)?.ok_or_else(damaged)?;
        let data = row.data();
        if data.len() != channels * facts.width as usize {
            return Err(damaged());
        }
        if next == preview.height || y != sample(next, facts.height, preview.height) {
            continue;
        }
        for x in 0..preview.width {
            let at = sample(x, facts.width, preview.width) as usize * channels;
            if channels == 4 {
                rgba.extend_from_slice(&data[at..at + 4]);
            } else {
                let gray = data[at];
                rgba.extend_from_slice(&[gray, gray, gray, data[at + 1]]);
            }
        }
        next += 1;
    }
    // Finish the default image, including rows below the last sample. Only stills
    // can be checked through IEND without walking later animation chunks.
    if rgba.len() != len || reader.next_row().map_err(refused)?.is_some() {
        return Err(damaged());
    }
    if !animated {
        reader.finish().map_err(refused)?;
    }
    Ok(Decoded {
        facts,
        preview,
        rgba,
        animated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_orientations_fit_the_area_limit_even_after_rounding() {
        for (width, height) in [
            (8000, 8000),
            (8192, 3901),
            (3901, 8192),
            (32_768, 1),
            (1, MAX_ROWS),
        ] {
            let facts = ImageFacts {
                format: super::super::ImageFormat::Png,
                width,
                height,
            };
            let preview = fit(facts, &Budget::default()).unwrap();
            assert!((1..=PREVIEW_SIDE).contains(&preview.width));
            assert!((1..=PREVIEW_SIDE).contains(&preview.height));
            assert!(u64::from(preview.width) * u64::from(preview.height) <= PREVIEW_PIXELS);
            assert_eq!(width.cmp(&height), preview.width.cmp(&preview.height));
        }
    }

    #[test]
    fn cancellation_stops_even_between_unsampled_rows() {
        let mut bytes = Vec::new();
        png::Encoder::new(&mut bytes, 1, 100)
            .write_header()
            .unwrap()
            .write_image_data(&[0; 100])
            .unwrap();
        let facts = crate::media::facts(&bytes).unwrap();
        let mut rows = 0;
        let result = decode(
            &bytes,
            facts,
            &Budget {
                side: 1,
                ..Budget::default()
            },
            || {
                rows += 1;
                rows == 3
            },
        );
        assert_eq!(result, Err(MediaError::Cancelled));
        assert_eq!(rows, 3);
    }
}
