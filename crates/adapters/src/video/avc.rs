//! Check picture boundaries independently of the sample tables. One progressive
//! reference picture per sample and picture order type 2 keep decode order equal
//! to display order. The decoder, not this reader, validates compressed pixels.
use super::Result;
use diffz_core::media::video::Failure::*;

pub(super) struct Codec {
    frame_bits: u32,
    next: Option<u32>,
}

impl Codec {
    pub fn new(config: &[u8], width: u32, height: u32) -> Result<Self> {
        if config.len() < 7 || config[0] != 1 || config[4..6] != [0xff, 0xe1] {
            return Err(Unsupported);
        }
        let (sps, rest) = parameter(&config[6..])?;
        let (pps, tail) = parameter(rest.strip_prefix(&[1]).ok_or(Unsupported)?)?;
        let high = config[1] == 100;
        if !(tail.is_empty() || high && tail == [0xfd, 0xf8, 0xf8, 0])
            || sps.len() < 5
            || sps[0] != 0x67
            || sps[1..4] != config[1..4]
            || pps.first() != Some(&0x68)
        {
            return Err(Unsupported);
        }
        if !matches!(config[1], 66 | 77 | 100)
            || config[2] & 3 != 0
            || !(10..=52).contains(&config[3])
        {
            return Err(Unsupported);
        }
        let mut s = Bits::new(&sps[4..])?;
        s.expect_ue(0)?; // only parameter set zero
        if high {
            s.expect_ue(1)?; // 4:2:0
            s.expect_ue(0)?;
            s.expect_ue(0)?;
            s.zero(2)?; // no bypass or scaling matrices
        }
        let frame_bits = s.bounded(12)? + 4;
        s.expect_ue(2)?;
        let refs = s.bounded(4)?;
        s.zero(1)?;
        let coded_width = (s.bounded(79)? + 1) * 16;
        let coded_height = (s.bounded(44)? + 1) * 16;
        // A sample cannot represent just one field.
        if !s.flag()? {
            return Err(Unsupported);
        }
        s.read(1)?;
        let (mut right, mut bottom) = (0, 0);
        if s.flag()? {
            s.expect_ue(0)?;
            right = s.bounded(7)? * 2;
            s.expect_ue(0)?;
            bottom = s.bounded(7)? * 2;
        }
        if coded_width - right != width || coded_height - bottom != height {
            return Err(Unsupported);
        }
        if s.flag()? {
            vui(&mut s, refs)?;
        }
        s.finish()?;
        picture_parameters(&mut Bits::new(&pps[1..])?, high)?;
        Ok(Self {
            frame_bits,
            next: None,
        })
    }

    pub fn sample(&mut self, mut bytes: &[u8], key: bool) -> Result<()> {
        // Permit an access unit delimiter and unregistered encoder information
        // before the slice, never a second slice or an in-band parameter change.
        let mut prefix = 0;
        while !bytes.is_empty() {
            let length = u32::from_be_bytes(*bytes.first_chunk().ok_or(Corrupt)?) as usize;
            let (nal, tail) = bytes[4..].split_at_checked(length).ok_or(Corrupt)?;
            bytes = tail;
            let (&tag, payload) = nal.split_first().ok_or(Corrupt)?;
            match tag {
                9 if prefix == 0 && payload.len() == 1 && payload[0] & 31 == 16 => prefix = 1,
                6 if prefix < 2 && payload.len() <= 4096 => {
                    encoder_info(payload)?;
                    prefix = 2;
                }
                0x21 | 0x41 | 0x61 | 0x25 | 0x45 | 0x65 if bytes.is_empty() => {
                    let idr = tag & 31 == 5;
                    // A sync sample need not use our IDR-only access pattern.
                    if idr != key {
                        return Err(Unsupported);
                    }
                    let mut slice = Bits::new(payload)?;
                    slice.expect_ue(0)?; // first macroblock
                    match (idr, slice.ue()?) {
                        (true, 2 | 7) | (false, 0 | 5) => (),
                        _ => return Err(Unsupported),
                    }
                    slice.expect_ue(0)?;
                    let number = slice.read(self.frame_bits)?;
                    if idr {
                        if number != 0 {
                            return Err(Corrupt);
                        }
                        slice.bounded(65535)?;
                    } else if Some(number) != self.next {
                        // Reference management can reset numbering between IDRs.
                        return Err(Unsupported);
                    }
                    self.next = Some((number + 1) % (1 << self.frame_bits));
                    return Ok(());
                }
                _ => return Err(Unsupported),
            }
        }
        Err(Corrupt)
    }
}

fn parameter(bytes: &[u8]) -> Result<(&[u8], &[u8])> {
    let length = u16::from_be_bytes(*bytes.first_chunk().ok_or(Corrupt)?) as usize;
    if length > 1024 {
        return Err(Limit);
    }
    bytes[2..].split_at_checked(length).ok_or(Corrupt)
}

fn vui(s: &mut Bits, refs: u32) -> Result<()> {
    // Keep the pixel aspect consistent with the container and the fixed mat.
    if s.flag()? && s.read(8)? != 1 {
        return Err(Unsupported);
    }
    if s.flag()? {
        s.read(1)?;
    }
    if s.flag()? {
        s.read(4)?;
        if s.flag()? {
            s.read(24)?;
        }
    }
    if s.flag()? {
        s.bounded(5)?;
        s.bounded(5)?;
    }
    if s.flag()? {
        if s.read(32)? == 0 || s.read(32)? == 0 {
            return Err(Corrupt);
        }
        s.read(1)?;
    }
    s.zero(3)?; // no HRD or picture structure signalling
    if s.flag()? {
        s.read(1)?;
        for _ in 0..4 {
            s.bounded(16)?;
        }
        s.expect_ue(0)?; // max_num_reorder_frames
        if s.bounded(4)? < refs {
            return Err(Corrupt);
        }
    }
    Ok(())
}

fn picture_parameters(p: &mut Bits, high: bool) -> Result<()> {
    p.expect_ue(0)?;
    p.expect_ue(0)?;
    p.read(1)?;
    p.zero(1)?;
    p.expect_ue(0)?; // no slice groups
    p.bounded(3)?;
    p.bounded(3)?;
    p.read(3)?;
    p.bounded(52)?;
    p.bounded(52)?;
    p.bounded(24)?;
    p.read(2)?;
    p.zero(1)?; // no redundant pictures
    if !p.at_end() {
        if !high {
            return Err(Unsupported);
        }
        p.read(1)?;
        p.zero(1)?;
        p.bounded(24)?;
    }
    p.finish()
}

fn encoder_info(payload: &[u8]) -> Result<()> {
    let rbsp = Bits::new(payload)?;
    let mut rest = rbsp.bytes.strip_prefix(&[5]).ok_or(Unsupported)?;
    let mut size = 0;
    loop {
        let (&n, tail) = rest.split_first().ok_or(Corrupt)?;
        size += n as usize;
        rest = tail;
        if n != 255 {
            break;
        }
    }
    if size < 16 || rest.len() <= size {
        return Err(Corrupt);
    }
    // A single SEI unit can carry more than one message.
    if rest.len() > size + 1 {
        return Err(Unsupported);
    }
    if rest[size] != 0x80 {
        return Err(Corrupt);
    }
    Ok(())
}

struct Bits {
    bytes: Vec<u8>,
    bit: usize,
}
impl Bits {
    fn new(encoded: &[u8]) -> Result<Self> {
        // Retain only a bounded prefix of slice data, even for a 16 MiB picture.
        let mut bytes = Vec::with_capacity(encoded.len().min(4096));
        let mut zeros = 0;
        for (i, &b) in encoded.iter().enumerate() {
            if zeros == 2 {
                if b < 3 {
                    return Err(Corrupt);
                }
                if b == 3 {
                    match encoded.get(i + 1) {
                        Some(0..=3) => (),
                        // A slice can end with an escaped CABAC zero word.
                        None => return Err(Unsupported),
                        _ => return Err(Corrupt),
                    }
                    zeros = 0;
                    continue;
                }
            }
            zeros = if b == 0 { zeros + 1 } else { 0 };
            if bytes.len() < 4096 {
                bytes.push(b);
            }
        }
        Ok(Self { bytes, bit: 0 })
    }
    fn read(&mut self, n: u32) -> Result<u32> {
        let mut value = 0;
        for _ in 0..n {
            let byte = self.bytes.get(self.bit / 8).ok_or(Corrupt)?;
            value = value << 1 | u32::from((byte >> (7 - self.bit % 8)) & 1);
            self.bit += 1;
        }
        Ok(value)
    }
    fn flag(&mut self) -> Result<bool> {
        Ok(self.read(1)? != 0)
    }
    fn zero(&mut self, n: u32) -> Result<()> {
        if self.read(n)? == 0 {
            Ok(())
        } else {
            Err(Unsupported)
        }
    }
    fn ue(&mut self) -> Result<u32> {
        let mut n = 0;
        while !self.flag()? {
            n += 1;
            if n > 16 {
                return Err(Limit);
            }
        }
        Ok((1 << n) - 1 + self.read(n)?)
    }
    fn bounded(&mut self, max: u32) -> Result<u32> {
        let value = self.ue()?;
        if value > max {
            return Err(Limit);
        }
        Ok(value)
    }
    fn expect_ue(&mut self, expected: u32) -> Result<()> {
        if self.ue()? != expected {
            return Err(Unsupported);
        }
        Ok(())
    }
    fn at_end(&self) -> bool {
        self.bit / 8 + 1 == self.bytes.len() && self.bytes[self.bit / 8] << (self.bit % 8) == 0x80
    }
    fn finish(&self) -> Result<()> {
        if self.at_end() { Ok(()) } else { Err(Corrupt) }
    }
}
