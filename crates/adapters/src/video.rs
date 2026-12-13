//! The optional decoder is independent of the buffered provider runner.
use diffz_core::{media::video::Decoder, provider::Cancellation};
use std::sync::Arc;

/// Blocking probe for `--doctor` or the first eligible video on a worker.
/// The process caches even a missing tool or an unusable decoder listing.
pub fn discover() -> Option<(&'static std::path::Path, Option<&'static str>)> {
    discover_until_shutdown(&Cancellation::default())
}

pub(crate) fn discover_until_shutdown(
    shutdown: &Cancellation,
) -> Option<(&'static std::path::Path, Option<&'static str>)> {
    if shutdown.cancelled() {
        return None;
    }
    #[cfg(target_os = "linux")]
    return probe::PROBE.discover(&std::env::var_os("PATH").unwrap_or_default(), shutdown);
    #[cfg(not(target_os = "linux"))]
    None
}

/// A cached miss is final. Only a first check or an in-flight probe needs a slot.
pub(crate) fn discovery_pending() -> bool {
    #[cfg(target_os = "linux")]
    return probe::PROBE.pending();
    #[cfg(not(target_os = "linux"))]
    false
}

/// A cache read only, even during discovery or when the probe failed.
pub fn decoder() -> Option<Arc<dyn Decoder>> {
    #[cfg(target_os = "linux")]
    return probe::PROBE.decoder();
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(target_os = "linux")]
fn ffmpeg_in(path: &std::ffi::OsStr) -> Option<std::path::PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            let program = dir.canonicalize().ok()?.join("ffmpeg");
            if !program.is_file() {
                return None;
            }
            // An execute bit for another user says nothing about our access.
            let name = std::ffi::CString::new(program.as_os_str().as_encoded_bytes()).ok()?;
            // SAFETY: name is a live, NUL-terminated absolute path.
            let access = unsafe {
                libc::faccessat(libc::AT_FDCWD, name.as_ptr(), libc::X_OK, libc::AT_EACCESS)
            };
            (access == 0).then_some(program)
        })
}

#[cfg(target_os = "linux")]
mod avc;
#[cfg(target_os = "linux")]
mod mp4;
#[cfg(target_os = "linux")]
mod probe;
#[cfg(target_os = "linux")]
mod process;
#[cfg(all(target_os = "linux", test))]
mod real;
#[cfg(target_os = "linux")]
mod stream;
#[cfg(all(target_os = "linux", test))]
mod tests;

#[cfg(target_os = "linux")]
type Result<T> = std::result::Result<T, diffz_core::media::video::Failure>;
