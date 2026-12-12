use super::*;
use diffz_core::media::{Decoded, PreviewSize, decode_preview};

fn preview(bytes: &[u8], budget: &Budget) -> Result<Decoded, MediaError> {
    decode_preview(bytes, budget, &Cancellation::default())
}

fn small() -> Budget {
    Budget {
        side: 2,
        ..Budget::default()
    }
}

#[test]
fn a_tall_indexed_screenshot_keeps_its_palette_alpha_and_original_facts() {
    // Two horizontal bands. The packed fixture doesn't need a source-sized RGBA buffer either.
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1200, 20_000);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::One);
        encoder.set_palette(&[10, 20, 30, 200, 100, 50]);
        encoder.set_trns(&[0, 128]);
        let mut data = vec![0; 150 * 20_000];
        data[150 * 10_000..].fill(255);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&data)
            .unwrap();
    }
    let budget = Budget::default();
    assert!(matches!(
        decode(&bytes, &budget, &Default::default()),
        Err(MediaError::TooLarge { .. })
    ));
    let image = preview(&bytes, &budget).unwrap();
    assert_eq!(image.facts, facts(&bytes).unwrap());
    assert_eq!(
        image.preview,
        PreviewSize {
            width: 246,
            height: 4096
        }
    );
    assert_eq!(image.rgba.len(), 246 * 4096 * 4);
    let (pixels, rest) = image.rgba.as_chunks::<4>();
    assert!(rest.is_empty());
    let (top, bottom) = pixels.split_at(pixels.len() / 2);
    assert!(top.iter().all(|&p| p == [10, 20, 30, 0]));
    assert!(bottom.iter().all(|&p| p == [200, 100, 50, 128]));
}

#[test]
fn samples_pixel_centres_in_both_axes_under_either_output_limit() {
    let bytes = png(4, 4);
    let full = preview(&bytes, &Budget::default()).unwrap();
    assert_eq!(full, ok(&bytes));
    assert_eq!(full.preview, full.facts.full_size());
    for budget in [
        small(),
        Budget {
            pixels: 4,
            ..Budget::default()
        },
    ] {
        let image = preview(&bytes, &budget).unwrap();
        assert_eq!(
            image.preview,
            PreviewSize {
                width: 2,
                height: 2
            }
        );
        assert_eq!(
            image.rgba,
            [1, 1, 2, 255, 3, 1, 4, 255, 1, 3, 4, 255, 3, 3, 6, 255]
        );
    }
    let gray = image::GrayAlphaImage::from_pixel(7, 1, image::LumaA([86, 130]));
    let bytes = encode(gray.into(), image::ImageFormat::Png);
    assert_eq!(
        preview(&bytes, &small()).unwrap().rgba,
        [86, 86, 86, 130, 86, 86, 86, 130]
    );
}

#[test]
fn reduced_apng_samples_only_the_default_image_and_keeps_the_animation_flag() {
    let bytes = apng_with_poster(4, false);
    let image = preview(&bytes, &small()).unwrap();
    assert!(image.animated);
    assert_eq!(
        image.facts.full_size(),
        PreviewSize {
            width: 4,
            height: 4
        }
    );
    assert_eq!(
        image.preview,
        PreviewSize {
            width: 2,
            height: 2
        }
    );
    assert_eq!(image.rgba, [40, 40, 40, 255].repeat(4));
    // Once IDAT ends the preview does not depend on the animation stream.
    let frame = bytes.windows(4).position(|w| w == b"fcTL").unwrap();
    assert_eq!(preview(&bytes[..frame + 4], &small()).unwrap(), image);
}

#[test]
fn refuses_excessive_work_before_image_data_or_row_allocation() {
    for (w, h) in [
        (u32::MAX, u32::MAX),
        (32_769, 1),
        (1, 131_073),
        (8000, 8001),
    ] {
        let bytes = png_header(w, h);
        assert_eq!(
            preview(&bytes, &Budget::default()),
            Err(MediaError::PngLimit {
                facts: facts(&bytes).unwrap()
            })
        );
    }
    let bytes = png(4, 4);
    assert!(matches!(
        preview(
            &bytes,
            &Budget {
                source_bytes: 32,
                ..small()
            }
        ),
        Err(MediaError::TooManyBytes { .. })
    ));
    assert!(matches!(
        preview(
            &bytes,
            &Budget {
                pixels: 0,
                ..small()
            }
        ),
        Err(MediaError::PngLimit { .. })
    ));
    let mut exif = bytes[..33].to_vec();
    exif.extend(chunk(b"eXIf", &vec![0; 2 << 20]));
    exif.extend_from_slice(&bytes[33..]);
    assert!(matches!(
        preview(&exif, &small()),
        Err(MediaError::PngLimit { .. })
    ));
}

#[test]
fn near_limit_exif_does_not_change_the_preview() {
    let bytes = png(4, 4);
    let expected = preview(&bytes, &small()).unwrap();
    // Both placements can leave the chunk buffer and its EXIF copy live together.
    for at in [33, bytes.len() - 12] {
        let mut file = bytes[..at].to_vec();
        file.extend(chunk(b"eXIf", &vec![0; 900 * 1024]));
        file.extend_from_slice(&bytes[at..]);
        assert_eq!(preview(&file, &small()).unwrap(), expected);
    }
}

#[test]
fn invalid_headers_never_supply_dimensions_for_a_reduction() {
    for width in [8, 32_769] {
        let mut bytes = png_header(width, 8);
        assert_eq!(preview(&bytes[..24], &small()), Err(MediaError::Corrupt));
        bytes[32] ^= 1;
        assert_eq!(preview(&bytes, &small()), Err(MediaError::Corrupt));
    }
}

#[test]
fn no_full_decode_for_interlace_other_formats_or_corrupt_streams() {
    let mut header = png_header(4, 4)[16..29].to_vec();
    header[12] = 1;
    let interlaced = [SIGNATURE, &chunk(b"IHDR", &header)].concat();
    assert!(matches!(
        preview(&interlaced, &small()),
        Err(MediaError::InterlacedPng { .. })
    ));
    assert!(matches!(
        preview(&jpeg(8, 8), &small()),
        Err(MediaError::TooLarge { .. })
    ));
    let mut bytes = png(8, 8);
    let damaged = MediaError::CorruptPng {
        facts: facts(&bytes).unwrap(),
    };
    for cut in [33, bytes.len() / 2, bytes.len() - 1] {
        assert_eq!(preview(&bytes[..cut], &small()), Err(damaged.clone()));
    }
    let crc = bytes.len() - 13;
    bytes[crc] ^= 1;
    assert_eq!(preview(&bytes, &small()), Err(damaged));
}
