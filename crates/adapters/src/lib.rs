//! Side-effect boundaries. Native widgets never receive credentials, SQL or process handles.
mod check_collection;
pub mod entire;
mod entire_context;
#[cfg(all(test, unix))]
#[path = "../tests/support/entire_fixture.rs"]
mod entire_fixture;
mod entire_sessions;
pub mod error;
pub mod export;
#[cfg(all(test, unix))]
#[path = "../tests/support/fake_cli.rs"]
mod fake_cli;
pub mod fixtures;
pub mod github;
pub mod gitlab;
#[cfg(unix)]
pub mod handoff;
pub mod home;
pub mod local_git;
pub mod outbox;
mod placement;
pub mod process;
pub mod provider;
pub mod releases;
pub mod service;
pub mod store;
pub mod video;
pub use error::{AdapterError, Result};
