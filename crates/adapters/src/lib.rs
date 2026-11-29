//! Side-effect boundaries. Native widgets never receive credentials, SQL or process handles.
pub mod entire;
mod entire_context;
mod entire_sessions;
pub mod error;
pub mod export;
pub mod fixtures;
pub mod github;
pub mod gitlab;
#[cfg(unix)]
pub mod handoff;
pub mod home;
pub mod local_git;
pub mod outbox;
pub mod process;
pub mod provider;
pub mod releases;
pub mod service;
pub mod store;
pub use error::{AdapterError, Result};
