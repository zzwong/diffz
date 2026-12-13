use super::{Ffmpeg, Movie};
use crate::{fake_cli::write_executable, video::tests::clip};
use diffz_core::{
    media::video::{
        Clip, Decoder, FRAME_BYTES,
        Failure::{self, *},
        INPUT_LIMIT, Playback,
    },
    provider::Cancellation,
};
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

struct Fake {
    _dir: tempfile::TempDir,
    path: PathBuf,
}
impl Fake {
    fn new(code: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ffmpeg");
        let python = crate::process::resolve_program("python3").unwrap();
        write_executable(
            &path,
            &format!(
                r#"#!{} -I
import os, resource, sys, time
assert not open('/proc/self/environ','rb').read()
assert os.getcwd()=='/' and os.getpgrp()==os.getpid()
for key, n in [(resource.RLIMIT_AS,768<<20),(resource.RLIMIT_CPU,6),(resource.RLIMIT_FSIZE,0),(resource.RLIMIT_CORE,0)]:
    assert resource.getrlimit(key)==(n,n)
a=sys.argv[1:]
assert a[-1]=='pipe:1' and a[a.index('-i')+1]=='pipe:0'
assert a.count('-protocol_whitelist')==2 and a.count('pipe')==2
for flag,value in [('-format_whitelist','mov'),('-codec_whitelist','h264'),('-c:v','h264'),('-enable_drefs','0'),('-use_absolute_path','0'),('-map','0:V:0'),('-max_streams','1'),('-max_pixels','1048576'),('-max_alloc','33554432'),('-filter_buffered_frames','4'),('-fps_mode','passthrough')]:
    assert a[a.index(flag)+1]==value
assert '-report' not in a and '-ss' not in a and '-nostdin' in a
frame=b'Z'*{FRAME_BYTES}
{code}
"#,
                python.display()
            ),
        );
        Self { _dir: dir, path }
    }
    fn owner(&self, frames: u32) -> Box<dyn Playback> {
        Arc::new(Movie {
            program: self.path.clone(),
            bytes: vec![0; INPUT_LIMIT],
            times: (0..=frames).map(|i| i * 100).collect(),
        })
        .open()
    }
}

fn reaped() {
    assert!(
        fs::read_to_string("/proc/thread-self/children")
            .unwrap()
            .trim()
            .is_empty()
    );
}

#[test]
fn rejects_before_spawn_and_handles_disappearing_tool() {
    let tool = Fake::new("sys.exit(42)");
    let decoder = Ffmpeg(tool.path.clone());
    let cancel = Cancellation::default();
    assert_eq!(
        decoder.poster(clip(), &cancel).err(),
        Some(Failure::Decoder)
    );
    fs::remove_file(&tool.path).unwrap();
    assert_eq!(decoder.poster(clip(), &cancel).err(), Some(Unavailable));
    assert_eq!(
        decoder
            .poster(b"https://example.invalid/example.mp4".to_vec(), &cancel)
            .err(),
        Some(Unsupported)
    );
    let mut bytes = Vec::with_capacity(INPUT_LIMIT + 1);
    bytes.extend(clip());
    assert_eq!(decoder.poster(bytes, &cancel).err(), Some(Limit));
    cancel.cancel();
    assert_eq!(decoder.poster(clip(), &cancel).err(), Some(Cancelled));
    reaped();
}

#[test]
fn unrecognized_executable_never_falls_back_to_a_shell() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ffmpeg");
    write_executable(&path, ": > \"$0.ran\"\nexit 44\n");
    let result = Ffmpeg(path).poster(clip(), &Cancellation::default());
    reaped();
    assert!(!dir.path().join("ffmpeg.ran").exists());
    assert_eq!(result.err(), Some(Unavailable));
}

#[test]
fn missing_h264_decoder_fails_without_a_poster() {
    let tool = Fake::new("sys.stderr.write('Unknown decoder: h264\\n')\nsys.exit(234)");
    let result = Ffmpeg(tool.path).poster(clip(), &Cancellation::default());
    assert_eq!(result.err(), Some(Failure::Decoder));
    reaped();
}

#[test]
fn only_a_clean_poster_may_close_input_early() {
    let tool = Fake::new("os.close(0)\nos.write(1,frame)");
    let pixels = crate::video::process::decode(
        &tool.path,
        &vec![0; INPUT_LIMIT],
        super::Output::Poster(&Cancellation::default()),
    )
    .unwrap();
    assert_eq!(pixels.len(), FRAME_BYTES);
    let mut owner = tool.owner(1);
    let mut reader = owner.prepare(0).unwrap();
    assert_eq!(owner.run(), Err(Failure::Decoder));
    assert!(reader.receive(Duration::ZERO).is_err());
    reaped();
}

#[test]
fn malformed_outputs_do_not_publish_the_last_picture() {
    for (code, error) in [
        ("os.write(1,frame[:5])", Failure::Decoder),
        ("os.write(1,frame+b'!')", Limit),
        ("os.write(1,frame)\nsys.exit(1)", Failure::Decoder),
        (
            "os.write(2,b'private diagnostic')\nos.write(1,frame)",
            Failure::Decoder,
        ),
        ("os.write(2,b'x'*32769)\ntime.sleep(10)", Limit),
    ] {
        let tool = Fake::new(&format!("sys.stdin.buffer.read()\n{code}"));
        let mut owner = tool.owner(1);
        let mut reader = owner.prepare(0).unwrap();
        assert_eq!(owner.run(), Err(error));
        assert!(reader.receive(Duration::ZERO).is_err());
        reaped();
    }
}

#[test]
fn blocked_input_and_stalled_output_are_reaped() {
    for code in ["time.sleep(10)", "sys.stdin.buffer.read()\ntime.sleep(10)"] {
        let tool = Fake::new(code);
        let mut owner = tool.owner(1);
        let _reader = owner.prepare(0).unwrap();
        let start = Instant::now();
        assert_eq!(owner.run(), Err(Timeout));
        assert!(start.elapsed() < Duration::from_secs(6));
        reaped();
    }
}

#[test]
fn cancellation_interrupts_blocked_poster() {
    let tool = Fake::new("time.sleep(10)");
    let cancel = Cancellation::default();
    thread::scope(|scope| {
        let task = fs::canonicalize("/proc/thread-self").unwrap();
        let notify = &cancel;
        scope.spawn(move || {
            let start = Instant::now();
            while fs::read_to_string(task.join("children"))
                .unwrap()
                .trim()
                .is_empty()
            {
                assert!(start.elapsed() < Duration::from_secs(2));
                thread::sleep(Duration::from_millis(5));
            }
            notify.cancel();
        });
        assert_eq!(
            Ffmpeg(tool.path).poster(clip(), &cancel).err(),
            Some(Cancelled)
        );
    });
    reaped();
}

#[test]
fn one_credit_per_frame_and_serial_per_seek_even_on_return() {
    let tool = Fake::new(
        "os.write(1,frame)\nsys.stdin.buffer.read()\nif 'trim=start_frame=0,' in a[a.index('-vf')+1]: os.write(1,frame)",
    );
    let mut owner = tool.owner(2);
    assert_eq!(owner.run(), Err(InvalidRequest));
    assert_eq!(owner.prepare(2).err(), Some(InvalidRequest));
    for serial in 1..=16 {
        let index = usize::from(serial == 2);
        let mut reader = owner.prepare(index).unwrap();
        assert_eq!(owner.prepare(0).err(), Some(InvalidRequest));
        assert_eq!(reader.advance(), Err(InvalidRequest));
        if serial > 3 {
            drop(reader);
            assert_eq!(owner.run(), Err(Cancelled));
            continue;
        }
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let r = owner.run();
                reaped();
                r
            });
            let frame = reader.receive(Duration::from_secs(3)).unwrap().unwrap();
            assert_eq!(
                (frame.index, frame.serial, frame.start_ms, frame.delay_ms),
                (index, serial, index as u32 * 100, 100)
            );
            drop(frame);
            if index == 0 {
                assert!(reader.receive(Duration::from_millis(50)).unwrap().is_none());
                if serial == 1 {
                    drop(reader);
                    assert_eq!(worker.join().unwrap(), Err(Cancelled));
                    return;
                }
                reader.advance().unwrap();
                assert_eq!(reader.advance(), Err(InvalidRequest));
                assert_eq!(
                    reader
                        .receive(Duration::from_secs(3))
                        .unwrap()
                        .unwrap()
                        .index,
                    1
                );
            }
            worker.join().unwrap().unwrap();
        });
    }
    assert_eq!(owner.prepare(0).err(), Some(Limit));
}

#[test]
fn early_eof_after_a_complete_picture_is_not_the_end_of_a_pass() {
    let tool = Fake::new("sys.stdin.buffer.read()\nos.write(1, frame)");
    let mut owner = tool.owner(2);
    let mut reader = owner.prepare(0).unwrap();
    thread::scope(|scope| {
        let worker = scope.spawn(|| {
            let result = owner.run();
            reaped();
            result
        });
        assert_eq!(
            reader
                .receive(Duration::from_secs(3))
                .unwrap()
                .unwrap()
                .index,
            0
        );
        reader.advance().unwrap();
        assert_eq!(worker.join().unwrap(), Err(Failure::Decoder));
    });
}

#[test]
fn stalled_consumer_cannot_park_a_worker() {
    let tool = Fake::new("os.write(1,frame*2)\ntime.sleep(10)");
    let mut owner = tool.owner(2);
    let mut reader = owner.prepare(0).unwrap();
    assert_eq!(owner.run(), Err(Timeout));
    assert_eq!(reader.receive(Duration::ZERO).unwrap().unwrap().index, 0);
    assert!(reader.advance().is_err());
    reaped();
}
