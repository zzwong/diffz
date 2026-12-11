//! The sizes, weights, spacing, radii and shadows the interface is drawn with, and the
//! helpers that apply them. Interface code styles text through `ty` and takes colours from
//! `Skin`; a new look is added here first. The rules are in `docs/design.md`.
mod tokens;
mod type_style;

pub use tokens::*;
pub use type_style::TypeStyle;
