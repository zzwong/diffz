//! One synchronous owner for the whole child lifetime. No pipe pump or waiter
//! survives its caller. Only stdout depends on presentation credit.
use super::{
    Result,
    stream::{Ffmpeg, Output},
};
use diffz_core::{
    media::video::{FRAME_BYTES, Failure::*, HEIGHT, WIDTH},
    provider::Cancellation,
};
use std::{
    ffi::CString,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const STDERR_LIMIT: usize = 32 * 1024;
const STALL: Duration = Duration::from_millis(2500);

pub(super) fn decoders(program: &Path, shutdown: &Cancellation) -> Result<Vec<u8>> {
    const LIMIT: usize = 128 * 1024;
    let end = Instant::now() + Duration::from_secs(1);
    let mut cmd = Command::new(program);
    cmd.args(["-hide_banner", "-decoders"]).stdin(Stdio::null());
    if shutdown.cancelled() {
        return Err(Cancelled);
    }
    let mut owner = launch(cmd).map_err(|_| Unavailable)?;
    let mut out = owner.child.stdout.take().ok_or(Unavailable)?;
    let mut err = owner.child.stderr.take().ok_or(Unavailable)?;
    let mut stdout = pipe(&out)?;
    let mut stderr = pipe(&err)?;
    let mut list = Vec::new();
    loop {
        if shutdown.cancelled() {
            return Err(Cancelled);
        }
        let wait = end.checked_duration_since(Instant::now()).ok_or(Timeout)?;
        if stdout < 0
            && stderr < 0
            && let Some(status) = owner.child.try_wait().map_err(|_| Decoder)?
        {
            owner.reaped = true;
            return status.success().then_some(list).ok_or(Decoder);
        }
        let mut fds = [watch(stdout, libc::POLLIN), watch(stderr, libc::POLLIN)];
        // A silent child cannot wake the poll when the application quits.
        poll(&mut fds, wait.min(Duration::from_millis(5)))?;
        if fds[1].revents != 0 {
            match err.read(&mut [0]) {
                Ok(0) => stderr = -1,
                Err(e) if pending(&e) => (),
                _ => return Err(Decoder),
            }
        }
        if fds[0].revents != 0 {
            let mut buf = [0; 4096];
            let cap = buf.len().min(LIMIT + 1 - list.len());
            match out.read(&mut buf[..cap]) {
                Ok(0) => stdout = -1,
                Ok(n) if list.len() + n <= LIMIT => list.extend_from_slice(&buf[..n]),
                Ok(_) => return Err(Limit),
                Err(e) if pending(&e) => (),
                _ => return Err(Decoder),
            }
        }
    }
}

fn spawn(program: &Ffmpeg, start: Option<usize>) -> io::Result<Owner> {
    let filter = format!(
        "trim=start_frame={},scale={WIDTH}:{HEIGHT}:force_original_aspect_ratio=decrease,pad={WIDTH}:{HEIGHT}:(ow-iw)/2:(oh-ih)/2,setsar=1",
        start.unwrap_or(0)
    );
    let mut cmd = Command::new(&program.path);
    cmd.stdin(Stdio::piped());
    // Some FFmpeg versions reject -thread_queue_size on input. Omit it rather
    // than retrying with different flags. Missing mandatory limits must fail.
    cmd.args([
        "-hide_banner",
        "-v",
        "error",
        "-nostdin",
        "-xerror",
        "-max_alloc",
        "33554432",
        "-cpucount",
        "1",
        "-filter_threads",
        "1",
        "-filter_buffered_frames",
        "4",
        "-protocol_whitelist",
        "pipe",
        "-format_whitelist",
        "mov",
        "-codec_whitelist",
        program.codec,
        "-f",
        "mov",
        "-enable_drefs",
        "0",
        "-use_absolute_path",
        "0",
        "-ignore_editlist",
        "1",
        "-max_streams",
        "1",
        "-analyzeduration",
        "1000000",
        "-probesize",
        "1048576",
        "-max_pixels",
        "1048576",
        "-threads:v",
        "1",
        "-c:v",
        program.codec,
        "-noautorotate",
        "-err_detect",
        "explode",
        "-an",
        "-sn",
        "-dn",
        "-i",
        "pipe:0",
        "-map",
        "0:V:0",
        "-an",
        "-sn",
        "-dn",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-vf",
        &filter,
        "-fps_mode",
        "passthrough",
        "-enc_time_base:v",
        "1:1000",
        "-c:v",
        "rawvideo",
        "-pix_fmt",
        "bgra",
        "-max_muxing_queue_size",
        "4",
        "-muxing_queue_data_threshold",
        "0",
        "-threads:v",
        "1",
    ]);
    if start.is_none() {
        cmd.args(["-frames:v", "1"]);
    }
    cmd.args(["-f", "rawvideo", "-protocol_whitelist", "pipe", "pipe:1"]);
    launch(cmd)
}

fn launch(mut cmd: Command) -> io::Result<Owner> {
    cmd.env_clear()
        .current_dir("/")
        .process_group(0)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Command's execvp can retry an unrecognized executable with /bin/sh,
    // even for an absolute path. Prepare everything for execve before forking.
    let args = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|arg| CString::new(arg.as_encoded_bytes()))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    const ARGV_SLOTS: usize = 128;
    if args.len() >= ARGV_SLOTS {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // SAFETY: the child allocates nothing. The captured strings outlive execve,
    // both arrays end in null, and every failure returns errno to spawn for reap.
    unsafe {
        cmd.pre_exec(move || {
            for (resource, max) in [
                (libc::RLIMIT_AS, 768 << 20),
                (libc::RLIMIT_CPU, 6),
                (libc::RLIMIT_CORE, 0),
                (libc::RLIMIT_FSIZE, 0),
            ] {
                let limit = libc::rlimit {
                    rlim_cur: max,
                    rlim_max: max,
                };
                if libc::setrlimit(resource, &limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            let mut argv = [std::ptr::null(); ARGV_SLOTS];
            for (slot, arg) in argv.iter_mut().zip(&args) {
                *slot = arg.as_ptr();
            }
            libc::execve(argv[0], argv.as_ptr(), [std::ptr::null()].as_ptr());
            Err(io::Error::last_os_error())
        });
    }
    Ok(Owner {
        child: cmd.spawn()?,
        reaped: false,
    })
}

struct Owner {
    child: Child,
    reaped: bool,
}
impl Drop for Owner {
    fn drop(&mut self) {
        if !self.reaped {
            // SAFETY: process_group(0) made this still-owned PID the group leader.
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn pipe(pipe: &impl AsRawFd) -> Result<RawFd> {
    let fd = pipe.as_raw_fd();
    // SAFETY: fd belongs to the live pipe. Preserve all other file status flags.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
            return Err(Unavailable);
        }
    }
    Ok(fd)
}
fn watch(fd: RawFd, events: i16) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}
fn poll(fds: &mut [libc::pollfd], wait: Duration) -> Result<()> {
    // SAFETY: the slice covers all initialized descriptors. Negative descriptors
    // disable closed pipes and stdout while waiting for credit.
    if unsafe {
        libc::poll(
            fds.as_mut_ptr(),
            fds.len() as _,
            wait.as_millis() as i32 + 1,
        )
    } < 0
        && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
    {
        return Err(Decoder);
    }
    Ok(())
}
fn pending(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
    )
}

fn control(output: &mut Output, credit: &mut bool) -> Result<()> {
    match output {
        Output::Poster(cancel) if cancel.cancelled() => Err(Cancelled),
        Output::Poster(_) => Ok(()),
        Output::Stream(pass, _) => match pass.control.read(&mut [0]) {
            Ok(1) if !*credit => {
                *credit = true;
                Ok(())
            }
            Err(e) if pending(&e) => Ok(()),
            _ => Err(Cancelled),
        },
    }
}

struct Budget {
    active_end: Instant,
    stall: Instant,
}

impl Budget {
    fn new(start: Instant, duration: Duration) -> Self {
        Self {
            active_end: start + duration + Duration::from_secs(3),
            stall: start + STALL,
        }
    }

    fn check(&self, now: Instant) -> Result<()> {
        if now >= self.active_end || now >= self.stall {
            return Err(Timeout);
        }
        Ok(())
    }

    fn wait(&self, now: Instant, credit: bool) -> Result<Duration> {
        self.check(now)?;
        let end = if credit {
            self.stall.min(self.active_end)
        } else {
            self.stall
        };
        Ok(end - now)
    }

    fn polled(&mut self, before: Instant, now: Instant, credit: bool) -> Result<()> {
        // Only the sleep without stdout credit belongs to the presenter.
        // Charge pipe work even then, and never extend the per-frame stall.
        if !credit {
            self.active_end += now - before;
        }
        self.check(now)
    }

    fn picture(&mut self, now: Instant) -> Result<()> {
        self.check(now)?;
        self.stall = now + STALL;
        Ok(())
    }
}

#[test]
fn credit_wait_stops_only_the_cumulative_clock() {
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let mut budget = Budget::new(start, Duration::from_secs(1));
    // Spawn, active reads and writes between polls all spend the same budget.
    budget.picture(at(2000)).unwrap();
    budget.polled(at(2100), at(4000), false).unwrap();
    assert_eq!(budget.wait(at(4000), true), Ok(Duration::from_millis(500)));
    budget.picture(at(4400)).unwrap();
    budget.polled(at(4400), at(6400), false).unwrap();
    budget.picture(at(6800)).unwrap();
    // Even with only 1100 ms of active work left, credit can take 2000 ms.
    assert_eq!(budget.wait(at(6800), false), Ok(STALL));
    budget.polled(at(6800), at(8800), false).unwrap();
    assert_eq!(budget.wait(at(8800), true), Ok(Duration::from_millis(500)));
    budget.picture(at(9000)).unwrap();
    // The final drain still counts. No picture or late wake can revive it.
    assert_eq!(budget.wait(at(9000), true), Ok(Duration::from_millis(900)));
    assert_eq!(budget.polled(at(9000), at(9900), true), Err(Timeout));
    assert_eq!(budget.picture(at(9900)), Err(Timeout));
    assert_eq!(budget.wait(at(9900), false), Err(Timeout));
}

#[test]
fn neither_startup_nor_a_late_credit_can_bypass_a_stall() {
    let start = Instant::now();
    let mut budget = Budget::new(start, Duration::ZERO);
    assert_eq!(budget.wait(start + STALL, true), Err(Timeout));
    assert_eq!(budget.polled(start, start + STALL, false), Err(Timeout));
}

pub(super) fn decode(program: &Ffmpeg, bytes: &[u8], output: Output) -> Result<Box<[u8]>> {
    let start = Instant::now();
    let mut bytes = bytes;
    let mut output = output;
    let mut credit = true;
    control(&mut output, &mut credit)?;
    let (first, duration, control_fd) = match &output {
        Output::Poster(_) => (None, Duration::ZERO, -1),
        Output::Stream(pass, times) => (
            Some(pass.index),
            Duration::from_millis(u64::from(times[times.len() - 1])),
            pass.control.as_raw_fd(),
        ),
    };
    let mut budget = Budget::new(start, duration);
    budget.check(Instant::now())?;
    let mut owner = spawn(program, first).map_err(|_| Unavailable)?;
    #[cfg(test)]
    eprintln!("decoder pid {}", owner.child.id());
    let mut input = owner.child.stdin.take();
    let mut out = owner.child.stdout.take().ok_or(Unavailable)?;
    let mut err = owner.child.stderr.take().ok_or(Unavailable)?;
    let mut stdin = pipe(input.as_ref().ok_or(Unavailable)?)?;
    let mut stdout = pipe(&out)?;
    let mut stderr = pipe(&err)?;
    let mut noise = 0;
    let mut pixels = Box::default();
    let mut filled = 0;
    loop {
        control(&mut output, &mut credit)?;
        budget.check(Instant::now())?;
        if bytes.is_empty() {
            input.take();
            stdin = -1;
        }
        let draining = stdin < 0 && stdout < 0 && stderr < 0;
        if draining && let Some(status) = owner.child.try_wait().map_err(|_| Decoder)? {
            owner.reaped = true;
            budget.check(Instant::now())?;
            if !status.success() || noise != 0 {
                return Err(Decoder);
            }
            return Ok(pixels);
        }
        let mut fds = [
            watch(stdin, libc::POLLOUT),
            watch(if credit { stdout } else { -1 }, libc::POLLIN),
            watch(stderr, libc::POLLIN),
            watch(control_fd, libc::POLLIN),
        ];
        let before = Instant::now();
        let mut wait = budget.wait(before, credit)?;
        if draining {
            wait = wait.min(Duration::from_millis(5));
        } else if control_fd < 0 {
            // The poster cancellation token has no wake descriptor.
            wait = wait.min(Duration::from_millis(25));
        }
        poll(&mut fds, wait)?;
        // Account for the old credit before consuming a wakeup on control.
        budget.polled(before, Instant::now(), credit)?;
        if fds[3].revents != 0 {
            continue;
        }
        if fds[2].revents != 0 {
            let mut discard = [0; 4096];
            let cap = discard.len().min(STDERR_LIMIT + 1 - noise);
            match err.read(&mut discard[..cap]) {
                Ok(0) => stderr = -1,
                Ok(n) => {
                    noise += n;
                    if noise > STDERR_LIMIT {
                        return Err(Limit);
                    }
                }
                Err(e) if pending(&e) => (),
                _ => return Err(Decoder),
            }
        }
        if fds[0].revents != 0
            && let Some(writer) = &mut input
        {
            match writer.write(bytes) {
                Ok(0) => return Err(Decoder),
                Ok(n) => bytes = &bytes[n..],
                Err(e) if pending(&e) => (),
                // Only a deliberate first-frame stop may close stdin early.
                Err(e) if e.kind() == io::ErrorKind::BrokenPipe && first.is_none() => {
                    input.take();
                    stdin = -1;
                }
                _ => return Err(Decoder),
            }
        }
        if fds[1].revents == 0 {
            continue;
        }
        if filled == FRAME_BYTES {
            match out.read(&mut [0]) {
                Ok(0) => stdout = -1,
                Ok(_) => return Err(Limit),
                Err(e) if pending(&e) => (),
                _ => return Err(Decoder),
            }
            continue;
        }
        if pixels.is_empty() {
            pixels = vec![0; FRAME_BYTES].into_boxed_slice();
        }
        match out.read(&mut pixels[filled..]) {
            Ok(0) => return Err(Decoder),
            Ok(n) => filled += n,
            Err(e) if pending(&e) => continue,
            _ => return Err(Decoder),
        }
        if filled == FRAME_BYTES {
            budget.picture(Instant::now())?;
            if let Output::Stream(pass, times) = &mut output
                && pass.index + 2 < times.len()
            {
                if noise != 0 {
                    return Err(Decoder);
                }
                pass.send(times, std::mem::take(&mut pixels))?;
                filled = 0;
                credit = false;
            }
        }
    }
}
