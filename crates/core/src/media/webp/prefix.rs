//! Bound image-webp 0.2.4's VP8L tables before handing it a stream. Only the
//! ancillary images precede the group declaration. Walk their tokens without
//! reconstructing pixels, applying transforms or reading the main image data.
use super::{Corrupt, MediaError};

type Result<T> = std::result::Result<T, MediaError>;

pub(super) fn workspace(stream: &[u8], mut width: u64, height: u64) -> Result<u64> {
    let mut bits = Bits { stream, at: 0 };
    let mut seen = [false; 4];
    let mut images = 0;
    while bits.read(1)? != 0 {
        let kind = bits.read(2)?;
        if std::mem::replace(&mut seen[kind], true) {
            return Err(Corrupt);
        }
        match kind {
            0 | 1 => {
                let cells = bits.cells(width, height)?;
                images += 4 * cells;
                bits.ancillary(cells)?;
            }
            2 => (), // Subtract green has no image.
            _ => {
                let colors = bits.read(8)? as u64 + 1;
                bits.ancillary(colors)?;
                width = width.div_ceil(match colors {
                    1..=2 => 8,
                    3..=4 => 4,
                    5..=16 => 2,
                    _ => 1,
                });
            }
        }
    }
    let cache = bits.cache()? as u64;
    let groups = if bits.read(1)? == 0 {
        1
    } else {
        let cells = bits.cells(width, height)?;
        images += 6 * cells; // RGBA and the collected u16 group indices
        bits.ancillary(cells)? + 1
    };

    // huffman.rs: five lookup tables of <=1024 u32s plus group Vec storage
    // (including doubling) fit 24 KiB/group. The five alphabets total 1088
    // symbols plus the cache. Even for invalid trees, each long symbol adds
    // at most one root and five node pairs (15 bits minus 10 lookup bits).
    // Capacity starts at twice the long count, so at most 16 nodes/symbol,
    // each <=16 bytes. The fixed reserve covers a growing tree's old buffer
    // and the single non-recursive group used by each ancillary image.
    Ok(images + groups * ((24 << 10) + 256 * (1088 + cache)))
}

struct Bits<'a> {
    stream: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn read(&mut self, n: usize) -> Result<usize> {
        let mut value = 0;
        for i in 0..n {
            let byte = *self.stream.get(self.at / 8).ok_or(Corrupt)?;
            value |= usize::from((byte >> (self.at % 8)) & 1) << i;
            self.at += 1;
        }
        Ok(value)
    }

    fn cells(&mut self, w: u64, h: u64) -> Result<u64> {
        let block = 4 << self.read(3)?;
        Ok(w.div_ceil(block) * h.div_ceil(block))
    }

    fn cache(&mut self) -> Result<usize> {
        if self.read(1)? == 0 {
            return Ok(0);
        }
        match self.read(4)? {
            n @ 1..=11 => Ok(1 << n),
            _ => Err(Corrupt),
        }
    }

    // Copies and cache references can only repeat earlier literals or zero.
    // Thus the greatest literal red:green is exactly the highest group index.
    fn ancillary(&mut self, mut cells: u64) -> Result<u64> {
        let cache = self.cache()?;
        let green = self.tree(280 + cache)?;
        let red = self.tree(256)?;
        let blue = self.tree(256)?;
        let alpha = self.tree(256)?;
        let distance = self.tree(40)?;
        let mut highest = 0;
        while cells != 0 {
            let length = match green.symbol(self)? {
                g @ 0..=255 => {
                    let r = red.symbol(self)?;
                    highest = highest.max(((r << 8) | g) as u64);
                    blue.symbol(self)?;
                    alpha.symbol(self)?;
                    1
                }
                code @ 256..=279 => {
                    let length = self.extra(code - 256)?;
                    let dist = distance.symbol(self)?;
                    self.extra(dist)?;
                    length as u64
                }
                _ => 1,
            };
            cells = cells.checked_sub(length).ok_or(Corrupt)?;
        }
        Ok(highest)
    }

    fn extra(&mut self, code: usize) -> Result<usize> {
        if code < 4 {
            return Ok(code + 1);
        }
        let n = (code - 2) / 2;
        Ok(((2 + (code & 1)) << n) + self.read(n)? + 1)
    }

    fn tree(&mut self, alphabet: usize) -> Result<Tree> {
        if self.read(1)? != 0 {
            let two = self.read(1)? != 0;
            let width = 1 + 7 * self.read(1)?;
            let mut symbols = vec![self.read(width)?];
            if two {
                symbols.push(self.read(8)?);
            }
            if symbols.iter().any(|&s| s >= alphabet) {
                return Err(Corrupt);
            }
            let mut counts = [0; 16];
            counts[1] = symbols.len();
            return Ok(Tree { counts, symbols });
        }
        const ORDER: [usize; 19] = [
            17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
        ];
        let mut codes = [0; 19];
        for &index in &ORDER[..4 + self.read(4)?] {
            codes[index] = self.read(3)?;
        }
        let lengths = Tree::canonical(&codes)?;
        // The optional limit counts encoded tokens, not expanded lengths.
        let limit = if self.read(1)? != 0 {
            let width = 2 + 2 * self.read(3)?;
            2 + self.read(width)?
        } else {
            alphabet
        };
        if limit > alphabet {
            return Err(Corrupt);
        }
        let mut codes = Vec::with_capacity(alphabet);
        let mut previous = 8;
        for _ in 0..limit {
            if codes.len() == alphabet {
                break;
            }
            let (length, count) = match lengths.symbol(self)? {
                0 => (0, 1),
                n @ 1..=15 => {
                    previous = n;
                    (n, 1)
                }
                16 => (previous, 3 + self.read(2)?),
                17 => (0, 3 + self.read(3)?),
                _ => (0, 11 + self.read(7)?),
            };
            if codes.len() + count > alphabet {
                return Err(Corrupt);
            }
            codes.resize(codes.len() + count, length);
        }
        Tree::canonical(&codes)
    }
}

/// Canonical order needs only the count at each depth and the sorted symbols.
struct Tree {
    counts: [usize; 16],
    symbols: Vec<usize>,
}

impl Tree {
    fn canonical(lengths: &[usize]) -> Result<Self> {
        let mut counts = [0; 16];
        let mut symbols = Vec::with_capacity(lengths.len());
        let mut free = 1usize;
        for (depth, count) in counts.iter_mut().enumerate().skip(1) {
            for (symbol, &len) in lengths.iter().enumerate() {
                if len == depth {
                    symbols.push(symbol);
                    *count += 1;
                }
            }
            free = (free * 2).checked_sub(*count).ok_or(Corrupt)?;
        }
        if symbols.len() != 1 && free != 0 {
            return Err(Corrupt);
        }
        Ok(Self { counts, symbols })
    }

    fn symbol(&self, bits: &mut Bits<'_>) -> Result<usize> {
        if self.symbols.len() == 1 {
            return Ok(self.symbols[0]);
        }
        let (mut index, mut offset) = (0, 0);
        for &count in &self.counts[1..] {
            index = index * 2 + bits.read(1)?;
            if index < count {
                return Ok(self.symbols[offset + index]);
            }
            index -= count;
            offset += count;
        }
        Err(Corrupt)
    }
}
