use super::{Ffmpeg, Movie, Opening};
use crate::{
    fake_cli::write_executable,
    video::{probe::Probe, tests::clip},
};
use diffz_core::{
    media::video::{
        Decoder, FRAME_BYTES,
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
        Self::advertising("sys.exit(44)", "h264", code)
    }
    fn advertising(probe: &str, codec: &str, code: &str) -> Self {
        let probe = probe.replace('\n', "\n    ");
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
if a==['-hide_banner','-decoders']:
    assert os.readlink('/proc/self/fd/0')=='/dev/null'
    marker=sys.argv[0]+'.probed'
    os.mkdir(marker+'.again' if os.path.exists(marker) else marker)
    {probe}
    sys.exit(0)
if os.path.exists(sys.argv[0]+'.decoded'):
    os.mkdir(sys.argv[0]+'.retry')
assert '-thread_queue_size' not in a
assert a.count('-codec_whitelist')==1 and a.count('-c:v')==2
assert a.index('-codec_whitelist')<a.index('-i') and a.index('-c:v')<a.index('-i')
assert a[a.index('-c:v', a.index('-i'))+1]=='rawvideo'
assert a[-1]=='pipe:1' and a[a.index('-i')+1]=='pipe:0'
assert a.count('-protocol_whitelist')==2 and a.count('pipe')==2
for flag,value in [('-format_whitelist','mov'),('-codec_whitelist','{codec}'),('-c:v','{codec}'),('-enable_drefs','0'),('-use_absolute_path','0'),('-map','0:V:0'),('-max_streams','1'),('-max_pixels','1048576'),('-max_alloc','33554432'),('-filter_buffered_frames','4'),('-fps_mode','passthrough')]:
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
    fn probed_once(&self) {
        assert!(self.path.with_extension("probed").is_dir());
        assert!(!self.path.with_extension("probed.again").exists());
    }
    fn native(&self) -> Ffmpeg {
        Ffmpeg {
            path: self.path.clone(),
            codec: "h264",
        }
    }
    fn owner(&self, frames: u32) -> Opening {
        Opening::new(Arc::new(Movie {
            program: self.native(),
            bytes: vec![0; INPUT_LIMIT],
            times: (0..=frames).map(|i| i * 100).collect(),
        }))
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
fn shutdown_reaps_a_blocked_decoder_listing_before_return() {
    let fake = Fake::advertising(
        "os.mkdir(marker+'/'+str(os.getpid()))\ntime.sleep(8)",
        "h264",
        "sys.exit(42)",
    );
    let marker = fake.path.with_extension("probed");
    let shutdown = Cancellation::default();
    thread::scope(|scope| {
        let signal = scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if let Ok(mut entries) = fs::read_dir(&marker)
                    && let Some(Ok(entry)) = entries.next()
                {
                    let child = PathBuf::from("/proc").join(entry.file_name());
                    assert!(child.exists());
                    shutdown.cancel();
                    return child;
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
        });
        let result = crate::video::process::decoders(&fake.path, &shutdown);
        assert!(!signal.join().unwrap().exists());
        reaped();
        assert_eq!(result, Err(Cancelled));
    });
    assert_eq!(
        crate::video::process::decoders(&fake.path, &shutdown),
        Err(Cancelled)
    );
    fake.probed_once();
}

#[test]
fn only_worker_discovery_starts_or_waits_for_the_shared_probe() {
    use crate::service::Services;
    use diffz_core::provider::WorkbenchServices;

    // Isolate both PATH and the process-wide cache from parallel tests.
    const BIN: &str = "DIFFZ_TEST_VIDEO_BIN";
    let Some(bin) = std::env::var_os(BIN) else {
        let fake = Fake::advertising(
            "while not os.path.exists(sys.argv[0]+'.release'): time.sleep(0.005)\nprint(' VFS..D h264')",
            "h264",
            "sys.exit(42)",
        );
        let bin = fake.path.parent().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "video::stream::tests::only_worker_discovery_starts_or_waits_for_the_shared_probe",
            ])
            .env(BIN, bin)
            .env("PATH", bin)
            .status()
            .unwrap();
        assert!(status.success());
        fake.probed_once();
        return;
    };
    let bin = PathBuf::from(bin);
    let services = Services::new(&bin.join("first"), false).unwrap();
    let other = Services::new(&bin.join("second"), false).unwrap();
    assert!(services.video_decoder().is_none());
    assert!(!bin.join("ffmpeg.probed").exists());
    let shutdown = Cancellation::default();
    thread::scope(|scope| {
        let worker = scope.spawn(|| services.discover_video_decoder(&shutdown).unwrap());
        let deadline = Instant::now() + Duration::from_secs(2);
        while !bin.join("ffmpeg.probed").exists() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        // A blocking cache read would prevent release until the probe timed out.
        assert!(other.video_decoder().is_none());
        fs::create_dir(bin.join("ffmpeg.release")).unwrap();
        let decoder = worker.join().unwrap();
        assert!(Arc::ptr_eq(&decoder, &other.video_decoder().unwrap()));
        let again = scope.spawn(|| other.discover_video_decoder(&shutdown).unwrap());
        assert!(Arc::ptr_eq(&decoder, &again.join().unwrap()));
    });
}

#[test]
fn advertised_decoder_is_pinned_across_poster_and_stream() {
    for (listing, codec) in [
        (" V....D libopenh264 OpenH264", "libopenh264"),
        (" V....D libopenh264 OpenH264\\n VFS..D h264 H.264", "h264"),
    ] {
        let tool = Fake::advertising(
            &format!("print('{listing}')"),
            codec,
            "sys.stdin.buffer.read()\nos.write(1,frame)\nif '-frames:v' not in a: os.write(1,frame)",
        );
        let probe = Probe::default();
        assert!(probe.decoder().is_none());
        for _ in 0..2 {
            assert_eq!(
                probe.discover(
                    tool.path.parent().unwrap().as_os_str(),
                    &Cancellation::default()
                ),
                Some((tool.path.as_path(), Some(codec)))
            );
        }
        let decoder = probe.decoder().unwrap();
        let poster = decoder.poster(clip(), &Cancellation::default()).unwrap();
        assert_eq!(poster.bgra.len(), FRAME_BYTES);
        let mut owner = poster.clip.unwrap().open();
        let mut reader = owner.prepare(0).unwrap();
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let result = owner.run();
                reaped();
                result
            });
            let first = reader.receive(Duration::from_secs(3)).unwrap().unwrap();
            assert!(first.bgra == poster.bgra);
            reader.advance().unwrap();
            let last = reader.receive(Duration::from_secs(3)).unwrap().unwrap();
            assert_eq!((last.index, last.start_ms), (1, 40));
            worker.join().unwrap().unwrap();
        });
        tool.probed_once();
        reaped();
    }
}

#[test]
fn failed_probes_are_final_and_reaped() {
    for script in [
        "print(' A....D h264 audio\\n V..... h264_v4l2m2m (codec h264)\\n V..... libopenh264extra')",
        "print(' V12345 h264 malformed\\n log V..... libopenh264')",
        "os.write(1,b' V..... h264\\n\\xff')",
        "print(' V..... h264',flush=True)\nsys.exit(1)",
        "print(' V..... h264')\nos.write(2,b'private diagnostic')",
        "os.write(1,b' V..... h264\\n'+b'x'*131073)",
        "time.sleep(10)",
        "print(' V..... h264',flush=True)\nos.close(1)\nos.close(2)\ntime.sleep(10)",
    ] {
        let tool = Fake::advertising(script, "h264", "sys.exit(42)");
        let probe = Probe::default();
        let start = Instant::now();
        for _ in 0..2 {
            assert_eq!(
                probe.discover(
                    tool.path.parent().unwrap().as_os_str(),
                    &Cancellation::default()
                ),
                Some((tool.path.as_path(), None))
            );
            assert!(probe.decoder().is_none());
        }
        assert!(start.elapsed() < Duration::from_secs(4));
        tool.probed_once();
        reaped();
    }
}

#[test]
fn a_failed_decode_does_not_try_another_codec() {
    let fake = Fake::advertising(
        "print(' VFS..D h264 H.264\\n V....D libopenh264 OpenH264')",
        "h264",
        "os.mkdir(sys.argv[0]+'.decoded')\nsys.exit(1)",
    );
    let probe = Probe::default();
    probe.discover(
        fake.path.parent().unwrap().as_os_str(),
        &Cancellation::default(),
    );
    let result = probe
        .decoder()
        .unwrap()
        .poster(clip(), &Cancellation::default());
    assert_eq!(result.err(), Some(Failure::Decoder));
    assert!(fake.path.with_extension("decoded").is_dir());
    assert!(!fake.path.with_extension("retry").exists());
    fake.probed_once();
    reaped();
}

#[test]
fn missing_installation_is_cached() {
    let dir = tempfile::tempdir().unwrap();
    let probe = Probe::default();
    let shutdown = Cancellation::default();
    assert_eq!(probe.discover(dir.path().as_os_str(), &shutdown), None);
    write_executable(
        &dir.path().join("ffmpeg"),
        "#!/bin/sh\necho ' V..... h264'\n",
    );
    assert_eq!(probe.discover(dir.path().as_os_str(), &shutdown), None);
    assert!(probe.decoder().is_none());
}

#[test]
fn rejects_before_spawn_and_handles_disappearing_tool() {
    let tool = Fake::new("sys.exit(42)");
    let decoder = tool.native();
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
    let probe = Probe::default();
    assert_eq!(
        probe.discover(dir.path().as_os_str(), &Cancellation::default()),
        Some((path.as_path(), None))
    );
    let result = Ffmpeg {
        path,
        codec: "h264",
    }
    .poster(clip(), &Cancellation::default());
    reaped();
    assert!(!dir.path().join("ffmpeg.ran").exists());
    assert_eq!(result.err(), Some(Unavailable));
}

#[test]
fn missing_h264_decoder_fails_without_a_poster() {
    let tool = Fake::new("sys.stderr.write('Unknown decoder: h264\\n')\nsys.exit(234)");
    let result = tool.native().poster(clip(), &Cancellation::default());
    assert_eq!(result.err(), Some(Failure::Decoder));
    reaped();
}

#[test]
fn only_a_clean_poster_may_close_input_early() {
    let tool = Fake::new("os.close(0)\nos.write(1,frame)");
    let pixels = crate::video::process::decode(
        &tool.native(),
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
        assert_eq!(tool.native().poster(clip(), &cancel).err(), Some(Cancelled));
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
    // Even the cancelled attempts count, but refusing a burst consumes
    // neither a pass nor a serial. Only the oldest start expires here.
    let next = owner.starts[0].unwrap() + Duration::from_secs(1);
    let short = Duration::from_millis(1);
    assert_eq!(
        owner.prepare_at(0, next - short).err(),
        Some(Throttled(short))
    );
    assert_eq!(owner.run(), Err(InvalidRequest));
    let mut reader = owner.prepare_at(1, next).unwrap();
    owner.run().unwrap();
    let frame = reader.receive(Duration::ZERO).unwrap().unwrap();
    assert_eq!((frame.index, frame.serial), (1, 17));
    assert!(matches!(owner.prepare_at(0, next), Err(Throttled(_))));
    reaped();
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
