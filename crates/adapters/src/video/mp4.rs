//! A fixed-depth MP4 reader. Only named children are consumed; leftovers include
//! duplicate boxes, edits, composition offsets, encryption and extra tracks.
use super::{Result, avc};
use diffz_core::media::video::{Failure::*, INPUT_LIMIT};

const MAX_FRAMES: usize = 300;
const MAX_MS: u32 = 15_000;

pub(super) fn inspect(bytes: &[u8]) -> Result<Option<Box<[u32]>>> {
    if bytes.len() > INPUT_LIMIT {
        return Err(Limit);
    }
    if bytes.get(4..8) != Some(b"ftyp") {
        return Err(Unsupported);
    }
    let mut root = Boxes::parse(bytes)?;
    // A pipe cannot seek back to media encountered before the index.
    if root.0.last().map(|b| b.0) != Some(b"mdat") {
        return Err(Unsupported);
    }
    let brand = root.take(b"ftyp")?;
    if !(8..=64).contains(&brand.len())
        || !brand.len().is_multiple_of(4)
        || !matches!(&brand[..4], b"isom" | b"iso2" | b"mp41" | b"mp42" | b"avc1")
    {
        return Err(Unsupported);
    }
    let movie = root.take(b"moov")?;
    let data = root.take(b"mdat")?;
    // Some demuxers reinterpret a nonempty free box as a hidden movie.
    if root.optional(b"free").is_some_and(|b| !b.is_empty()) {
        return Err(Unsupported);
    }
    root.finish()?;
    let offset = bytes.len() - data.len();
    if offset > 65536 {
        return Err(Limit);
    }
    let mut movie = Boxes::parse(movie)?;
    let mvhd = header(movie.take(b"mvhd")?, 100)?;
    if word(mvhd, 20)? != 65536 || !identity(mvhd, 36) {
        return Err(Unsupported);
    }
    if let Some(tags) = movie.optional(b"udta") {
        encoder_tag(tags)?;
    }
    let mut track = Boxes::parse(movie.take(b"trak")?)?;
    movie.finish()?;
    let tkhd = track.take(b"tkhd")?;
    if tkhd.len() != 84
        || !matches!(word(tkhd, 0)?, 1 | 3 | 7)
        || word(tkhd, 12)? == 0
        || !identity(tkhd, 40)
    {
        return Err(Unsupported);
    }
    let mut media = Boxes::parse(track.take(b"mdia")?)?;
    track.finish()?;
    let mdhd = header(media.take(b"mdhd")?, 24)?;
    handler(media.take(b"hdlr")?, b"vide")?;
    let mut info = Boxes::parse(media.take(b"minf")?)?;
    media.finish()?;
    if info.take(b"vmhd")? != b"\0\0\0\x01\0\0\0\0\0\0\0\0" {
        return Err(Unsupported);
    }
    let refs = single(info.take(b"dinf")?, b"dref")?;
    if single(one_entry(refs)?, b"url ")? != 1u32.to_be_bytes() {
        return Err(Unsupported);
    }
    let mut tables = Boxes::parse(info.take(b"stbl")?)?;
    info.finish()?;
    let mut codec = description(tables.take(b"stsd")?, tkhd)?;
    let sizes = sizes(tables.take(b"stsz")?)?;
    let durations = tables.take(b"stts")?;
    let map = tables.take(b"stsc")?;
    let offsets = tables.take(b"stco")?;
    let sync = tables
        .optional(b"stss")
        .map(|b| entries(b, 4))
        .transpose()?;
    // Composition offsets can change the presentation duration. Exclude them
    // before comparing the decode timeline with the presentation clocks.
    tables.finish()?;
    let times = timing(durations, sizes.len(), mvhd, tkhd, mdhd)?;
    chunks(map, offsets, offset..bytes.len(), &sizes)?;
    let mut keys = sync.unwrap_or_default();
    let mut rest = data;
    for (index, size) in sizes.into_iter().enumerate() {
        let (sample, tail) = rest.split_at_checked(size).ok_or(Corrupt)?;
        rest = tail;
        let key = sync.is_none() || (!keys.is_empty() && word(keys, 0)? as usize == index + 1);
        if key && sync.is_some() {
            keys = &keys[4..];
        }
        codec.sample(sample, key)?;
    }
    if !keys.is_empty() {
        return Err(Corrupt);
    }
    if !rest.is_empty() {
        return Err(Unsupported);
    }
    Ok(times)
}

fn identity(bytes: &[u8], offset: usize) -> bool {
    let mut matrix = [0; 36];
    matrix[1] = 1;
    matrix[17] = 1;
    matrix[32] = 64;
    bytes[offset..offset + 36] == matrix
}

fn handler(bytes: &[u8], kind: &[u8; 4]) -> Result<()> {
    if !(24..=280).contains(&bytes.len()) || bytes[..8] != [0; 8] || &bytes[8..12] != kind {
        return Err(Unsupported);
    }
    Ok(())
}

// Accept the common muxer signature, not arbitrary nested metadata or cover art.
fn encoder_tag(tags: &[u8]) -> Result<()> {
    let mut meta = Boxes::parse(full(single(tags, b"meta")?)?)?;
    handler(meta.take(b"hdlr")?, b"mdir")?;
    let data = single(single(meta.take(b"ilst")?, b"\xa9too")?, b"data")?;
    if !(8..=264).contains(&data.len()) || word(data, 0)? != 1 || word(data, 4)? != 0 {
        return Err(Unsupported);
    }
    meta.finish()
}

fn description(bytes: &[u8], track: &[u8]) -> Result<avc::Codec> {
    let entry = single(one_entry(bytes)?, b"avc1")?;
    let (fields, extra) = entry.split_at_checked(78).ok_or(Corrupt)?;
    let width = u32::from(u16::from_be_bytes([fields[24], fields[25]]));
    let height = u32::from(u16::from_be_bytes([fields[26], fields[27]]));
    if !(1..=1280).contains(&width) || !(1..=720).contains(&height) {
        return Err(Limit);
    }
    let mut extra = Boxes::parse(extra)?;
    if let Some(aspect) = extra.optional(b"pasp")
        && (aspect.len() != 8 || word(aspect, 0)? == 0 || word(aspect, 0)? != word(aspect, 4)?)
    {
        return Err(Unsupported);
    }
    // The track describes the presentation, not necessarily the sample grid.
    // Even square pixels can be scaled to a different display size.
    if fields[..8] != 1u64.to_be_bytes()
        || fields[8..24] != [0; 16]
        || fields[40..42] != [0, 1]
        || fields[42] > 31
        || fields[74..] != [0, 24, 255, 255]
        || word(track, 76)? != width << 16
        || word(track, 80)? != height << 16
    {
        return Err(Unsupported);
    }
    if extra.optional(b"btrt").is_some_and(|b| b.len() != 12) {
        return Err(Corrupt);
    }
    let config = extra.take(b"avcC")?;
    extra.finish()?;
    avc::Codec::new(config, width, height)
}

fn sizes(table: &[u8]) -> Result<Vec<usize>> {
    let table = full(table)?;
    let fixed = word(table, 0)? as usize;
    let count = word(table, 4)? as usize;
    if !(1..=MAX_FRAMES).contains(&count) {
        return Err(Limit);
    }
    if fixed != 0 && table.len() == 8 {
        return Ok(vec![fixed; count]);
    }
    if fixed != 0 || table.len() != 8 + count * 4 {
        return Err(Corrupt);
    }
    (0..count)
        .map(|i| Ok(word(table, 8 + i * 4)? as usize))
        .collect()
}

// Require every sample to belong to exactly one chunk, in order, with no gaps.
fn chunks(
    map: &[u8],
    offsets: &[u8],
    media: std::ops::Range<usize>,
    sizes: &[usize],
) -> Result<()> {
    let mut pos = media.start;
    let mut runs = entries(map, 12)?;
    let offsets = entries(offsets, 4)?;
    let mut index = 0;
    let mut count = 0;
    for (i, chunk) in offsets.as_chunks::<4>().0.iter().enumerate() {
        if !runs.is_empty() && word(runs, 0)? as usize == i + 1 {
            count = word(runs, 4)? as usize;
            if word(runs, 8)? != 1 {
                return Err(Unsupported);
            }
            runs = &runs[12..];
        }
        let start = word(chunk, 0)? as usize;
        if count == 0 || count > sizes.len() - index || !media.contains(&start) {
            return Err(Corrupt);
        }
        // A muxer can pad or reorder chunks. We require a single forward pass.
        if start != pos {
            return Err(Unsupported);
        }
        for size in &sizes[index..index + count] {
            pos = pos.checked_add(*size).ok_or(Corrupt)?;
        }
        index += count;
    }
    if !runs.is_empty() || index != sizes.len() {
        return Err(Corrupt);
    }
    Ok(())
}

fn timing(
    table: &[u8],
    count: usize,
    movie: &[u8],
    track: &[u8],
    media: &[u8],
) -> Result<Option<Box<[u32]>>> {
    let media_scale = word(media, 12)?;
    let movie_scale = word(movie, 12)?;
    if media_scale == 0 || movie_scale == 0 {
        return Err(Corrupt);
    }
    let mut times = Vec::with_capacity(count + 1);
    let scale = u64::from(media_scale);
    let mut total = 0u64;
    let mut samples = 0;
    let mut timed = true;
    times.push(0);
    for run in entries(table, 8)?.as_chunks::<8>().0 {
        let n = word(run, 0)? as usize;
        let ticks = u64::from(word(run, 4)?);
        if n == 0 || n > count - samples {
            return Err(Corrupt);
        }
        samples += n;
        // Only an exact 60 fps sample may fall below the 20 ms playback floor.
        // The products of a 32-bit field and these constants fit in u64.
        let millis = ticks * 1000;
        if !(20 * scale..=1000 * scale).contains(&millis) && ticks * 60 != scale {
            return Err(Limit);
        }
        // A fractional sample rules out playback, not validation of later runs.
        timed &= millis.is_multiple_of(scale);
        for _ in 0..n {
            total = total.checked_add(ticks).ok_or(Limit)?;
            let elapsed = total.checked_mul(1000).ok_or(Limit)?;
            if elapsed > u64::from(MAX_MS) * scale {
                return Err(Limit);
            }
            if timed {
                times.push((elapsed / scale) as u32);
            }
        }
    }
    if samples != count {
        return Err(Corrupt);
    }
    for (duration, scale) in [
        (word(movie, 16)?, movie_scale),
        (word(track, 20)?, movie_scale),
        (word(media, 16)?, media_scale),
    ] {
        if duration == 0 || duration == u32::MAX {
            timed = false;
            continue;
        }
        // A coarse movie clock can place the end between ticks. Refuse either
        // adjacent tick without rounding or claiming the clocks contradict.
        // The sum of media ticks times a second 32-bit clock can exceed u64.
        let difference = (u128::from(duration) * u128::from(media_scale))
            .abs_diff(u128::from(total) * u128::from(scale));
        match difference {
            0 => (),
            d if d < u128::from(media_scale) => return Err(Unsupported),
            _ => return Err(Corrupt),
        }
    }
    Ok(timed.then(|| times.into_boxed_slice()))
}

fn word(bytes: &[u8], i: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(
        bytes.get(i..i + 4).ok_or(Corrupt)?.try_into().unwrap(),
    ))
}
fn full(bytes: &[u8]) -> Result<&[u8]> {
    if word(bytes, 0)? != 0 {
        return Err(Unsupported);
    }
    Ok(&bytes[4..])
}
fn header(bytes: &[u8], len: usize) -> Result<&[u8]> {
    full(bytes)?;
    if bytes.len() != len {
        return Err(Corrupt);
    }
    Ok(bytes)
}
fn one_entry(bytes: &[u8]) -> Result<&[u8]> {
    let bytes = full(bytes)?;
    if word(bytes, 0)? != 1 {
        return Err(Unsupported);
    }
    Ok(&bytes[4..])
}
fn entries(bytes: &[u8], width: usize) -> Result<&[u8]> {
    let bytes = full(bytes)?;
    let n = word(bytes, 0)? as usize;
    if n > MAX_FRAMES || bytes.len() != 4 + n * width {
        return Err(Corrupt);
    }
    Ok(&bytes[4..])
}
fn single<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Result<&'a [u8]> {
    let mut boxes = Boxes::parse(bytes)?;
    let body = boxes.take(kind)?;
    boxes.finish()?;
    Ok(body)
}
struct Boxes<'a>(Vec<(&'a [u8], &'a [u8])>);
impl<'a> Boxes<'a> {
    fn parse(mut bytes: &'a [u8]) -> Result<Self> {
        let mut boxes = Vec::new();
        while !bytes.is_empty() {
            if boxes.len() == 12 {
                return Err(Limit);
            }
            let size = word(bytes, 0)? as usize;
            // Zero extends to EOF; one signals a 64-bit size. We require
            // explicit 32-bit lengths even when the entire header is present.
            if bytes.len() < 8 || (size == 1 && bytes.len() < 16) {
                return Err(Corrupt);
            }
            if matches!(size, 0 | 1) {
                return Err(Unsupported);
            }
            if size < 8 || size > bytes.len() {
                return Err(Corrupt);
            }
            boxes.push((&bytes[4..8], &bytes[8..size]));
            bytes = &bytes[size..];
        }
        Ok(Self(boxes))
    }
    fn optional(&mut self, kind: &[u8; 4]) -> Option<&'a [u8]> {
        let i = self.0.iter().position(|(tag, _)| *tag == kind)?;
        Some(self.0.swap_remove(i).1)
    }
    fn take(&mut self, kind: &[u8; 4]) -> Result<&'a [u8]> {
        self.optional(kind).ok_or(Unsupported)
    }
    fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Unsupported)
        }
    }
}
