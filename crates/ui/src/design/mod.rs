//! The sizes, weights, spacing, radii and shadows the interface is drawn with, the helpers
//! that apply them, and the shared blocks built from them. Interface code styles text
//! through `ty`, takes colours from `Skin` and builds controls, rows and frames from here;
//! a new look is added here first. The rules are in `docs/design.md`; `diffz --gallery`
//! shows every block.
pub mod a11y;
pub mod controls;
pub mod excerpt;
mod file_icon;
pub mod frames;
pub mod gallery;
pub mod glyphs;
pub mod markdown;
mod marker;
pub mod media;
pub(crate) mod motion;
mod playback;
pub mod rows;
pub mod slider;
#[cfg(test)]
mod tests;
mod tokens;
pub mod tooltip;
mod type_style;

pub use controls::*;
pub use excerpt::*;
pub(crate) use file_icon::FileIcon;
pub use frames::*;
pub use glyphs::*;
pub use markdown::*;
pub(crate) use marker::*;
pub use media::*;
pub use playback::*;
pub use rows::*;
pub(crate) use slider::*;
pub use tokens::*;
pub use tooltip::*;
pub use type_style::TypeStyle;
