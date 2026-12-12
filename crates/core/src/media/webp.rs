use super::{Decoded, ImageFacts, ImageFormat, MediaError, MediaError::Corrupt, sized};
use crate::provider::Cancellation;
use image_webp::WebPDecoder;
use std::io::{Cursor, Read};

fn le24(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0])
}

fn dimensions(tag: &[u8], data: &[u8]) -> Result<(u32, u32), MediaError> {
    match tag {
        b"VP8X" if data.len() == 10 => Ok((le24(&data[4..]) + 1, le24(&data[7..]) + 1)),
        b"VP8L" if data.len() >= 5 && data[0] == 0x2f && data[4] >> 5 == 0 => {
            let bits = u32::from_le_bytes(data[1..5].try_into().unwrap());
            Ok(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8 " if data.len() >= 10 && data[0] & 1 == 0 && data[3..6] == [0x9d, 1, 0x2a] => {
            let side = |a, b| u32::from(u16::from_le_bytes([a, b]) & 0x3fff);
            Ok((side(data[6], data[7]), side(data[8], data[9])))
        }
        _ => Err(Corrupt),
    }
}

pub(super) fn facts(mut reader: impl Read) -> Result<ImageFacts, MediaError> {
    let mut header = [0; 8];
    reader.read_exact(&mut header).map_err(|_| Corrupt)?;
    let tag = &header[..4];
    let len = u32::from_le_bytes(header[4..].try_into().unwrap());
    let mut data = [0; 10];
    let needed = match tag {
        b"VP8X" if len == 10 => 10,
        b"VP8 " if len >= 10 => 10,
        b"VP8L" if len >= 5 => 5,
        _ => return Err(Corrupt),
    };
    reader
        .read_exact(&mut data[..needed])
        .map_err(|_| Corrupt)?;
    let (width, height) = dimensions(tag, &data[..needed])?;
    sized(ImageFormat::WebP, width, height)
}

/// RIFF lengths exclude the header and the padding byte on odd chunks.
fn chunk<'a>(input: &mut &'a [u8]) -> Result<(&'a [u8], &'a [u8]), MediaError> {
    let (header, rest) = input.split_at_checked(8).ok_or(Corrupt)?;
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    let (body, rest) = rest.split_at_checked(len).ok_or(Corrupt)?;
    *input = rest.get(len % 2..).ok_or(Corrupt)?;
    Ok((&header[..4], body))
}

struct Frame<'a> {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    animated: bool,
    chunks: &'a [u8],
}

fn first_frame(mut bytes: &[u8], canvas: ImageFacts) -> Result<Frame<'_>, MediaError> {
    let (_, riff) = chunk(&mut bytes)?;
    let mut chunks = riff.get(4..).ok_or(Corrupt)?;
    let mut frame = Frame {
        x: 0,
        y: 0,
        width: canvas.width,
        height: canvas.height,
        animated: false,
        chunks,
    };
    if chunks.starts_with(b"VP8X") {
        let (_, features) = chunk(&mut chunks)?;
        frame.animated = features[0] & 2 != 0;
        let mut anim = false;
        loop {
            let start = chunks;
            let (tag, data) = chunk(&mut chunks)?;
            match tag {
                b"ANIM" if frame.animated && !anim && data.len() == 6 => anim = true,
                b"ANMF" if anim && data.len() >= 16 => {
                    frame.x = le24(data) * 2;
                    frame.y = le24(&data[3..]) * 2;
                    frame.width = le24(&data[6..]) + 1;
                    frame.height = le24(&data[9..]) + 1;
                    if frame.x + frame.width > canvas.width
                        || frame.y + frame.height > canvas.height
                    {
                        return Err(Corrupt);
                    }
                    frame.chunks = &data[16..];
                    break;
                }
                b"ALPH" | b"VP8 " | b"VP8L" if !frame.animated => {
                    frame.chunks = start;
                    break;
                }
                b"VP8X" | b"ANIM" | b"ANMF" | b"ALPH" | b"VP8 " | b"VP8L" => return Err(Corrupt),
                _ => continue,
            }
        }
    }
    Ok(frame)
}

// image-webp 0.2.4 limits metadata reads, not pixel work. Cap live allocation
// requests per decode, including the rebuilt still, frame and output. The source
// has its own limit. Recheck these bounds before changing the pinned codec.
const WORKSPACE: u64 = 128 << 20;

/// VP8L and compressed ALPH share the same stream after the five-byte VP8L header.
fn lossless_workspace(stream: &[u8], width: u64, height: u64) -> u64 {
    // lossless.rs: predictor, colour and entropy images have at most one cell per
    // 4 × 4 block each. The entropy image also becomes a u16 group index per cell.
    let images = 14 * width.div_ceil(4) * height.div_ceil(4);
    // LSB first: no transforms (0), or just subtract-green (101, 0), followed
    // by no cache and no meta codes (00). A single group fits the fixed reserve.
    if stream.first().is_some_and(|b| b & 7 == 0 || b & 63 == 5) {
        return images;
    }
    // One meta pixel can name group 65535. Bound *constructed* trees by bits
    // consumed, not dimensions. Each tree costs >= 4 bits and <= 5 KiB for its
    // 1024 u32 lookup entries, group storage and simple nodes. A code longer
    // than 10 needs at least 1 + 4 + 15*3 bits (CODE_LENGTH_CODE_ORDER must
    // include 11 or higher; repeats start at 8). In huffman.rs each of <=2328
    // symbols adds at most a root and five node pairs, even on invalid input.
    // Capacity starts at twice the long-symbol count and doubles to at most
    // 16 times that count. Nodes are <=16 bytes on 32/64-bit targets.
    // 5 KiB / 4 + (2328 * 16 * 16) / 50 < 14 KiB per bit.
    images + stream.len() as u64 * 8 * (14 << 10)
}

impl Frame<'_> {
    /// The VP8 decoder allocates from its own dimensions before comparing them to VP8X
    /// or ANMF. Check the actual bitstream, even when it follows a separate alpha plane.
    /// Give the codec only those checked chunks, never another frame or metadata.
    fn still(&self, canvas: ImageFacts) -> Result<Vec<u8>, MediaError> {
        let mut chunks = self.chunks;
        let (w, h) = (u64::from(self.width), u64::from(self.height));
        let pixels = w * h;
        // 4 MiB covers the current Huffman group and growth copies, code lengths,
        // caches, palette and row scratch, VP8 borders, probabilities and RIFF map.
        let mut cost = (4 << 20) + canvas.pixels() * 4;
        let alpha = chunks.starts_with(b"ALPH");
        if alpha {
            let (_, plane) = chunk(&mut chunks)?;
            let (&flags, samples) = plane.split_first().ok_or(Corrupt)?;
            match flags & 3 {
                0 if samples.len() as u64 == pixels => cost += pixels,
                // extended.rs keeps RGBA and its extracted green channel.
                1 if !samples.is_empty() => cost += 5 * pixels + lossless_workspace(samples, w, h),
                _ => return Err(Corrupt),
            }
        }
        let (tag, data) = chunk(&mut chunks)?;
        if !matches!(tag, b"VP8 " | b"VP8L")
            || (alpha && tag != b"VP8 ")
            || dimensions(tag, data)? != (self.width, self.height)
        {
            return Err(Corrupt);
        }
        if tag == b"VP8 " {
            if (le24(data) >> 5) as usize > data.len() - 10 {
                return Err(Corrupt);
            }
            // vp8.rs: 384 YUV bytes per padded block plus the 30-byte MacroBlock
            // vector, including growth. Each successful partition consumes its
            // bytes before the next allocation. One failed u24 read can request
            // 16 MiB. Allow six payloads for read_to_end growth, chunks and boxing.
            cost += 512 * w.div_ceil(16) * h.div_ceil(16) + (16 << 20) + 6 * data.len() as u64;
        } else {
            cost += lossless_workspace(&data[5..], w, h);
        }
        let payload = &self.chunks[..self.chunks.len() - chunks.len()];
        cost += 30 + payload.len() as u64;
        // A full RGBA frame is the output itself. RGB and inset frames need both.
        if pixels != canvas.pixels() || (tag == b"VP8 " && !alpha) {
            cost += 4 * pixels;
        }
        if cost > WORKSPACE {
            return Err(MediaError::WebPWorkspace { facts: canvas });
        }
        let mut still = Vec::with_capacity(30 + payload.len());
        still.extend_from_slice(b"RIFF");
        still.extend_from_slice(&(22 + payload.len() as u32).to_le_bytes());
        still.extend_from_slice(b"WEBPVP8X\x0a\0\0\0");
        still.extend_from_slice(&[if alpha || tag == b"VP8L" { 0x10 } else { 0 }, 0, 0, 0]);
        still.extend_from_slice(&(self.width - 1).to_le_bytes()[..3]);
        still.extend_from_slice(&(self.height - 1).to_le_bytes()[..3]);
        still.extend_from_slice(payload);
        Ok(still)
    }
}

pub(super) fn decode(
    bytes: &[u8],
    facts: ImageFacts,
    cancel: &Cancellation,
) -> Result<Decoded, MediaError> {
    let frame = first_frame(bytes, facts)?;
    let len = facts.rgba_len()?;
    let mut decoder = WebPDecoder::new(Cursor::new(frame.still(facts)?)).map_err(|_| Corrupt)?;
    let count = decoder.output_buffer_size().ok_or(Corrupt)?;
    if decoder.dimensions() != (frame.width, frame.height) || count > len {
        return Err(Corrupt);
    }
    if cancel.cancelled() {
        return Err(MediaError::Cancelled);
    }
    let mut pixels = vec![0; count];
    decoder.read_image(&mut pixels).map_err(|_| Corrupt)?;
    if cancel.cancelled() {
        return Err(MediaError::Cancelled);
    }
    let rgba = if count == len {
        pixels
    } else {
        // Both blend modes put the source over a transparent first canvas. The ANIM
        // colour is a hint, and disposal doesn't happen until the picture advances.
        let mut rgba = vec![0; len];
        let (canvas, _) = rgba.as_chunks_mut::<4>();
        let channels = if decoder.has_alpha() { 4 } else { 3 };
        for (y, row) in pixels
            .chunks_exact(frame.width as usize * channels)
            .enumerate()
        {
            let start = (frame.y as usize + y) * facts.width as usize + frame.x as usize;
            for (src, dst) in row.chunks_exact(channels).zip(&mut canvas[start..]) {
                dst[3] = 255;
                dst[..channels].copy_from_slice(src);
            }
        }
        rgba
    };
    Ok(Decoded {
        facts,
        preview: facts.full_size(),
        rgba,
        animated: frame.animated,
    })
}
