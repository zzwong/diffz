use diffz_core::{
    media::{
        MediaError,
        animation::{Animation, Refusal},
    },
    provider::Cancellation,
};
use gif::{DisposalMethod::*, Encoder, Frame};

fn clip(w: u16, h: u16, count: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = Encoder::new(&mut bytes, w, h, &[0, 0, 0, 10, 20, 30]).unwrap();
        for i in 0..count {
            encoder
                .write_frame(&Frame {
                    width: 1,
                    height: 1,
                    left: (i % usize::from(w)) as u16,
                    dispose: Keep,
                    buffer: vec![1].into(),
                    ..Default::default()
                })
                .unwrap();
        }
    }
    bytes
}

fn open(bytes: Vec<u8>) -> Animation {
    Animation::new(bytes, Cancellation::default()).unwrap()
}

#[test]
fn transparent_indices_keep_pixels_and_disposal_only_affects_the_next_canvas() {
    let mut bytes = Vec::new();
    {
        let mut encoder =
            Encoder::new(&mut bytes, 2, 1, &[0, 0, 0, 10, 20, 30, 40, 50, 60]).unwrap();
        for (dispose, pixels) in [
            (Keep, [1, 0]),
            (Previous, [2, 1]),
            (Background, [0, 2]),
            (Any, [0, 0]),
        ] {
            encoder
                .write_frame(&Frame {
                    width: 2,
                    height: 1,
                    transparent: Some(0),
                    dispose,
                    buffer: pixels.to_vec().into(),
                    ..Default::default()
                })
                .unwrap();
        }
    }
    let mut stream = open(bytes);
    let a = [10, 20, 30, 255];
    let b = [40, 50, 60, 255];
    let clear = [0; 4];
    for (i, expected) in [[a, clear], [b, a], [a, b], [clear, clear]]
        .into_iter()
        .enumerate()
    {
        let frame = stream.next().unwrap().unwrap();
        assert_eq!(frame.image.rgba, expected.concat());
        assert_eq!(frame.last, i == 3);
        assert_eq!(frame.delay.as_millis(), 40);
    }
    assert!(stream.next().is_none());
}

#[test]
fn cancellation_and_invalid_later_frames_are_terminal() {
    let cancel = Cancellation::default();
    let mut stream = Animation::new(clip(2, 1, 3), cancel.clone()).unwrap();
    stream.next().unwrap().unwrap();
    cancel.cancel();
    assert!(matches!(
        stream.next(),
        Some(Err(Refusal::Image(MediaError::Cancelled)))
    ));
    assert!(stream.next().is_none());
    for oversized in [false, true] {
        let mut bytes = clip(2, 1, 2);
        let pos = bytes.iter().rposition(|&b| b == b',').unwrap();
        if oversized {
            bytes[pos + 5..pos + 7].copy_from_slice(&u16::MAX.to_le_bytes());
        } else {
            bytes.truncate(pos + 12);
        }
        let mut stream = open(bytes);
        assert!(matches!(
            stream.find(Result::is_err),
            Some(Err(Refusal::Image(MediaError::Corrupt)))
        ));
        assert!(stream.next().is_none());
    }
}

#[test]
fn source_canvas_metadata_and_total_work_are_limited_even_for_tiny_deltas() {
    let start = |bytes| Animation::new(bytes, Cancellation::default());
    assert!(matches!(
        start(vec![0; (16 << 20) + 1]),
        Err(Refusal::Image(MediaError::TooManyBytes { .. }))
    ));
    assert!(matches!(start(clip(8193, 1, 2)), Err(Refusal::Canvas)));
    assert!(matches!(start(clip(2101, 1000, 2)), Err(Refusal::Canvas)));
    let mut meta = clip(1, 1, 2);
    let mut extension = b"!\xff\x0bICCRGBG1012".to_vec();
    extension.extend(vec![255; 256 * 4200]);
    extension.push(0);
    meta.splice(19..19, extension);
    assert!(matches!(start(meta), Err(Refusal::Metadata)));
    assert!(matches!(
        start(b"RIFF\x16\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\0\0\0\0\0\0".to_vec()),
        Err(Refusal::Format)
    ));
    for (w, h, allowed) in [(1, 1, 300), (2100, 1000, 119)] {
        let mut stream = open(clip(w, h, allowed + 1));
        for _ in 0..allowed {
            stream.next().unwrap().unwrap();
        }
        assert!(matches!(stream.next(), Some(Err(Refusal::Work))));
        assert!(stream.next().is_none());
    }
}

#[test]
fn three_passes_of_225_frames_hold_only_one_output_between_pulls() {
    let source = clip(1280, 720, 225);
    for pass in 1..=3 {
        let mut displayed = None;
        let mut retired = 0;
        for frame in open(source.clone()) {
            let frame = frame.unwrap();
            assert_eq!(frame.last, frame.number == 225);
            assert_eq!(frame.image.rgba.len(), 1280 * 720 * 4);
            if displayed.replace(frame).is_some() {
                retired += 1;
            }
        }
        assert_eq!(retired, 224);
        eprintln!(
            "pass={pass} displayed={} retained=1 retired={retired}",
            displayed.unwrap().number
        );
    }
}
