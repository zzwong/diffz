//! The optional decoder is independent of the buffered provider runner.
use diffz_core::media::video::Decoder;
use std::sync::Arc;

/// Discovery never executes the tool. Do not offer a weaker subprocess on other platforms.
pub fn decoder() -> Option<Arc<dyn Decoder>> {
    #[cfg(target_os = "linux")]
    {
        let program = crate::process::resolve_program("ffmpeg").ok()?;
        Some(Arc::new(stream::Ffmpeg(program)))
    }
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(target_os = "linux")]
mod avc;
#[cfg(target_os = "linux")]
mod mp4;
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
