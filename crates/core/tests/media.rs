//! Bounded image previews.
#[path = "media/reduction.rs"]
mod reduction;
#[path = "media/stills.rs"]
mod stills;
use diffz_core::{
    media::{Budget, ImageFacts, ImageFormat, MediaError, decode, facts, facts_from, sniff},
    provider::Cancellation,
};
use image::{DynamicImage, RgbaImage};
use std::io::{self, Cursor, Read};

fn picture(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
    })
}
fn encode(image: DynamicImage, format: image::ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(vec![]);
    image.write_to(&mut out, format).unwrap();
    out.into_inner()
}
fn png(width: u32, height: u32) -> Vec<u8> {
    encode(picture(width, height).into(), image::ImageFormat::Png)
}
fn jpeg(width: u32, height: u32) -> Vec<u8> {
    encode(
        DynamicImage::ImageRgb8(DynamicImage::from(picture(width, height)).to_rgb8()),
        image::ImageFormat::Jpeg,
    )
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}
fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    let mut body = kind.to_vec();
    body.extend_from_slice(data);
    out.extend_from_slice(&body);
    out.extend_from_slice(&crc32(&body).to_be_bytes());
    out
}
const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// The signature and an IHDR declaring `width` by `height`, and nothing else.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    let mut ihdr = width.to_be_bytes().to_vec();
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut out = SIGNATURE.to_vec();
    out.extend(chunk(b"IHDR", &ihdr));
    out
}

/// A zlib stream of about `matches` * 258 zero bytes, in a few kilobytes.
fn zeros(matches: usize) -> Vec<u8> {
    let mut bits: Vec<bool> = vec![];
    let mut put = |value: u32, count: u32, high_first: bool| {
        for i in 0..count {
            let shift = if high_first { count - 1 - i } else { i };
            bits.push((value >> shift) & 1 == 1);
        }
    };
    put(1, 1, false); // last block
    put(1, 2, false); // fixed Huffman codes
    put(0b0011_0000, 8, true); // literal 0
    for _ in 0..matches {
        put(0b1100_0101, 8, true); // length 258
        put(0, 5, true); // distance 1
    }
    put(0, 7, true); // end of block
    let mut out = vec![0x78, 0x9C];
    out.extend(bits.chunks(8).map(|byte| {
        byte.iter()
            .enumerate()
            .fold(0u8, |acc, (i, bit)| acc | (u8::from(*bit) << i))
    }));
    let length = 1 + matches as u32 * 258;
    out.extend_from_slice(&((length % 65521) << 16 | 1).to_be_bytes());
    out
}

fn ok(bytes: &[u8]) -> diffz_core::media::Decoded {
    decode(bytes, &Budget::default(), &Cancellation::default()).unwrap()
}

#[test]
fn sniff_goes_by_the_first_bytes_and_nothing_else() {
    assert_eq!(sniff(&png(2, 2)), Some(ImageFormat::Png));
    assert_eq!(sniff(&jpeg(8, 8)), Some(ImageFormat::Jpeg));
    assert_eq!(sniff(b"GIF89a\x01\0\x01\0"), Some(ImageFormat::Gif));
    assert_eq!(sniff(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"), None);
    assert_eq!(sniff(b"just some text\n"), None);
    assert_eq!(sniff(b""), None);
    assert_eq!(sniff(&SIGNATURE[..4]), None);
}

#[test]
fn facts_reads_the_size_of_a_png_and_a_jpeg() {
    assert_eq!(
        facts(&png(800, 600)),
        Ok(ImageFacts {
            format: ImageFormat::Png,
            width: 800,
            height: 600
        })
    );
    assert_eq!(
        facts(&jpeg(320, 200)),
        Ok(ImageFacts {
            format: ImageFormat::Jpeg,
            width: 320,
            height: 200
        })
    );
}

#[test]
fn facts_refuses_what_is_not_a_whole_png_or_jpeg_header() {
    let whole = png(40, 40);
    assert_eq!(facts(&whole[..20]), Err(MediaError::Corrupt));
    assert_eq!(facts(&whole[..8]), Err(MediaError::Corrupt));
    assert_eq!(facts(&jpeg(40, 40)[..12]), Err(MediaError::Corrupt));
    assert_eq!(
        facts(b"GIF89a\x01\0\x01\0\0\0\0;"),
        Ok(ImageFacts {
            format: ImageFormat::Gif,
            width: 1,
            height: 1
        })
    );
    assert_eq!(
        facts(b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4\" height=\"4\"/>"),
        Err(MediaError::Unsupported)
    );
    assert_eq!(facts(b"hello\n"), Err(MediaError::Unsupported));
    assert_eq!(facts(&png_header(0, 5)), Err(MediaError::Corrupt));
    // A name never decides: PNG bytes are a PNG whatever they are called.
    assert_eq!(facts(&whole).unwrap().format, ImageFormat::Png);
}

/// Serves `served`, then fails the way a read of more of the file would.
struct FailsPast {
    served: Cursor<Vec<u8>>,
    reads_past: bool,
}
impl Read for FailsPast {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.served.read(buf)?;
        if n == 0 && !buf.is_empty() {
            self.reads_past = true;
            return Err(io::Error::other("read past the header"));
        }
        Ok(n)
    }
}

#[test]
fn facts_stops_at_the_header() {
    for header in [png_header(20_000, 20_000), jpeg(64, 48)] {
        let end = match sniff(&header) {
            Some(ImageFormat::Png) => header.len(),
            _ => {
                header
                    .windows(2)
                    .position(|w| w == [0xFF, 0xC0])
                    .expect("baseline frame header")
                    + 11
            }
        };
        let mut reader = FailsPast {
            served: Cursor::new(header[..end].to_vec()),
            reads_past: false,
        };
        let found = facts_from(&mut reader).unwrap();
        assert!(!reader.reads_past, "{found:?} read beyond the header");
    }
}

#[test]
fn a_png_declaring_twenty_thousand_pixels_a_side_is_refused_from_its_header() {
    let mut huge = png_header(20_000, 20_000);
    huge.extend_from_slice(b"not image data, and never read");
    let refused = decode(&huge, &Budget::default(), &Cancellation::default());
    assert_eq!(
        refused,
        Err(MediaError::TooLarge {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width: 20_000,
                height: 20_000
            }
        })
    );
}

#[test]
fn the_side_and_pixel_budgets_are_separate() {
    // 5000 x 5000 is within the side limit and over the pixel limit.
    assert!(matches!(
        decode(
            &png_header(5000, 5000),
            &Budget::default(),
            &Cancellation::default()
        ),
        Err(MediaError::TooLarge { .. })
    ));
    // 9000 x 10 is within the pixel limit and over the side limit.
    assert!(matches!(
        decode(
            &png_header(9000, 10),
            &Budget::default(),
            &Cancellation::default()
        ),
        Err(MediaError::TooLarge { .. })
    ));
}

#[test]
fn an_encoded_file_over_the_byte_budget_is_refused_first() {
    let bytes = png(64, 64);
    let budget = Budget {
        source_bytes: bytes.len() as u64 - 1,
        ..Budget::default()
    };
    assert_eq!(
        decode(&bytes, &budget, &Cancellation::default()),
        Err(MediaError::TooManyBytes {
            bytes: bytes.len() as u64
        })
    );
    // Even garbage is judged by its size before anything else.
    assert!(matches!(
        decode(
            &[0; 100],
            &Budget {
                source_bytes: 10,
                ..Budget::default()
            },
            &Cancellation::default()
        ),
        Err(MediaError::TooManyBytes { bytes: 100 })
    ));
}

#[test]
fn a_header_that_understates_the_file_is_refused_by_the_decoders_own_limit() {
    // An 8 x 8 image whose text chunk expands to about 8 MB.
    let plain = png(8, 8);
    let mut bomb = b"note\0\0".to_vec();
    bomb.extend(zeros(31_000));
    let mut bytes = plain[..33].to_vec();
    bytes.extend(chunk(b"zTXt", &bomb));
    bytes.extend_from_slice(&plain[33..]);
    let budget = Budget {
        pixels: 1000,
        ..Budget::default()
    };
    let refused = decode(&bytes, &budget, &Cancellation::default());
    assert_eq!(
        refused,
        Err(MediaError::TooLarge {
            facts: facts(&plain).unwrap()
        })
    );
    // The same bytes decode under the default budget, so the limit was the reason.
    assert_eq!(ok(&bytes).rgba.len(), 8 * 8 * 4);
}

#[test]
fn a_jpeg_the_header_reader_and_the_decoder_read_differently_is_refused_before_it_allocates() {
    let real = encode(
        DynamicImage::ImageLuma8(image::GrayImage::from_pixel(64, 64, image::Luma([128]))),
        image::ImageFormat::Jpeg,
    );
    // The header reader takes FF 01 as a marker with no length and reaches the 8 x 8 frame
    // header. The decoder takes the next two bytes as that marker's length, skips over it, and
    // finds the 64 x 64 image.
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0x01, 0xFF, 0xC0];
    let start = bytes.len();
    bytes.extend_from_slice(&[0x00, 0x0B, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
    bytes.resize(start + 0xFFC0 - 2, 0x55);
    bytes.extend_from_slice(&real[2..]);
    assert_eq!(facts(&bytes).unwrap().width, 8);
    // The side limit would refuse the 64 x 64 image as too large if the decoder were asked first.
    let budget = Budget {
        side: 8,
        pixels: 64,
        ..Budget::default()
    };
    assert_eq!(
        decode(&bytes, &budget, &Cancellation::default()),
        Err(MediaError::Corrupt)
    );
}

#[test]
fn a_decoded_png_and_jpeg_are_straight_alpha_rgba_at_the_declared_size() {
    for bytes in [png(800, 600), jpeg(800, 600)] {
        let decoded = ok(&bytes);
        assert_eq!((decoded.facts.width, decoded.facts.height), (800, 600));
        assert_eq!(decoded.rgba.len(), 800 * 600 * 4);
        assert_eq!(decoded.facts, facts(&bytes).unwrap());
    }
    let decoded = ok(&png(800, 600));
    assert_eq!(&decoded.rgba[..4], &[0, 0, 0, 255]);
    let at = (5 * 800 + 7) * 4;
    assert_eq!(&decoded.rgba[at..at + 4], &[7, 5, 12, 255]);
}

#[test]
fn a_png_with_transparency_keeps_its_alpha_unpremultiplied() {
    let mut image = RgbaImage::new(2, 1);
    image.put_pixel(0, 0, image::Rgba([200, 100, 50, 128]));
    image.put_pixel(1, 0, image::Rgba([10, 20, 30, 0]));
    let bytes = encode(image.into(), image::ImageFormat::Png);
    assert_eq!(ok(&bytes).rgba, [200, 100, 50, 128, 10, 20, 30, 0]);
}

#[test]
fn a_cancelled_decode_returns_without_decoding() {
    let cancel = Cancellation::default();
    cancel.cancel();
    assert_eq!(
        decode(&png(800, 600), &Budget::default(), &cancel),
        Err(MediaError::Cancelled)
    );
}

#[test]
fn a_damaged_file_is_corrupt_and_not_a_panic() {
    let whole = png(64, 64);
    // The header is whole and the pixel data is not.
    let cut = &whole[..whole.len() / 2];
    assert_eq!(
        decode(cut, &Budget::default(), &Cancellation::default()),
        Err(MediaError::Corrupt)
    );
    let jpeg = jpeg(64, 64);
    assert_eq!(
        decode(
            &jpeg[..jpeg.len() / 2],
            &Budget::default(),
            &Cancellation::default()
        )
        .map(|_| ())
        .unwrap_err()
        .to_string(),
        MediaError::Corrupt.to_string()
    );
    assert_eq!(
        decode(b"GIF89a", &Budget::default(), &Cancellation::default()),
        Err(MediaError::Corrupt)
    );
}

#[test]
fn an_animated_png_decodes_as_its_default_image() {
    let plain = png(16, 16);
    // acTL announces two frames and fcTL makes the first one the default image.
    let mut animated = plain[..33].to_vec();
    animated.extend(chunk(b"acTL", &[0, 0, 0, 2, 0, 0, 0, 0]));
    let mut frame = vec![0, 0, 0, 0];
    frame.extend_from_slice(&16u32.to_be_bytes());
    frame.extend_from_slice(&16u32.to_be_bytes());
    frame.extend_from_slice(&[0; 8]);
    frame.extend_from_slice(&[0, 1, 0, 10, 0, 0]);
    animated.extend(chunk(b"fcTL", &frame));
    animated.extend_from_slice(&plain[33..plain.len() - 12]);
    let mut second = vec![0, 0, 0, 1];
    second.extend(std::iter::repeat_n(0u8, 64));
    animated.extend(chunk(b"fdAT", &second));
    animated.extend_from_slice(&plain[plain.len() - 12..]);
    let decoded = ok(&animated);
    assert!(decoded.animated);
    assert!(!ok(&plain).animated);
    assert_eq!(decoded.rgba, ok(&plain).rgba);
}

fn apng_with_poster(side: u32, interlaced: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut info = png::Info::with_size(side, side);
    info.interlaced = interlaced;
    let mut encoder = png::Encoder::with_info(&mut bytes, info).unwrap();
    encoder.set_animated(2, 0).unwrap();
    encoder.set_sep_def_img(true).unwrap();
    let mut writer = encoder.write_header().unwrap();
    for gray in [40, 90, 140] {
        writer
            .write_image_data(&vec![gray; (side * side) as usize])
            .unwrap();
    }
    writer.finish().unwrap();
    bytes
}

#[test]
fn interlaced_apng_keeps_its_separate_default_image() {
    // A single pixel has the same scanline in Adam7 and non-interlaced PNGs.
    let decoded = ok(&apng_with_poster(1, true));
    assert!(decoded.animated);
    assert_eq!(decoded.rgba, [40, 40, 40, 255]);
}
