//! Each reader has private scenario files and logs, but shares the read-only captures.
use super::fake_cli;

use std::path::{Path, PathBuf};

pub fn install(root: &Path, scenario: &str) -> (PathBuf, PathBuf) {
    // This helper is also compiled by diffz-ui's checkpoint test.
    let captures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("adapters/tests/fixtures/entire")
        .canonicalize()
        .unwrap();
    std::os::unix::fs::symlink(captures, root.join("fixtures")).unwrap();
    std::fs::write(root.join("scenario"), scenario).unwrap();
    let entire = root.join("entire");
    let curl = root.join("curl");
    fake_cli::write_executable(&entire, include_str!("fake_entire.py"));
    fake_cli::write_executable(&curl, include_str!("fake_entire_curl.py"));
    (entire, curl)
}
