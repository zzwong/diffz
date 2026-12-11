//! Hooks for the opt-in live contract test in `tests/entire_live.rs`. Each one
//! runs the adapter's own code against the installed CLI, so a changed Entire
//! shape fails there with the verdict a user's open would reach. Nothing here
//! returns a token or response data.
use super::*;

/// The HTTP status that `entire api --include` reports on stderr.
pub fn response_status(stderr: &[u8]) -> Option<u16> {
    super::response_status(stderr)
}

/// Reads `entire auth token` the way an open does and validates the login.
pub fn check_login(reader: &EntireReader) -> Result<()> {
    reader.login(Cancellation::default()).map(drop)
}

/// Reads `GET /api/v1/me` the way an open does and requires an account identity.
pub fn check_account(reader: &EntireReader) -> Result<()> {
    let cancel = Cancellation::default();
    let login = reader.login(cancel.clone())?;
    reader.account(&login, cancel).map(drop)
}

/// Reads the Core cluster catalog and routes a placement to every cluster in it.
/// Returns the number of clusters.
pub fn check_cluster_catalog(reader: &EntireReader) -> Result<usize> {
    let cancel = Cancellation::default();
    let login = reader.login(cancel.clone())?;
    reader.route_every_cluster(&login, cancel)
}
