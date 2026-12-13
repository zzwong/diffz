use super::*;

fn gif(animated: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, 4, 3, &[0, 0, 0, 10, 20, 30]).unwrap();
        encoder.set_repeat(gif::Repeat::Infinite).unwrap();
        let frame = gif::Frame {
            left: 1,
            top: 1,
            width: 2,
            height: 1,
            transparent: Some(0),
            dispose: gif::DisposalMethod::Previous,
            buffer: vec![1, 0].into(),
            ..Default::default()
        };
        encoder.write_frame(&frame).unwrap();
        if animated {
            encoder
                .write_frame(&gif::Frame {
                    buffer: vec![0, 1].into(),
                    ..frame
                })
                .unwrap();
        }
    }
    bytes
}

fn webp() -> Vec<u8> {
    let mut bytes = Vec::new();
    image_webp::WebPEncoder::new(&mut bytes)
        .encode(&[10, 20, 30, 128], 1, 1, image_webp::ColorType::Rgba8)
        .unwrap();
    bytes
}

fn riff(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut bytes = tag.to_vec();
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    if body.len() % 2 == 1 {
        bytes.push(0);
    }
    bytes
}

fn extended(flags: u8, chunks: &[u8]) -> Vec<u8> {
    let mut body = b"WEBP".to_vec();
    body.extend(riff(b"VP8X", &[flags, 0, 0, 0, 3, 0, 0, 2, 0, 0]));
    body.extend(chunks);
    riff(b"RIFF", &body)
}

fn animation(x: u8, flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut frame = vec![x, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0, flags];
    frame.extend(payload);
    let mut chunks = riff(b"ANIM", &[0, 0, 255, 255, 0, 0]);
    chunks.extend(riff(b"ANMF", &frame));
    frame[0] = 0;
    chunks.extend(riff(b"ANMF", &frame));
    extended(0x12, &chunks)
}

fn corrupt(bytes: &[u8]) {
    assert_eq!(
        decode(bytes, &Budget::default(), &Cancellation::default()),
        Err(MediaError::Corrupt)
    );
}

#[test]
fn a_gif_needs_a_second_image_not_a_version_loop_or_comma() {
    let mut single = gif(false);
    single.pop();
    single.extend(b"!\xfe\x01,\0;");
    assert!(!ok(&single).animated);
    single[..6].copy_from_slice(b"GIF87a");
    assert!(!ok(&single).animated);
    let mut two = gif(true);
    let mut expected = vec![0; 4 * 3 * 4];
    expected[20..24].copy_from_slice(&[10, 20, 30, 255]);
    let first = ok(&two);
    assert_eq!(first.facts.format, ImageFormat::Gif);
    assert_eq!(first.rgba, expected);
    assert!(first.animated);
    // Drop the second image's compressed pixels. Only its descriptor is needed.
    let second = two.iter().rposition(|&b| b == b',').unwrap();
    two.truncate(second + 12);
    assert_eq!(ok(&two), first);
}

#[test]
fn webp_keeps_straight_alpha_and_the_first_canvas_before_disposal() {
    let bytes = webp();
    let single = ok(&bytes);
    assert_eq!(single.facts.format, ImageFormat::WebP);
    assert_eq!(single.rgba, [10, 20, 30, 128]);
    assert!(!single.animated);
    let mut expected = vec![0; 4 * 3 * 4];
    expected[40..44].copy_from_slice(&single.rgba);
    for flags in 0..=3 {
        let decoded = ok(&animation(1, flags, &bytes[12..]));
        assert!(decoded.animated);
        assert_eq!(decoded.rgba, expected);
    }
}

#[test]
fn lossy_webp_can_have_a_separate_alpha_plane() {
    // One opaque pixel, encoded with ImageMagick at quality 85.
    let vp8 = riff(
        b"VP8 ",
        &[
            176, 1, 0, 157, 1, 42, 1, 0, 1, 0, 1, 0, 28, 37, 136, 2, 116, 186, 0, 4, 102, 128, 0,
            254, 245, 39, 95, 245, 94, 32, 204, 246, 191, 255, 1, 186, 248, 182, 95, 0, 0, 0,
        ],
    );
    let still = ok(&riff(b"RIFF", &[b"WEBP".as_slice(), &vp8].concat()));
    assert!(!still.animated);
    assert_eq!(still.rgba[3], 255);
    // Compressed ALPH omits VP8L's five-byte header. Trailing data cannot
    // imply more groups than the encoded entropy image declares.
    let mut alpha = vec![1];
    alpha.extend_from_slice(&webp()[25..]);
    alpha.resize(4096, 0);
    let compressed = [riff(b"ALPH", &alpha), vp8.clone()].concat();
    let frame = ok(&animation(1, 1, &compressed));
    assert_eq!(&frame.rgba[40..43], &still.rgba[..3]);
    assert_eq!(frame.rgba[43], 20);

    let mut payload = riff(b"ALPH", &[0, 91]);
    payload.extend(vp8);
    let animated = ok(&animation(1, 1, &payload));
    assert!(animated.animated);
    assert_eq!(&animated.rgba[40..43], &still.rgba[..3]);
    assert_eq!(animated.rgba[43], 91);
    assert!(animated.rgba[..40].iter().all(|&value| value == 0));
}

#[test]
fn a_large_single_group_webp_does_not_pay_for_possible_meta_codes() {
    let pixels: Vec<u8> = (0..64u32 * 64 * 4)
        .map(|i| i.wrapping_mul(2654435761).rotate_left(i % 32) as u8)
        .collect();
    for predictor in [false, true] {
        let mut bytes = Vec::new();
        let mut encoder = image_webp::WebPEncoder::new(&mut bytes);
        let mut params = image_webp::EncoderParams::default();
        params.use_predictor_transform = predictor;
        encoder.set_params(params);
        encoder
            .encode(&pixels, 64, 64, image_webp::ColorType::Rgba8)
            .unwrap();
        assert!(bytes.len() > 2048);
        assert_eq!(ok(&bytes).rgba, pixels);
    }
}

#[test]
fn webp_accepts_a_second_group_and_rejects_truncated_or_invalid_prefixes() {
    let still = |bits: &[u8]| {
        let body = [&[0x2f, 0, 0, 0, 0][..], bits].concat();
        riff(
            b"RIFF",
            &[b"WEBP".as_slice(), &riff(b"VP8L", &body)].concat(),
        )
    };
    // One cell selects group 1. Its four literal trees return 1, not
    // group 0's black pixel. Each single-symbol tree takes four bits.
    let bits = 4u128 | (0x11119 << 7) | (0x11111 << 27) | (0x19999 << 47);
    assert_eq!(ok(&still(&bits.to_le_bytes())).rgba, [1; 4]);
    corrupt(&still(&bits.to_le_bytes()[..2]));
    corrupt(&still(&[2])); // zero cache bits
    corrupt(&still(&[0b101101])); // duplicate subtract green
    let mut invalid = vec![4];
    invalid.resize(2048, 0);
    corrupt(&still(&invalid));
}

#[test]
fn webp_workspace_is_checked_before_decoding_pixels() {
    let refused = |bytes: &[u8]| {
        let facts = facts(bytes).unwrap();
        assert_eq!(
            decode(bytes, &Budget::default(), &Cancellation::default()),
            Err(MediaError::WebPWorkspace { facts })
        );
    };
    // One pixel does not bound the number of Huffman groups. The same lossless
    // stream can be used for alpha, without the five-byte VP8L header.
    // No transforms or cache, a one-cell entropy image, five single-symbol
    // trees. Red and green are both 255, declaring 65536 groups.
    let mut lossless = vec![0x2f, 0, 0, 0, 0];
    let bits = 4u64 | (0x7fd << 7) | (0x7fd << 18) | (0x111 << 29);
    lossless.extend(bits.to_le_bytes());
    refused(&animation(1, 0, &riff(b"VP8L", &lossless)));
    let mut alpha = vec![1];
    alpha.extend(&lossless[5..]);
    let mut payload = riff(b"ALPH", &alpha);
    payload.extend(riff(b"VP8 ", &[16, 0, 0, 157, 1, 42, 1, 0, 1, 0]));
    refused(&animation(1, 0, &payload));

    // An RGB frame within both dimension limits can still exceed the budget
    // during partition decoding, even without a separate output canvas.
    let mut vp8 = vec![16, 0, 0, 157, 1, 42, 160, 15, 160, 15];
    vp8.resize(12 * 1024 * 1024, 0);
    refused(&riff(
        b"RIFF",
        &[b"WEBP".as_slice(), &riff(b"VP8 ", &vp8)].concat(),
    ));
}

#[test]
fn bad_rectangles_and_disagreeing_bitstreams_are_refused() {
    let mut bytes = gif(false);
    let image = bytes.iter().position(|&b| b == b',').unwrap();
    bytes[image + 1] = 3;
    corrupt(&bytes);
    bytes[image + 1] = 0;
    bytes[image + 5] = 0;
    corrupt(&bytes);
    let lossless = &webp()[12..];
    corrupt(&animation(2, 0, lossless));
    corrupt(&extended(0x10, lossless)); // 1 by 1 on a static 4 by 3 canvas
    corrupt(&extended(0x12, lossless)); // no animation header
    let huge = riff(b"VP8 ", &[0x10, 0, 0, 0x9d, 1, 0x2a, 255, 63, 255, 63]);
    corrupt(&extended(0, &huge));
    let mut alpha = riff(b"ALPH", &[0, 255]);
    alpha.extend(huge);
    corrupt(&animation(1, 0, &alpha));
    let mut wrong = lossless.to_vec();
    wrong[9] = 5;
    corrupt(&animation(1, 0, &wrong));
}

#[test]
fn signatures_lengths_and_truncated_frames_fail_closed() {
    assert_eq!(sniff(b"GIF88a"), None);
    assert_eq!(sniff(b"RIFF\0\0\0\0WAVE"), None);
    assert_eq!(sniff(b"FOUR\0\0\0\0WEBP"), None);
    corrupt(b"GIF89a\0\0\x01\0");
    corrupt(b"RIFF\0\0\0\0WEBP");
    for bytes in [gif(false), webp(), animation(1, 0, &webp()[12..])] {
        for end in 0..bytes.len() {
            assert!(
                decode(&bytes[..end], &Budget::default(), &Cancellation::default()).is_err(),
                "accepted {end}"
            );
        }
    }
    let mut bad = webp();
    bad[20] = 0;
    corrupt(&bad);
    bad[12..16].copy_from_slice(b"VP8 ");
    corrupt(&bad);
    bad[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    corrupt(&bad);
}

#[test]
fn oversized_canvases_stop_at_the_header() {
    for (width, height) in [(8193u16, 10u16), (10, 8193), (4001, 4000)] {
        let mut gif = b"GIF89a".to_vec();
        gif.extend(width.to_le_bytes());
        gif.extend(height.to_le_bytes());
        let mut webp = extended(2, &[]);
        webp[24..26].copy_from_slice(&(width - 1).to_le_bytes());
        webp[27..29].copy_from_slice(&(height - 1).to_le_bytes());
        for header in [gif, webp] {
            let mut reader = FailsPast {
                served: Cursor::new(header.clone()),
                reads_past: false,
            };
            let facts = facts_from(&mut reader).unwrap();
            assert!(!reader.reads_past);
            assert_eq!(
                (facts.width, facts.height),
                (u32::from(width), u32::from(height))
            );
            assert_eq!(
                decode(&header, &Budget::default(), &Cancellation::default()),
                Err(MediaError::TooLarge { facts })
            );
        }
    }
}

#[test]
fn stills_obey_source_side_pixel_and_cancellation_limits() {
    for bytes in [gif(true), animation(1, 0, &webp()[12..])] {
        let facts = facts(&bytes).unwrap();
        assert_eq!((facts.width, facts.height), (4, 3));
        let cancel = Cancellation::default();
        for budget in [
            Budget {
                side: 3,
                ..Budget::default()
            },
            Budget {
                pixels: 11,
                ..Budget::default()
            },
        ] {
            assert_eq!(
                decode(&bytes, &budget, &cancel),
                Err(MediaError::TooLarge { facts })
            );
        }
        let budget = Budget {
            source_bytes: bytes.len() as u64 - 1,
            ..Budget::default()
        };
        assert!(matches!(
            decode(&bytes, &budget, &cancel),
            Err(MediaError::TooManyBytes { .. })
        ));
        cancel.cancel();
        assert_eq!(
            decode(&bytes, &Budget::default(), &cancel),
            Err(MediaError::Cancelled)
        );
    }
}
