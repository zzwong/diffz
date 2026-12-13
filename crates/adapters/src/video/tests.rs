use super::mp4::inspect;
use diffz_core::media::video::{Failure::*, INPUT_LIMIT};

#[test]
fn discovery_skips_denied_files_in_either_path_order() {
    use std::{env::join_paths, fs, os::unix::fs::PermissionsExt};

    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good");
    let denied = dir.path().join("denied");
    for (bin, mode) in [(&good, 0o700), (&denied, 0o601)] {
        fs::create_dir(bin).unwrap();
        let tool = bin.join("ffmpeg");
        fs::write(&tool, "exit 44\n").unwrap();
        fs::set_permissions(tool, fs::Permissions::from_mode(mode)).unwrap();
    }
    // Root can execute mode 0601. Still exercise the search with a denied file.
    let tool = denied.join("ffmpeg");
    if std::process::Command::new("test")
        .arg("-x")
        .arg(&tool)
        .status()
        .unwrap()
        .success()
    {
        fs::set_permissions(tool, fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(super::ffmpeg_in(denied.as_os_str()), None);
    for dirs in [[&denied, &good], [&good, &denied]] {
        assert_eq!(
            super::ffmpeg_in(&join_paths(dirs).unwrap()),
            Some(good.canonicalize().unwrap().join("ffmpeg"))
        );
    }
}

fn words(data: &[u32]) -> Vec<u8> {
    data.iter().flat_map(|n| n.to_be_bytes()).collect()
}
fn atom(tag: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [
        ((body.len() + 8) as u32).to_be_bytes().as_slice(),
        tag,
        body,
    ]
    .concat()
}
fn put(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
}
pub(super) fn find(bytes: &[u8], tag: &[u8; 4]) -> usize {
    bytes.windows(4).position(|w| w == tag).unwrap() + 4
}

// Two contiguous chunks, separate clocks and a right/bottom cropped SPS. Slice
// prefixes exercise admission; the fake tool supplies pixels, not these headers.
pub(super) fn clip() -> Vec<u8> {
    clip_with_aspect(None)
}

fn clip_with_aspect(aspect: Option<[u32; 2]>) -> Vec<u8> {
    let mut movie = vec![0; 100];
    let mut track = vec![0; 84];
    for (h, at) in [(&mut movie, 36), (&mut track, 40)] {
        h[at + 1] = 1;
        h[at + 17] = 1;
        h[at + 32] = 64;
    }
    put(&mut movie, 12, 1000);
    put(&mut movie, 16, 200);
    put(&mut movie, 20, 65536);
    put(&mut track, 0, 3);
    put(&mut track, 12, 1);
    put(&mut track, 20, 200);
    put(&mut track, 76, 320 << 16);
    put(&mut track, 80, 180 << 16);
    let mut entry = vec![0; 78];
    entry[7] = 1;
    put(&mut entry, 24, 320 << 16 | 180);
    entry[41] = 1;
    put(&mut entry, 74, 0x0018ffff);
    let avcc = [
        1, 66, 192, 11, 255, 225, 0, 25, 103, 66, 192, 11, 217, 1, 65, 159, 159, 1, 16, 0, 0, 3, 0,
        16, 0, 0, 3, 1, 64, 241, 66, 164, 128, 1, 0, 5, 104, 203, 131, 203, 32,
    ];
    entry.extend(atom(b"avcC", &avcc));
    if let Some(ratio) = aspect {
        entry.extend(atom(b"pasp", &words(&ratio)));
    }
    let stbl = atom(
        b"stbl",
        &[
            atom(b"stsd", &[words(&[0, 1]), atom(b"avc1", &entry)].concat()),
            atom(b"stts", &words(&[0, 2, 1, 400, 1, 1600])),
            atom(b"stsc", &words(&[0, 1, 1, 1, 1])),
            atom(b"stsz", &words(&[0, 8, 2])),
            atom(b"stss", &words(&[0, 1, 1])),
            atom(b"stco", &words(&[0, 2, 0, 0])),
        ]
        .concat(),
    );
    let dinf = atom(
        b"dinf",
        &atom(
            b"dref",
            &[words(&[0, 1]), atom(b"url ", &words(&[1]))].concat(),
        ),
    );
    let minf = atom(
        b"minf",
        &[atom(b"vmhd", &words(&[1, 0, 0])), dinf, stbl].concat(),
    );
    let media = atom(
        b"mdia",
        &[
            atom(b"mdhd", &words(&[0, 0, 0, 10000, 2000, 0])),
            atom(
                b"hdlr",
                &words(&[0, 0, u32::from_be_bytes(*b"vide"), 0, 0, 0]),
            ),
            minf,
        ]
        .concat(),
    );
    let trak = atom(b"trak", &[atom(b"tkhd", &track), media].concat());
    let mut bytes = [
        atom(b"ftyp", b"mp42\0\0\0\0"),
        atom(b"moov", &[atom(b"mvhd", &movie), trak].concat()),
        atom(b"mdat", &words(&[4, 0x65888437, 4, 0x419a386f])),
    ]
    .concat();
    let pos = find(&bytes, b"stco") + 8;
    let data = find(&bytes, b"mdat") as u32;
    put(&mut bytes, pos, data);
    put(&mut bytes, pos + 4, data + 8);
    bytes
}

#[test]
fn pixel_aspect_and_track_scaling_are_display_choices() {
    let square = clip_with_aspect(Some([1, 1]));
    assert_eq!(inspect(&square).unwrap().unwrap().as_ref(), [0, 40, 200]);
    let width = find(&square, b"tkhd") + 76;
    for (ratio, display) in [
        ([2, 1], 640 << 16),
        ([4, 3], ((320 << 16) * 4 + 1) / 3),
        ([3, 4], 240 << 16),
        ([4, 3], 320 << 16),
        ([1, 1], 640 << 16),
    ] {
        let mut b = clip_with_aspect(Some(ratio));
        put(&mut b, width, display);
        assert_eq!(inspect(&b), Err(Unsupported), "{ratio:?} at {display}");
    }
    let mut b = square;
    put(&mut b, width + 4, 240 << 16);
    assert_eq!(inspect(&b), Err(Unsupported));
}

#[test]
fn alternate_presentation_and_table_layouts_are_unsupported() {
    let bytes = clip();
    for (tag, offset, value) in [
        (b"tkhd", 40, 0),
        (b"mvhd", 36, 0),
        (b"avc1", 74, 0x0020ffff),
    ] {
        let mut b = bytes.clone();
        put(&mut b, find(&bytes, tag) + offset, value);
        assert_eq!(inspect(&b), Err(Unsupported), "{tag:?}");
    }
    for (from, to) in [(b"stss", b"ctts"), (b"stco", b"co64"), (b"stsz", b"stz2")] {
        let mut b = bytes.clone();
        let at = find(&bytes, from) - 4;
        b[at..at + 4].copy_from_slice(to);
        // Do not compare presentation clocks using an unsupported layout.
        put(&mut b, find(&bytes, b"tkhd") + 20, 240);
        assert_eq!(inspect(&b), Err(Unsupported));
    }
}

#[test]
fn unsupported_avc_features_are_not_truncated_payloads() {
    use super::avc::Codec;
    let bytes = clip();
    let at = find(&bytes, b"avcC");
    let mut config = bytes[at..find(&bytes, b"stts") - 8].to_vec();
    let mut codec = Codec::new(&config, 320, 180).unwrap();
    // An optional picture parameter extension after the baseline fields.
    *config.last_mut().unwrap() = 0x0c;
    assert_eq!(Codec::new(&config, 320, 180).err(), Some(Unsupported));
    let data = find(&bytes, b"mdat");
    let idr = &bytes[data..data + 8];
    assert_eq!(codec.sample(idr, false), Err(Unsupported));
    let escaped = words(&[7, 0x65888437]);
    let padded = [escaped.as_slice(), &[0, 0, 3]].concat();
    assert_eq!(codec.sample(&padded, true), Err(Unsupported));
    codec.sample(idr, true).unwrap();
    assert_eq!(
        codec.sample(&words(&[4, 0x419a541b]), false),
        Err(Unsupported)
    );

    // Two unregistered user data messages, each with a 16-byte identifier.
    let message = [&[5, 16][..], &[1; 16]].concat();
    let sei = [&[6][..], &message, &message, &[0x80]].concat();
    let mut sample = words(&[sei.len() as u32]);
    sample.extend(sei);
    sample.extend(idr);
    assert_eq!(codec.sample(&sample, true), Err(Unsupported));
    put(&mut sample, 0, u32::MAX);
    assert_eq!(codec.sample(&sample, true), Err(Corrupt));
}

#[test]
fn extended_boxes_and_media_padding_are_not_truncation() {
    let bytes = clip();
    let data = find(&bytes, b"mdat");
    let offsets = find(&bytes, b"stco") + 8;
    let mut b = bytes.clone();
    put(&mut b, data - 8, 0);
    assert_eq!(inspect(&b), Err(Unsupported));
    for gap in [0, 8, 16] {
        let mut b = bytes.clone();
        b.splice(data + gap..data + gap, [0; 8]);
        put(&mut b, data - 8, 32);
        for i in 0..2 {
            if i * 8 >= gap {
                put(&mut b, offsets + i * 4, (data + i * 8 + 8) as u32);
            }
        }
        assert_eq!(inspect(&b), Err(Unsupported));
        if gap == 0 {
            put(&mut b, data - 8, 1);
            put(&mut b, data + 4, 32);
            assert_eq!(inspect(&b), Err(Unsupported));
        }
    }
    for (at, value) in [(data - 8, 7), (data - 8, 25), (offsets, 0), (data, 9)] {
        let mut b = bytes.clone();
        put(&mut b, at, value);
        assert_eq!(inspect(&b), Err(Corrupt));
    }
}

#[test]
fn adjacent_movie_ticks_allow_only_a_still_even_with_whole_millisecond_samples() {
    let mut bytes = clip();
    let movie = find(&bytes, b"mvhd");
    let track = find(&bytes, b"tkhd");
    // At 25 Hz the end is exactly five ticks. At 24 Hz it falls at 4.8.
    put(&mut bytes, movie + 12, 25);
    put(&mut bytes, movie + 16, 5);
    put(&mut bytes, track + 20, 5);
    assert_eq!(inspect(&bytes).unwrap().unwrap().as_ref(), [0, 40, 200]);
    for at in [movie + 16, track + 20] {
        for ticks in [4, 6] {
            let mut b = bytes.clone();
            put(&mut b, at, ticks);
            assert_eq!(inspect(&b), Err(Corrupt));
        }
    }
    put(&mut bytes, movie + 12, 24);
    for ticks in [4, 5] {
        put(&mut bytes, movie + 16, ticks);
        put(&mut bytes, track + 20, ticks);
        assert_eq!(inspect(&bytes), Ok(None));
    }
    for (tag, offset, value) in [
        (b"mvhd", 16, 3),
        (b"tkhd", 20, 6),
        (b"mdhd", 16, 1999),
        (b"mdat", 8, u32::MAX),
    ] {
        let mut b = bytes.clone();
        put(&mut b, find(&bytes, tag) + offset, value);
        assert_eq!(inspect(&b), Err(Corrupt), "{tag:?}");
    }
}

#[test]
fn duration_requires_every_clock_and_every_sample() {
    let bytes = clip();
    assert_eq!(inspect(&bytes).unwrap().unwrap().as_ref(), [0, 40, 200]);
    for (tag, field) in [(b"mvhd", 16), (b"tkhd", 20), (b"mdhd", 16)] {
        let at = find(&bytes, tag) + field;
        for sentinel in [0, u32::MAX] {
            let mut b = bytes.clone();
            put(&mut b, at, sentinel);
            assert_eq!(inspect(&b), Ok(None));
        }
        let mut b = bytes.clone();
        put(&mut b, at, 201);
        assert_eq!(inspect(&b), Err(Corrupt));
    }
    let mut b = bytes.clone();
    put(&mut b, find(&bytes, b"stts") + 8, 2);
    assert_eq!(inspect(&b), Err(Corrupt));
}

#[test]
fn fractional_samples_allow_only_a_still_and_require_complete_validation() {
    let mut bytes = clip();
    let table = find(&bytes, b"stts");
    // At 10,000 ticks per second, 40.1 ms and 159.9 ms still match all three clocks.
    put(&mut bytes, table + 12, 401);
    put(&mut bytes, table + 20, 1599);
    assert_eq!(inspect(&bytes), Ok(None));
    for (tag, offset, value, error) in [
        (b"stts", 16, 0, Corrupt),
        (b"stts", 16, 2, Corrupt),
        (b"stts", 20, 0, Limit),
        (b"stts", 20, 199, Limit),
        (b"stts", 20, 10001, Limit),
        (b"stts", 20, u32::MAX, Limit),
        (b"mdhd", 16, 1999, Corrupt),
        (b"tkhd", 20, 201, Corrupt),
        (b"mvhd", 16, 199, Corrupt),
        (b"mdat", 8, u32::MAX, Corrupt),
    ] {
        let mut b = bytes.clone();
        put(&mut b, find(&bytes, tag) + offset, value);
        assert_eq!(inspect(&b), Err(error), "{tag:?} {offset} {value}");
    }
}

#[test]
fn posters_compare_rational_clocks_without_rounding() {
    let bytes = clip();
    for rate in [30, 60, 61] {
        let mut b = bytes.clone();
        for (tag, offset, value) in [
            (b"stts", 12, 1),
            (b"stts", 20, 1),
            (b"mvhd", 12, rate * 2),
            (b"mvhd", 16, 4),
            (b"tkhd", 20, 4),
            (b"mdhd", 12, rate),
            (b"mdhd", 16, 2),
        ] {
            put(&mut b, find(&bytes, tag) + offset, value);
        }
        assert_eq!(inspect(&b), if rate == 61 { Err(Limit) } else { Ok(None) });
    }
    // Fifteen seconds plus one media tick, even with no header durations.
    let mut b = bytes.clone();
    for (tag, offset, value) in [
        (b"stsz", 8, 16),
        (b"stts", 8, 15),
        (b"stts", 12, 9900),
        (b"stts", 20, 1501),
        (b"mvhd", 16, 0),
        (b"tkhd", 20, 0),
        (b"mdhd", 16, 0),
    ] {
        put(&mut b, find(&bytes, tag) + offset, value);
    }
    assert_eq!(inspect(&b), Err(Limit));
}

#[test]
fn sample_counts_and_duration_limits_are_distinct_from_precision() {
    let bytes = clip();
    let table = find(&bytes, b"stts");
    for (offset, value, error) in [
        (8, 0, Corrupt),
        (16, 2, Corrupt),
        (12, 0, Limit),
        (12, 190, Limit),
        (20, 10010, Limit),
    ] {
        let mut b = bytes.clone();
        put(&mut b, table + offset, value);
        assert_eq!(inspect(&b), Err(error));
    }
}

#[test]
fn malformed_or_ambiguous_tables_and_pictures_fail_closed() {
    let bytes = clip();
    for end in 0..bytes.len() {
        assert!(inspect(&bytes[..end]).is_err());
    }
    for (tag, offset, value) in [
        (b"ftyp", 0, *b"qt  "),
        (b"mvhd", 36, [0; 4]),
        (b"tkhd", 40, [0; 4]),
        (b"mdhd", 0, 1u32.to_be_bytes()),
        (b"mdhd", 12, [0; 4]),
        (b"hdlr", 8, *b"soun"),
        (b"url ", 0, [0; 4]),
        (b"dref", 4, 2u32.to_be_bytes()),
        (b"avc1", 4, 2u32.to_be_bytes()),
        (b"stts", 4, u32::MAX.to_be_bytes()),
        (b"stsz", 8, 301u32.to_be_bytes()),
        (b"stsc", 16, 2u32.to_be_bytes()),
        (b"stco", 12, [0; 4]),
        (b"stss", 8, 2u32.to_be_bytes()),
        (b"avcC", 4, [255, 226, 0, 25]),
        (b"avcC", 12, [217, 2, 65, 159]),
        (b"mdat", 0, u32::MAX.to_be_bytes()),
        (b"mdat", 4, [0x67, 1, 2, 3]),
        (b"mdat", 12, [0x41, 0x9a, 0x54, 0x1b]),
    ] {
        let mut b = bytes.clone();
        let at = find(&b, tag) + offset;
        b[at..at + 4].copy_from_slice(&value);
        assert!(
            inspect(&b).is_err(),
            "{} +{offset}",
            String::from_utf8_lossy(tag)
        );
    }
    for tag in [b"ctts", b"edts", b"mvex", b"trak", b"moof", b"meta"] {
        let at = find(&bytes, b"moov") - 8;
        let mut b = bytes.clone();
        let len = u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
        put(&mut b, at, len + 8);
        b.splice(at + 8..at + 8, atom(tag, &[]));
        assert_eq!(inspect(&b), Err(Unsupported));
    }
    let at = find(&bytes, b"mdat") - 8;
    let tail = [&bytes[..16], &bytes[at..], &bytes[16..at]].concat();
    assert_eq!(inspect(&tail), Err(Unsupported));
    assert_eq!(inspect(&vec![0; INPUT_LIMIT + 1]), Err(Limit));
}

#[test]
fn dimensions_and_totals_are_checked_even_when_headers_agree() {
    let bytes = clip();
    for (width, error) in [(640, Unsupported), (1920, Limit)] {
        let mut b = bytes.clone();
        put(&mut b, find(&bytes, b"tkhd") + 76, width << 16);
        put(&mut b, find(&bytes, b"avc1") + 24, width << 16 | 180);
        assert_eq!(inspect(&b), Err(error));
    }
    let mut b = bytes.clone();
    put(&mut b, find(&bytes, b"stsz") + 8, 16);
    let stts = find(&bytes, b"stts");
    for (offset, value) in [(8, 15), (12, 10000), (20, 10000)] {
        put(&mut b, stts + offset, value);
    }
    assert_eq!(inspect(&b), Err(Limit));
}
