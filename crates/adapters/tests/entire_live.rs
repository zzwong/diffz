//! Opt-in live checks that the installed Entire CLI and Entire's API still have
//! the shapes the adapter reads. They need a signed-in CLI and the network:
//!
//! DIFFZ_ENTIRE_LIVE=1 cargo test -p diffz-adapters --test entire_live -- --ignored
//!
//! Checks 5, 6 and 8 also open a Change when DIFFZ_ENTIRE_LIVE_CHANGE (a Change
//! URL) and DIFFZ_ENTIRE_LIVE_CLONE (a local clone with its commits) are set.
//! Checks 7 and 8 read a project Trail when DIFFZ_ENTIRE_LIVE_TRAIL is set.
//! A failure names the check and the CLI version. It never prints a response
//! body, stderr, a token or account data.
use diffz_adapters::{
    AdapterError,
    entire::{EntireReader, TrailAddress, contract},
    process::{ProcessOutput, ProcessRequest, Runner, resolve_program},
};
use diffz_core::{
    domain::{RemoteTarget, Snapshot},
    patch::{ChangeKind, ContentKind},
    provider::Cancellation,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::Duration,
};

/// The CLI version docs/entire.md names as the adapter's reference.
const REFERENCE_VERSION: [u64; 3] = [0, 13, 7];

fn live() -> bool {
    let on = std::env::var_os("DIFFZ_ENTIRE_LIVE").is_some_and(|value| value == "1");
    if !on {
        eprintln!("skipped: set DIFFZ_ENTIRE_LIVE=1 to run the live Entire checks");
    }
    on
}

#[track_caller]
fn fail(check: &str, why: impl std::fmt::Display) -> ! {
    panic!(
        "Entire live {check} failed (Entire CLI {}): {why}",
        cli_version()
    )
}

/// Adapter messages are written without bodies, stderr or credentials. The
/// other variants can carry parser text taken from a response, so only their
/// kind is shown.
fn reason(error: &AdapterError) -> String {
    match error {
        AdapterError::Message(message) => message.clone(),
        AdapterError::GithubLimited(_) => error.to_string(),
        AdapterError::Choices { .. } => "the address needs an explicit Change".into(),
        AdapterError::Io(_) => "an I/O operation failed".into(),
        AdapterError::Sql(_) => "a store operation failed".into(),
        AdapterError::Json(_) => "a response has an unexpected JSON shape".into(),
        AdapterError::Patch(_) => "the Change diff could not be parsed".into(),
    }
}

fn entire(check: &str) -> PathBuf {
    resolve_program("entire").unwrap_or_else(|_| fail(check, "no entire executable on PATH"))
}

/// Runs the CLI with the environment the adapter gives it.
fn run(program: &Path, args: &[&str]) -> diffz_adapters::Result<ProcessOutput> {
    let mut request = ProcessRequest::new(program.to_path_buf()).args(args.iter().copied());
    request.deadline = Duration::from_secs(60);
    request.env_remove = [
        "ENTIRE_API_BASE_URL",
        "ENTIRE_AUTH_BASE_URL",
        "ENTIRE_WEB_BASE_URL",
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    Runner::run(request, Cancellation::default())
}

/// The release from an `Entire CLI X.Y.Z` first line, as text and as numbers.
fn parse_version(stdout: &[u8]) -> Option<(String, [u64; 3])> {
    let line = std::str::from_utf8(stdout).ok()?.lines().next()?;
    let release = line.trim().strip_prefix("Entire CLI ")?.trim();
    let release = release.strip_prefix('v').unwrap_or(release);
    if release.is_empty()
        || release.len() > 40
        || !release
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
    {
        return None;
    }
    let mut numbers = release
        .split(['-', '+'])
        .next()?
        .split('.')
        .map(|part| part.parse::<u64>().ok());
    let version = [numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then(|| (release.into(), version))
}

fn cli_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        resolve_program("entire")
            .ok()
            .and_then(|program| run(&program, &["version"]).ok())
            .filter(|output| output.status.success())
            .and_then(|output| parse_version(&output.stdout))
            .map_or_else(|| "unknown".into(), |(release, _)| release)
    })
}

/// A `Name: value` line, as the CLI prints each response header.
fn header_line(line: &str) -> bool {
    line.split_once(':').is_some_and(|(name, _)| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

#[test]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_1_cli_version_is_at_least_the_reference() {
    const CHECK: &str = "check 1 (entire version)";
    if !live() {
        return;
    }
    let output = run(&entire(CHECK), &["version"]).unwrap_or_else(|e| fail(CHECK, reason(&e)));
    if !output.status.success() {
        fail(CHECK, "entire version exited unsuccessfully");
    }
    let (_, version) = parse_version(&output.stdout).unwrap_or_else(|| {
        fail(
            CHECK,
            "the first line of entire version is not `Entire CLI X.Y.Z`",
        )
    });
    if version < REFERENCE_VERSION {
        let [major, minor, patch] = REFERENCE_VERSION;
        fail(
            CHECK,
            format!("the CLI is older than the reference version {major}.{minor}.{patch}"),
        );
    }
}

#[test]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_2_api_include_writes_headers_to_stderr_and_json_to_stdout() {
    const CHECK: &str = "check 2 (entire api --include output)";
    if !live() {
        return;
    }
    let output = run(
        &entire(CHECK),
        &[
            "api",
            "--include",
            "--method",
            "GET",
            "--to",
            "core",
            "/api/v1/clusters",
        ],
    )
    .unwrap_or_else(|e| fail(CHECK, reason(&e)));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let first = stdout.lines().find(|line| !line.trim().is_empty());
    if contract::response_status(&output.stdout).is_some() || first.is_some_and(header_line) {
        fail(
            CHECK,
            "header check: the status line or headers are on stdout instead of stderr",
        );
    }
    if !output.status.success() {
        fail(CHECK, "entire api exited unsuccessfully");
    }
    let status = contract::response_status(&output.stderr)
        .unwrap_or_else(|| fail(CHECK, "header check: stderr has no HTTP status line"));
    if !(200..300).contains(&status) {
        fail(
            CHECK,
            format!("GET /api/v1/clusters answered HTTP {status}"),
        );
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.lines().any(header_line) {
        fail(CHECK, "header check: stderr has no response headers");
    }
    if serde_json::from_slice::<serde_json::Value>(&output.stdout).is_err() {
        fail(CHECK, "body check: stdout is not one JSON document");
    }
}

#[test]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_3_auth_token_is_a_login_the_adapter_accepts() {
    const CHECK: &str = "check 3 (entire auth token)";
    if !live() {
        return;
    }
    contract::check_login(&EntireReader::new(entire(CHECK)))
        .unwrap_or_else(|e| fail(CHECK, reason(&e)));
}

#[test]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_4_cluster_catalog_routes_every_cluster() {
    const CHECK: &str = "check 4 (cluster catalog routing)";
    if !live() {
        return;
    }
    contract::check_cluster_catalog(&EntireReader::new(entire(CHECK)))
        .unwrap_or_else(|e| fail(CHECK, reason(&e)));
}

struct LiveChange {
    url: String,
    clone: PathBuf,
}

fn live_change(check: &str) -> Option<LiveChange> {
    let url = std::env::var("DIFFZ_ENTIRE_LIVE_CHANGE").ok();
    let clone = std::env::var_os("DIFFZ_ENTIRE_LIVE_CLONE").map(PathBuf::from);
    match (url, clone) {
        (Some(url), Some(clone)) => Some(LiveChange { url, clone }),
        (None, None) => {
            eprintln!(
                "{check}: no Change to read; set DIFFZ_ENTIRE_LIVE_CHANGE and DIFFZ_ENTIRE_LIVE_CLONE"
            );
            None
        }
        _ => fail(
            check,
            "set both DIFFZ_ENTIRE_LIVE_CHANGE and DIFFZ_ENTIRE_LIVE_CLONE, or neither",
        ),
    }
}

fn open_change(check: &str, reader: &EntireReader, change: &LiveChange) -> Snapshot {
    let address = TrailAddress::parse(&change.url).unwrap_or_else(|e| fail(check, reason(&e)));
    reader
        .snapshot(&address, Cancellation::default())
        .unwrap_or_else(|e| fail(check, reason(&e)))
}

fn target<'a>(check: &str, snapshot: &'a Snapshot) -> &'a RemoteTarget {
    snapshot
        .remote
        .as_ref()
        .unwrap_or_else(|| fail(check, "the snapshot has no remote target"))
}

fn git(clone: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(clone)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

/// One `--name-status` row: status letter, path, and the source path of a rename or copy.
type Entry = (u8, Vec<u8>, Option<Vec<u8>>);

fn git_entries(raw: &[u8]) -> Option<BTreeSet<Entry>> {
    let mut fields = raw.split(|b| *b == 0).filter(|field| !field.is_empty());
    let mut entries = BTreeSet::new();
    while let Some(status) = fields.next() {
        match *status.first()? {
            letter @ (b'R' | b'C') => {
                let from = fields.next()?.to_vec();
                entries.insert((letter, fields.next()?.to_vec(), Some(from)));
            }
            // A patch shows a type change as a deletion and an addition.
            b'T' => {
                let path = fields.next()?.to_vec();
                entries.insert((b'D', path.clone(), None));
                entries.insert((b'A', path, None));
            }
            letter @ (b'A' | b'D' | b'M') => {
                entries.insert((letter, fields.next()?.to_vec(), None));
            }
            _ => return None,
        }
    }
    Some(entries)
}

fn snapshot_entries(snapshot: &Snapshot) -> BTreeSet<Entry> {
    let bytes = |path: &Option<diffz_core::domain::RepoPath>| {
        path.as_ref().map(|path| path.bytes().to_vec())
    };
    snapshot
        .patch
        .files
        .iter()
        .map(|file| {
            let (old, new) = (bytes(&file.old_path), bytes(&file.new_path));
            match file.kind {
                ChangeKind::Added => (b'A', new.unwrap_or_default(), None),
                ChangeKind::Deleted => (b'D', old.unwrap_or_default(), None),
                ChangeKind::Modified => (b'M', new.or(old).unwrap_or_default(), None),
                ChangeKind::Renamed => (b'R', new.unwrap_or_default(), old),
                ChangeKind::Copied => (b'C', new.unwrap_or_default(), old),
            }
        })
        .collect()
}

#[test]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_5_change_files_match_git() {
    const CHECK: &str = "check 5 (Change file list)";
    if !live() {
        return;
    }
    let Some(change) = live_change(CHECK) else {
        return;
    };
    let snapshot = open_change(CHECK, &EntireReader::new(entire(CHECK)), &change);
    let target = target(CHECK, &snapshot);
    let listed = git(
        &change.clone,
        &[
            "-c",
            "diff.renames=true",
            "diff",
            "--no-ext-diff",
            "--name-status",
            "-z",
            &target.comparison_base,
            &target.head,
        ],
    )
    .unwrap_or_else(|| {
        fail(
            CHECK,
            "git diff failed; fetch the Change's base and head commits into the clone",
        )
    });
    let expected = git_entries(&listed)
        .unwrap_or_else(|| fail(CHECK, "git diff --name-status printed an unknown status"));
    let actual = snapshot_entries(&snapshot);
    if actual != expected {
        fail(
            CHECK,
            format!(
                "Entire lists {} files and git lists {}; {} rows are only in Entire and {} only in git",
                actual.len(),
                expected.len(),
                actual.difference(&expected).count(),
                expected.difference(&actual).count(),
            ),
        );
    }
}

#[test]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_6_source_bytes_match_git() {
    const CHECK: &str = "check 6 (source bytes)";
    if !live() {
        return;
    }
    let Some(change) = live_change(CHECK) else {
        return;
    };
    let reader = EntireReader::new(entire(CHECK));
    let snapshot = open_change(CHECK, &reader, &change);
    let target = target(CHECK, &snapshot);
    let (mut compared, mut differ) = (0, 0);
    for file in &snapshot.patch.files {
        if file.content != ContentKind::Text || file.kind == ChangeKind::Deleted {
            continue;
        }
        let Some(path) = file.new_path.as_ref().and_then(|path| path.utf8().ok()) else {
            continue;
        };
        let source = reader
            .source(target, path, &target.head, Cancellation::default())
            .unwrap_or_else(|e| fail(CHECK, reason(&e)));
        // cat-file prints the blob without the textconv filters git show may apply.
        let blob = format!("{}:{path}", target.head);
        let expected = git(&change.clone, &["cat-file", "blob", &blob]).unwrap_or_else(|| {
            fail(
                CHECK,
                "git cannot read a head file; fetch the Change's head commit into the clone",
            )
        });
        compared += 1;
        if source != expected {
            differ += 1;
        }
    }
    if differ > 0 {
        fail(
            CHECK,
            format!("{differ} of {compared} text files differ from git"),
        );
    }
    if compared == 0 {
        eprintln!("{CHECK}: the Change has no text files to compare");
    }
}

fn live_trail() -> Option<String> {
    std::env::var("DIFFZ_ENTIRE_LIVE_TRAIL").ok()
}

#[test]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_7_project_trail_lists_its_changes() {
    const CHECK: &str = "check 7 (project Trail choices)";
    if !live() {
        return;
    }
    let Some(trail) = live_trail() else {
        eprintln!("{CHECK}: no Trail to read; set DIFFZ_ENTIRE_LIVE_TRAIL to a project Trail URL");
        return;
    };
    let address = TrailAddress::parse(&trail).unwrap_or_else(|e| fail(CHECK, reason(&e)));
    let choices = EntireReader::new(entire(CHECK))
        .choices(&address, Cancellation::default())
        .unwrap_or_else(|e| fail(CHECK, reason(&e)));
    if choices.changes().len() < 2 {
        fail(
            CHECK,
            format!(
                "the Trail lists {} readable Changes; use a Trail with at least two",
                choices.changes().len()
            ),
        );
    }
    eprintln!(
        "{CHECK}: {} Changes, possibly partial: {}",
        choices.changes().len(),
        choices.possibly_partial()
    );
}

#[cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;

/// Single-quotes a value for /bin/sh.
#[cfg(unix)]
fn sh_quote(value: &Path) -> String {
    format!("'{}'", value.to_string_lossy().replace('\'', r"'\''"))
}

/// Wrappers that pass each call to the real program and record only the route
/// and the name of any Deprecation or Sunset response header.
#[cfg(unix)]
fn recording_reader(check: &str, dir: &Path) -> EntireReader {
    let real_curl =
        resolve_program("curl").unwrap_or_else(|_| fail(check, "no curl executable on PATH"));
    let log = sh_quote(dir);
    let entire_path = dir.join("entire");
    let curl_path = dir.join("curl");
    fake_cli::write_executable(
        &entire_path,
        &format!(
            r#"#!/bin/sh
err=$(mktemp {log}/stderr.XXXXXX) || exit 70
{real} "$@" 2>"$err"
code=$?
if [ "$1" = api ]; then
  for route; do :; done
  printf '%s\n' "$route" >>{log}/routes
  grep -ioE '^(deprecation|sunset):' "$err" | while IFS= read -r header; do
    printf '%s\t%s\n' "$route" "$header" >>{log}/hits
  done
fi
cat "$err" >&2
rm -f "$err"
exit "$code"
"#,
            real = sh_quote(&entire(check)),
        ),
    );
    fake_cli::write_executable(
        &curl_path,
        &format!(
            r#"#!/bin/sh
headers=$(mktemp {log}/headers.XXXXXX) || exit 70
route=
previous=
for arg; do
  [ "$previous" = --url ] && route=$arg
  previous=$arg
done
{real} "$@" --dump-header "$headers"
code=$?
printf '%s\n' "$route" >>{log}/routes
grep -ioE '^(deprecation|sunset):' "$headers" | while IFS= read -r header; do
  printf '%s\t%s\n' "$route" "$header" >>{log}/hits
done
rm -f "$headers"
exit "$code"
"#,
            real = sh_quote(&real_curl),
        ),
    );
    EntireReader::with_curl(entire_path, curl_path)
}

#[cfg(unix)]
/// A route with every segment outside the adapter's fixed vocabulary hidden,
/// so names, IDs, revisions and paths stay out of test output.
fn route_template(raw: &str) -> String {
    const WORDS: &[&str] = &[
        "api",
        "v1",
        "me",
        "clusters",
        "project-resolver",
        "repos",
        "changes",
        "trails",
        "git",
        "merge-base",
        "compare",
        "diff",
        "raw",
        "sessions",
        "discussions",
        "et",
        "gh",
    ];
    let path = match raw.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("", |start| &rest[start..]),
        None => raw,
    };
    path.split(['?', '#'])
        .next()
        .unwrap_or_default()
        .split('/')
        .map(|segment| {
            if segment.is_empty() || WORDS.contains(&segment) {
                segment
            } else {
                "{}"
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[test]
#[cfg(unix)]
fn merge_base_header_warnings_hide_the_placement_and_refs() {
    assert_eq!(
        route_template("/api/v1/git/repos/placement/merge-base?commitA=main&commitB=head"),
        "/api/v1/git/repos/{}/merge-base"
    );
}

#[test]
#[cfg(unix)]
#[ignore = "needs a signed-in Entire CLI; set DIFFZ_ENTIRE_LIVE=1"]
fn check_8_no_route_announces_deprecation_or_sunset() {
    const CHECK: &str = "check 8 (Deprecation and Sunset headers)";
    if !live() {
        return;
    }
    let dir = tempfile::tempdir().unwrap_or_else(|_| fail(CHECK, "no scratch directory"));
    let reader = recording_reader(CHECK, dir.path());
    contract::check_account(&reader).unwrap_or_else(|e| fail(CHECK, reason(&e)));
    contract::check_cluster_catalog(&reader).unwrap_or_else(|e| fail(CHECK, reason(&e)));
    if let Some(change) = live_change(CHECK) {
        let snapshot = open_change(CHECK, &reader, &change);
        let target = target(CHECK, &snapshot);
        let text = snapshot
            .patch
            .files
            .iter()
            .filter(|file| file.content == ContentKind::Text && file.kind != ChangeKind::Deleted)
            .find_map(|file| file.new_path.as_ref()?.utf8().ok());
        if let Some(path) = text {
            reader
                .source(target, path, &target.head, Cancellation::default())
                .unwrap_or_else(|e| fail(CHECK, reason(&e)));
        }
    }
    if let Some(trail) = live_trail() {
        let address = TrailAddress::parse(&trail).unwrap_or_else(|e| fail(CHECK, reason(&e)));
        reader
            .choices(&address, Cancellation::default())
            .unwrap_or_else(|e| fail(CHECK, reason(&e)));
    }
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap_or_default();
    if read("routes").lines().count() == 0 {
        fail(CHECK, "the recording wrappers saw no API reads");
    }
    let hits: BTreeSet<String> = read("hits")
        .lines()
        .filter_map(|line| line.rsplit_once('\t'))
        .map(|(route, header)| {
            format!(
                "{} on {}",
                header.trim_end_matches(':').to_ascii_lowercase(),
                route_template(route)
            )
        })
        .collect();
    if !hits.is_empty() {
        fail(CHECK, hits.into_iter().collect::<Vec<_>>().join(", "));
    }
}
