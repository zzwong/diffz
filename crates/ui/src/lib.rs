//! Reading surface and application chrome. Provider, SQL, and process code stay out of this crate.
extern crate gpui_kit as gpui;
mod app;
mod commands;
pub mod design;
mod file_browser;
mod home;
mod lenses;
pub use home::state as home_state;
pub mod native_text;
mod panels;
pub mod probe;
mod reader;
pub mod theme;
pub mod viewport;
pub use app::{Handoff, LaunchOptions, launch};

mod chrome;
mod comment_editor;
pub mod icons;
mod keyboard;
mod magnify;
mod media;

mod review_panels;
pub(crate) mod rich_view;
mod scrolling;

#[cfg(test)]
mod test_support;
