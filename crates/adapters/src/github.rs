//! gh CLI transport: fixed host and account, capped pagination, immutable PR snapshots that stay coherent.
pub(crate) mod attachments;
mod blob;
mod budget;
mod capture;
pub(crate) mod description;
mod pinned;
mod placement;
pub(crate) mod scope;

use crate::{
    AdapterError, Result,
    check_collection::{nonempty, read_rows},
    error::{read_failure, sentence_end},
    process::{ProcessOutput, ProcessRequest, Runner, stderr_excerpt},
    provider::{Blame, ReviewProvider, ReviewRemote, SendOutcome, Span},
};
use diffz_core::{
    domain::*,
    patch::{OMITTED_TEXT, ParseLimits, parse_patch},
    provider::{Cancellation, ReviewRules},
    review::PreparedReview,
    revisions::BlobRead,
    source_link::encode,
};
use serde::Serialize;
use serde_json::{Value, value::RawValue};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrAddress {
    pub host: String,
    pub owner: String,
    pub repo: String,
    pub number: u64,
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && s.len() <= 100
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
impl PrAddress {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.starts_with("https://") {
            if value.split('/').any(|p| p == ".." || p == ".") {
                return Err("relative URL segments are not accepted as a PR identity".into());
            }
            let u = url::Url::parse(value)
                .map_err(|_| AdapterError::Message("invalid PR URL".into()))?;
            if !u.username().is_empty()
                || u.password().is_some()
                || u.port().is_some()
                || u.query().is_some()
            {
                return Err(
                    "credentials, ports, and query strings are not allowed in a PR URL".into(),
                );
            }
            let host = u
                .host_str()
                .ok_or("PR URL has no host")?
                .to_ascii_lowercase();
            let parts: Vec<&str> = u.path().trim_end_matches('/').split('/').skip(1).collect();
            if parts.len() < 4
                || parts.len() > 5
                || parts[2] != "pull"
                || parts
                    .get(4)
                    .is_some_and(|p| !matches!(*p, "files" | "commits"))
            {
                return Err("the URL must look like https://HOST/OWNER/REPO/pull/NUMBER".into());
            }
            Self::checked(host, parts[0], parts[1], parts[3])
        } else {
            let (slug, n) = value.split_once('#').ok_or(
                "pass an owner/repo#number or a full PR URL; a bare number alone is ambiguous",
            )?;
            let (o, r) = slug.split_once('/').ok_or("expected owner/repo#number")?;
            Self::checked("github.com".into(), o, r, n)
        }
    }
    fn checked(host: String, owner: &str, repo: &str, n: &str) -> Result<Self> {
        if !identifier(owner) || !identifier(repo) || !n.bytes().all(|c| c.is_ascii_digit()) {
            return Err("bad repository identity, or a bad PR number".into());
        }
        let number = n
            .parse::<u64>()
            .map_err(|_| AdapterError::Message("invalid PR number".into()))?;
        if number == 0 {
            return Err("PR number must be positive".into());
        }
        Ok(Self {
            host,
            owner: owner.into(),
            repo: repo.into(),
            number,
        })
    }
    pub fn from_target(t: &RemoteTarget) -> Self {
        Self {
            host: t.repository.host.clone(),
            owner: t.repository.owner.clone(),
            repo: t.repository.name.clone(),
            number: t.pr,
        }
    }
    pub fn root(&self) -> String {
        format!("repos/{}/{}/pulls/{}", self.owner, self.repo, self.number)
    }
}
/// What a GitHub address names: a pull request, or a read-only compare of two refs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GithubTarget {
    Pr(PrAddress),
    Compare(CompareAddress),
}
impl GithubTarget {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        let compare = value.starts_with("https://")
            && url::Url::parse(value)
                .ok()
                .and_then(|u| u.path_segments()?.nth(2).map(|p| p == "compare"))
                == Some(true);
        if compare {
            CompareAddress::parse(value).map(Self::Compare)
        } else {
            PrAddress::parse(value).map(Self::Pr)
        }
    }
}
/// `https://HOST/OWNER/REPO/compare/BASE...HEAD`; `BASE..HEAD` asks for a direct comparison.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareAddress {
    pub host: String,
    pub owner: String,
    pub repo: String,
    pub refs: CompareRefs,
}
impl CompareAddress {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        if value.split('/').any(|p| p == ".." || p == ".") {
            return Err("relative URL segments are not accepted as a compare identity".into());
        }
        let u = url::Url::parse(value)
            .map_err(|_| AdapterError::Message("invalid compare URL".into()))?;
        if u.scheme() != "https"
            || !u.username().is_empty()
            || u.password().is_some()
            || u.port().is_some()
            // GitHub's own compare page appends view toggles; nothing else belongs in the address.
            || u.query_pairs().any(|(k, v)| {
                !matches!(
                    (&*k, &*v),
                    ("expand", "1") | ("diff", "split" | "unified") | ("w", "1")
                )
            })
        {
            return Err(
                "a compare URL must be HTTPS, without credentials, ports, or query strings".into(),
            );
        }
        let host = u
            .host_str()
            .ok_or("compare URL has no host")?
            .to_ascii_lowercase();
        let parts: Vec<&str> = u
            .path()
            .trim_end_matches('/')
            .splitn(5, '/')
            .skip(1)
            .collect();
        if parts.len() != 4
            || parts[2] != "compare"
            || !identifier(parts[0])
            || !identifier(parts[1])
        {
            return Err(
                "the URL must look like https://HOST/OWNER/REPO/compare/BASE...HEAD".into(),
            );
        }
        let range = decode_path(parts[3])?;
        let (base, head, direct) = match range.split_once("...") {
            Some((base, head)) => (base, head, false),
            None => {
                let (base, head) = range
                    .split_once("..")
                    .ok_or("a compare needs two refs: BASE...HEAD, or BASE..HEAD")?;
                (base, head, true)
            }
        };
        // A head may be `owner:ref` for a fork of the same network, and so may a base.
        for side in [base, head] {
            let name = side.split_once(':').map_or(
                side,
                |(owner, name)| {
                    if identifier(owner) { name } else { "" }
                },
            );
            if !ref_name(name) {
                return Err("the compare names a ref that Git cannot use".into());
            }
        }
        Ok(Self {
            host,
            owner: parts[0].into(),
            repo: parts[1].into(),
            refs: CompareRefs {
                base: base.into(),
                head: head.into(),
                direct,
            },
        })
    }
}
/// Checks the rules `git check-ref-format` applies, plus the `:` this crate uses for `owner:ref`.
pub(crate) fn ref_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with(['-', '/', '.'])
        && !s.ends_with(['/', '.'])
        && !s.ends_with(".lock")
        && !s.contains("..")
        && !s.contains("//")
        && !s.contains("@{")
        && !s.contains("/.")
        && !s
            .bytes()
            .any(|b| b <= b' ' || b == 0x7f || b"~^:?*[\\".contains(&b))
}
/// Decodes `%XX` in a URL path; refs such as `release%2F1.0` name branches with slashes.
pub(crate) fn decode_path(s: &str) -> Result<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or("invalid percent-encoding in the URL")?;
            out.push(hex);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "the URL is not valid UTF-8 once decoded".into())
}
#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: String,
    pub body: Vec<u8>,
}
pub fn decode_http(bytes: &[u8]) -> Result<HttpResponse> {
    // Stop at the first separator. With LF headers, a CRLF pair can be part of the blob.
    let at = bytes
        .windows(2)
        .enumerate()
        .find_map(|(i, w)| (w == b"\n\n" || bytes[i..].starts_with(b"\r\n\r\n")).then_some(i))
        .ok_or("no HTTP headers in the gh output could be parsed")?;
    let skip = if bytes[at] == b'\r' { 4 } else { 2 };
    let headers = std::str::from_utf8(&bytes[..at])
        .map_err(|_| AdapterError::Message("invalid HTTP header encoding".into()))?;
    let mut first = headers
        .lines()
        .next()
        .ok_or("missing HTTP status")?
        .split_whitespace();
    if !first.next().unwrap_or_default().starts_with("HTTP/") {
        return Err("gh did not print an HTTP response".into());
    }
    let status = first
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|s| (100..600).contains(s))
        .ok_or("invalid HTTP status")?;
    // Proxy and interim headers get skipped here instead of being parsed as the response body.
    if status < 200 {
        return decode_http(&bytes[at + skip..]);
    }
    Ok(HttpResponse {
        status,
        headers: headers.into(),
        body: bytes[at + skip..].to_vec(),
    })
}
/// Explains a CLI run without a parseable response, including what the tool itself reported.
pub(crate) fn incomplete_http(tool: &str, output: &ProcessOutput) -> AdapterError {
    let exit = output
        .status
        .code()
        .map(|code| format!(" (exit {code})"))
        .unwrap_or_default();
    let said = stderr_excerpt(&output.stderr)
        .map(|e| format!(" {tool} reported: {e}{}", sentence_end(&e)))
        .unwrap_or_default();
    AdapterError::Message(format!(
        "{tool} exited before a full HTTP response arrived{exit}.{said} Verify that {tool} auth status covers this host."
    ))
}
/// Percent-encode repo paths so they fit inside a URL.
pub fn encode_path(path: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/');
        if unreserved {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}
fn text<'a>(v: &'a Value, path: &str) -> Result<&'a str> {
    v.pointer(path)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("GitHub response is missing {path}").into())
}
fn oid(v: &Value, path: &str) -> Result<String> {
    let s = text(v, path)?;
    if !matches!(s.len(), 40 | 64) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("the object ID GitHub sent is not valid".into());
    }
    Ok(s.to_ascii_lowercase())
}
fn number(v: &Value, path: &str) -> Result<u64> {
    v.pointer(path)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("GitHub response is missing {path}").into())
}

const ACCEPT_DIFF: &str = "Accept: application/vnd.github.diff";

#[derive(Clone)]
pub struct GithubReader {
    program: PathBuf,
    budget: Arc<budget::Budget>,
}
impl GithubReader {
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            budget: Default::default(),
        }
    }
    pub fn program(&self) -> &std::path::Path {
        &self.program
    }
    fn request(
        &self,
        host: &str,
        endpoint: &str,
        method: &str,
        body: Option<&Value>,
        accept: &str,
        cancel: Cancellation,
    ) -> Result<HttpResponse> {
        let mut r = self.api_command(host, endpoint, method, accept)?;
        if let Some(body) = body {
            r.args.extend(["--input".into(), "-".into()]);
            r.stdin = serde_json::to_vec(body)?;
        }
        let permit = self
            .budget
            .acquire(host, endpoint, &cancel, &mut r.deadline)?;
        let output = Runner::run(r, cancel)?;
        let response = decode_http(&output.stdout).map_err(|_| {
            // A failed metadata request can echo the unfiltered description on stderr.
            if endpoint.contains("/pulls/")
                && endpoint
                    .rsplit('/')
                    .next()
                    .is_some_and(|id| id.parse::<u64>().is_ok())
            {
                let representation = if accept == ACCEPT_DIFF {
                    "diff"
                } else {
                    "metadata"
                };
                AdapterError::Message(format!("GitHub pull request {representation} unavailable."))
            } else {
                incomplete_http("gh", &output)
            }
        })?;
        let limits = permit.observe(&response);
        if method == "GET" || endpoint == "graphql" {
            limits?;
        }
        Ok(response)
    }
    fn api_command(
        &self,
        host: &str,
        endpoint: &str,
        method: &str,
        accept: &str,
    ) -> Result<ProcessRequest> {
        // Every endpoint is built from a validated identity plus numeric IDs; no call site passes a remote link.
        if endpoint.starts_with('-') || endpoint.starts_with('/') || endpoint.contains("://") {
            return Err("invalid relative GitHub API endpoint".into());
        }
        let mut r = ProcessRequest::github(self.program.clone(), host).args([
            "api",
            "--hostname",
            host,
            "--include",
            "--method",
            method,
            "-H",
            accept,
            "-H",
            "X-GitHub-Api-Version: 2026-03-10",
            endpoint,
        ]);
        r.deadline = Duration::from_secs(60);
        Ok(r)
    }
    pub fn source(
        &self,
        t: &RemoteTarget,
        path: &str,
        revision: &str,
        cancel: Cancellation,
    ) -> Result<Vec<u8>> {
        let endpoint = format!(
            "repos/{}/{}/contents/{}?ref={}",
            t.repository.owner,
            t.repository.name,
            encode_path(path),
            encode_path(revision)
        );
        let r = self.request(
            &t.repository.host,
            &endpoint,
            "GET",
            None,
            "Accept: application/vnd.github.raw+json",
            cancel,
        )?;
        if r.status != 200 {
            return Err(format!("Source read returned HTTP {}", r.status).into());
        }
        Ok(r.body)
    }
    pub fn get_json(&self, host: &str, endpoint: &str, cancel: Cancellation) -> Result<Value> {
        let r = self.request(
            host,
            endpoint,
            "GET",
            None,
            "Accept: application/vnd.github+json",
            cancel,
        )?;
        if r.status != 200 {
            return Err(format!(
                "GitHub read failed with HTTP {}; no credentials or content were logged",
                r.status
            )
            .into());
        }
        Ok(serde_json::from_slice(&r.body)?)
    }
    pub fn pages(&self, host: &str, endpoint: &str, cancel: Cancellation) -> Result<Vec<Value>> {
        let mut all = vec![];
        let mut bytes = 0;
        for page in 1..=100 {
            let sep = if endpoint.contains('?') { "&" } else { "?" };
            let value = self.get_json(
                host,
                &format!("{endpoint}{sep}per_page=100&page={page}"),
                cancel.clone(),
            )?;
            bytes += serde_json::to_vec(&value)?.len();
            if bytes > 64 * 1024 * 1024 {
                return Err(
                    "paged GitHub data passed 64 MiB, so completeness is not guaranteed".into(),
                );
            }
            let items = value.as_array().ok_or("expected GitHub array page")?;
            let done = items.len() < 100;
            all.extend(items.iter().cloned());
            if done {
                return Ok(all);
            }
        }
        Err("GitHub pagination limit reached; truncated responses are never accepted".into())
    }
    pub fn account(&self, host: &str, cancel: Cancellation) -> Result<String> {
        Ok(text(&self.get_json(host, "user", cancel)?, "/login")?.into())
    }
    pub fn metadata(&self, a: &PrAddress, cancel: Cancellation) -> Result<Value> {
        self.get_json(&a.host, &a.root(), cancel)
    }
    pub fn reviews(&self, t: &RemoteTarget, cancel: Cancellation) -> Result<Vec<Value>> {
        let a = PrAddress::from_target(t);
        self.pages(&a.host, &format!("{}/reviews", a.root()), cancel)
    }
    pub fn review_comments(
        &self,
        t: &RemoteTarget,
        id: u64,
        cancel: Cancellation,
    ) -> Result<Vec<Value>> {
        let a = PrAddress::from_target(t);
        self.pages(
            &a.host,
            &format!("{}/reviews/{id}/comments", a.root()),
            cancel,
        )
    }
    pub fn current_target(&self, t: &RemoteTarget, cancel: Cancellation) -> Result<RemoteTarget> {
        let a = PrAddress::from_target(t);
        let account = self.account(&a.host, cancel.clone())?;
        let meta = self.metadata(&a, cancel.clone())?;
        if number(&meta, "/number")? != a.number {
            return Err("GitHub returned another pull request".into());
        }
        let base = oid(&meta, "/base/sha")?;
        let head = oid(&meta, "/head/sha")?;
        let comparison = self.get_json(
            &a.host,
            &format!("repos/{}/{}/compare/{base}...{head}", a.owner, a.repo),
            cancel.clone(),
        )?;
        let mut target = target(
            &a,
            &meta,
            account,
            oid(&comparison, "/merge_base_commit/sha")?,
        )?;
        target.pending_review = self
            .reviews(&target, cancel)?
            .iter()
            .any(|r| r["state"] == "PENDING" && r["user"]["login"] == target.account);
        Ok(target)
    }
    fn named_pages(
        &self,
        host: &str,
        endpoint: &str,
        field: &str,
        cancel: Cancellation,
    ) -> Result<Vec<Value>> {
        let mut all = Vec::new();
        let mut bytes = 0;
        for page in 1..=10 {
            let sep = if endpoint.contains('?') { "&" } else { "?" };
            let mut v = self.get_json(
                host,
                &format!("{endpoint}{sep}per_page=100&page={page}"),
                cancel.clone(),
            )?;
            bytes += serde_json::to_vec(&v)?.len();
            if bytes > 16 * 1024 * 1024 {
                return Err("check metadata exceeds 16 MiB".into());
            }
            let rows = v
                .get_mut(field)
                .and_then(Value::as_array_mut)
                .ok_or("missing check metadata collection")?;
            let last = rows.len() < 100;
            all.append(rows);
            if last {
                return Ok(all);
            }
        }
        Err("check metadata exceeds 1,000 entries".into())
    }
    fn snapshot_details(
        &self,
        a: &PrAddress,
        base: &str,
        base_is_parent: bool,
        head: &str,
        cancel: &Cancellation,
    ) -> (Result<String>, diffz_core::review_details::Overview) {
        use diffz_core::review_details::*;
        let mut overview = Overview {
            captured_at: Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
            ),
            ..Default::default()
        };
        let repo = format!("repos/{}/{}", a.owner, a.repo);
        let (merge_base, checks) = std::thread::scope(|s| {
            let compare = (!base_is_parent).then(|| {
                s.spawn(|| {
                    self.get_json(
                        &a.host,
                        &format!("{repo}/compare/{base}...{head}"),
                        cancel.clone(),
                    )
                    .and_then(|data| oid(&data, "/merge_base_commit/sha"))
                })
            });
            let checks = [
                (
                    "Check",
                    format!("{repo}/commits/{head}/check-runs"),
                    "check_runs",
                ),
                (
                    "Workflow",
                    format!("{repo}/actions/runs?head_sha={head}"),
                    "workflow_runs",
                ),
                (
                    "Status",
                    format!("{repo}/commits/{head}/status"),
                    "statuses",
                ),
            ]
            .map(|(kind, endpoint, field)| {
                let rows =
                    s.spawn(move || self.named_pages(&a.host, &endpoint, field, cancel.clone()));
                (kind, rows)
            })
            .map(|(kind, rows)| (kind, joined(rows)));
            (
                compare.map(joined).unwrap_or_else(|| Ok(base.to_owned())),
                checks,
            )
        });
        overview.check_collection = Some(CheckCollection::Complete);
        for (kind, rows) in checks {
            let checks = read_rows(&mut overview, &format!("{kind} metadata"), rows, |row| {
                check_row(row, kind)
            });
            overview.checks.extend(checks);
        }
        (merge_base, overview)
    }
    pub fn snapshot(&self, a: &PrAddress, cancel: Cancellation) -> Result<Snapshot> {
        self.snapshot_with_previous(a, cancel, None, false)
    }

    fn snapshot_with_previous(
        &self,
        a: &PrAddress,
        cancel: Cancellation,
        saved: Option<pinned::Saved>,
        progressive: bool,
    ) -> Result<Snapshot> {
        let mut account = String::new();
        let root = a.root();
        let issue_comments = format!("repos/{}/{}/issues/{}/comments", a.owner, a.repo, a.number);
        // A saved head is only a scheduling hint. Check the viewer, PR and
        // complete file list together while refreshing the SHA-bound checks.
        let mut checks = None;
        let mut first = if let Some(pinned::Saved {
            prior,
            patch,
            single_parent,
        }) = saved
        {
            let reader = self.clone();
            let address = a.clone();
            let head = prior.head.clone();
            let base = prior.target_tip.clone();
            let token = cancel.clone();
            let slot = Arc::new(diffz_core::review_details::PendingChecks::default());
            let output = slot.clone();
            // The worker owns only the pinned identity, never the saved patch.
            let worker = std::thread::Builder::new().spawn(move || {
                let result = std::panic::catch_unwind(|| {
                    reader
                        .snapshot_details(&address, &base, true, &head, &token)
                        .1
                })
                .unwrap_or_else(|_| incomplete_checks("GitHub check reads stopped unexpectedly."));
                output.finish(result);
            })?;
            // The parents of a commit cannot change under its object ID.
            // Still read the live viewer, refs, file listing and discussion.
            let query = if single_parent {
                capture::Query::CloseWithFiles
            } else {
                capture::Query::Reopen
            };
            let mut live = self.capture(a, query, cancel.clone());
            if single_parent
                && let Some(current) = &mut live
                && !current.received_commits
                && current.matches_target(&prior)
            {
                current.base_is_parent = true;
                current.single_commit = true;
            }
            let same = live
                .as_ref()
                .filter(|c| c.base_is_parent && c.matches_target(&prior));
            let verified =
                same.filter(|c| c.can_pin() && pinned::matches_files(&patch, &c.metadata));
            if let Some(current) = verified
                && progressive
                && slot.get().is_none()
            {
                let mut overview = incomplete_checks(
                    "Checks were still loading when this review was saved. Reload it for current results.",
                );
                overview.pending_checks = Some(slot);
                return pinned_snapshot(a, &current.metadata, prior, patch, overview);
            }
            worker
                .join()
                .map_err(|_| "GitHub check reads stopped unexpectedly")?;
            if same.is_some() {
                let details = Arc::into_inner(slot)
                    .and_then(|s| s.into_inner())
                    .ok_or("Missing GitHub check results")?;
                if let Some(current) = verified {
                    return pinned_snapshot(a, &current.metadata, prior, patch, details);
                }
                checks = Some((Ok(prior.target_tip), details));
            }
            live
        } else {
            self.capture(a, capture::Query::Open, cancel.clone())
        };
        for attempt in 0..3 {
            // Every PR-number read must follow the opening identity check.
            // Retry with full REST lists after an inconsistent capture.
            let opening = first.take();
            let cached_checks = checks.take();
            // The check collections belong to the pinned head. If we need
            // the PR diff after all, keep them for this attempt only.
            let earlier_details = if let Some(start) = opening.as_ref().filter(|c| c.can_pin()) {
                let base = oid(&start.metadata, "/base/sha")?;
                let head = oid(&start.metadata, "/head/sha")?;
                let (pinned, details) = std::thread::scope(|s| {
                    let pinned = s.spawn(|| self.pinned_patch(a, start, &cancel));
                    let details = cached_checks
                        .unwrap_or_else(|| self.snapshot_details(a, &base, true, &head, &cancel));
                    (joined(pinned), details)
                });
                if let Some((patch, end)) = pinned? {
                    let remote = target(a, &start.metadata, end.account, details.0?)?;
                    return pinned_snapshot(a, &end.metadata, remote, patch, details.1);
                }
                Some(details)
            } else {
                cached_checks
            };
            let batched = opening.is_some();
            let base_is_parent = opening.as_ref().is_some_and(|c| c.base_is_parent);
            let no_reviews = opening.as_ref().is_some_and(|c| c.no_reviews);
            let before = if let Some(capture) = opening {
                account = capture.account;
                capture.metadata
            } else {
                self.metadata(a, cancel.clone())?
            };
            let base = oid(&before, "/base/sha")?;
            let head = oid(&before, "/head/sha")?;
            // The counts can be absent on older hosts. Only skip a list
            // for an explicit zero, and verify that zero again at the end.
            let no_threads = attempt == 0 && before["review_comments"].as_u64() == Some(0);
            let no_conversation = attempt == 0 && before["comments"].as_u64() == Some(0);
            let (first_account, raw, files, comments, reviews, conversation) =
                std::thread::scope(|s| {
                    let account = (attempt == 0 && !batched)
                        .then(|| s.spawn(|| self.account(&a.host, cancel.clone())));
                    let raw = s.spawn(|| {
                        self.request(&a.host, &root, "GET", None, ACCEPT_DIFF, cancel.clone())
                    });
                    let files =
                        s.spawn(|| self.pages(&a.host, &format!("{root}/files"), cancel.clone()));
                    let comments = (!no_threads).then(|| {
                        s.spawn(|| self.pages(&a.host, &format!("{root}/comments"), cancel.clone()))
                    });
                    let reviews = (!no_reviews).then(|| {
                        s.spawn(|| self.pages(&a.host, &format!("{root}/reviews"), cancel.clone()))
                    });
                    let conversation = (!no_conversation)
                        .then(|| s.spawn(|| self.pages(&a.host, &issue_comments, cancel.clone())));
                    (
                        account.map(joined),
                        joined(raw),
                        joined(files),
                        comments.map(joined),
                        reviews.map(joined).unwrap_or_else(|| Ok(Vec::new())),
                        conversation.map(joined).unwrap_or_else(|| Ok(Vec::new())),
                    )
                });
            if let Some(first_account) = first_account {
                account = first_account?;
            }
            let files = files?;
            let raw = raw?;
            let reviews = reviews?;
            let pending = reviews
                .iter()
                .any(|r| r["state"] == "PENDING" && r["user"]["login"] == account);
            // A pending review can have private comments outside the public count.
            let comments = match comments {
                Some(result) => result?,
                None if pending => {
                    self.pages(&a.host, &format!("{root}/comments"), cancel.clone())?
                }
                None => Vec::new(),
            };
            // All PR-number reads are complete. The remaining details use
            // pinned SHAs, so overlap them with the closing identity checks.
            let ((merge_base, mut overview), closing) = std::thread::scope(|s| {
                let closing = s.spawn(|| self.close_capture(a, batched, &cancel));
                let details = earlier_details.unwrap_or_else(|| {
                    self.snapshot_details(a, &base, base_is_parent, &head, &cancel)
                });
                (details, joined(closing))
            });
            let closing = closing?;
            let after = closing.metadata;
            if closing.account != account {
                return Err("the GitHub account changed while the snapshot was captured".into());
            }
            if base != oid(&after, "/base/sha")?
                || head != oid(&after, "/head/sha")?
                || before["base"]["repo"]["id"] != after["base"]["repo"]["id"]
                || (no_reviews && !closing.no_reviews)
                || (no_threads && !pending && after["review_comments"].as_u64() != Some(0))
                || (no_conversation && after["comments"].as_u64() != Some(0))
            {
                continue;
            }
            use diffz_core::review_details::ConversationComment;
            match conversation {
                Ok(rows) => {
                    overview.conversation = rows
                        .iter()
                        .filter_map(|v| {
                            Some(ConversationComment {
                                id: v["id"].as_u64()?,
                                author: v["user"]["login"].as_str()?.into(),
                                body: v["body"].as_str()?.into(),
                                created_at: v["created_at"].as_str().map(Into::into),
                            })
                        })
                        .collect()
                }
                Err(e) => overview.notices.push(read_failure("Conversation", e)),
            }
            let mut remote = target(a, &before, account.clone(), merge_base?)?;
            let from_files = raw.status == 406;
            let body = match raw.status {
                200 => raw.body,
                // The unified diff stops at 300 files on GitHub; hunks stay available per file.
                406 => patch_from_files(&files),
                status => {
                    return Err(format!(
                        "GitHub diff failed (HTTP {status}); the existing session stays as is"
                    )
                    .into());
                }
            };
            let patch = parse_patch(&body, ParseLimits::default())?;
            drop(body);
            remote.pending_review = pending;
            let listing = blob::unique_entries(&patch.files, &files);
            let threads = placement::checked_threads(&comments, &patch, &listing, from_files)?;
            let mut s = captured_snapshot(a, &after, remote, patch, threads, overview)?;
            blob::match_images(&mut s, &listing, from_files);
            if from_files {
                let omitted = files
                    .iter()
                    .filter(|f| f["patch"].is_null() && f["changes"].as_u64().unwrap_or(0) > 0)
                    .count();
                s.warnings.push(format!(
                    "GitHub serves no unified diff past 300 files. This review then comes via the per-file endpoint, and GitHub had already omitted the text for {omitted} of those files."
                ));
            }
            s.overview.decision = diffz_core::review_details::review_decision(
                reviews
                    .iter()
                    .filter_map(|r| Some((r["user"]["login"].as_str()?, r["state"].as_str()?))),
            );
            s.overview
                .conversation
                .extend(reviews.iter().filter_map(|v| {
                    let body = v["body"].as_str().filter(|body| !body.trim().is_empty())?;
                    Some(diffz_core::review_details::ConversationComment {
                        id: v["id"].as_u64()?,
                        author: v["user"]["login"].as_str()?.into(),
                        body: body.into(),
                        created_at: v["submitted_at"].as_str().map(Into::into),
                    })
                }));
            let expected = number(&after, "/changed_files")? as usize;
            if expected != files.len() || expected != s.patch.files.len() {
                s.warnings.push(format!(
                    "coverage disagreement: metadata {expected}, file count {}, patch count {}",
                    files.len(),
                    s.patch.files.len()
                ));
            }
            let expected_paths: std::collections::BTreeSet<String> = files
                .iter()
                .filter_map(|f| f["filename"].as_str().map(str::to_owned))
                .collect();
            let actual_paths: std::collections::BTreeSet<String> = s
                .patch
                .files
                .iter()
                .filter_map(|f| f.path().utf8().ok().map(str::to_owned))
                .collect();
            if expected_paths != actual_paths {
                s.warnings.push(
                    "file paths from the provider disagree with the canonical patch paths".into(),
                )
            }
            // Binary and mode-only files are fine; the coverage warning covers missing text patches only.
            for f in &files {
                if f["patch"].is_null() && f["changes"].as_u64().unwrap_or(0) > 0 {
                    let name = f["filename"].as_str().unwrap_or_default();
                    let captured = s.patch.files.iter().any(|p| {
                        p.path().utf8().ok() == Some(name)
                            && (!p.hunks.is_empty()
                                || p.content != diffz_core::patch::ContentKind::Text)
                    });
                    if !captured {
                        s.warnings.push(format!("provider omitted text for {name}"));
                    }
                }
            }
            return Ok(s);
        }
        Err(
            "the PR moved throughout the snapshot attempt; the old session and its drafts are kept"
                .into(),
        )
    }
}
fn incomplete_checks(message: &str) -> diffz_core::review_details::Overview {
    use diffz_core::review_details::{CheckCollection, Overview, ReviewNotice};
    Overview {
        check_collection: Some(CheckCollection::Incomplete),
        captured_at: Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        ),
        notices: vec![ReviewNotice::Fact(message.into())],
        ..Default::default()
    }
}

// Only an exact, single-parent capture can establish or renew this proof.
// The snapshot ID binds the repository, PR, viewer, both refs and patch.
fn pinned_snapshot(
    a: &PrAddress,
    after: &Value,
    remote: RemoteTarget,
    patch: diffz_core::patch::PatchReport,
    overview: diffz_core::review_details::Overview,
) -> Result<Snapshot> {
    let mut snapshot = captured_snapshot(a, after, remote, patch, Vec::new(), overview)?;
    snapshot.overview.github_single_parent = Some(snapshot.id.clone());
    Ok(snapshot)
}

fn captured_snapshot(
    a: &PrAddress,
    after: &Value,
    mut remote: RemoteTarget,
    patch: diffz_core::patch::PatchReport,
    threads: Vec<ThreadComment>,
    mut overview: diffz_core::review_details::Overview,
) -> Result<Snapshot> {
    remote.open = after["state"] == "open";
    remote.draft = after["draft"] == true;
    remote.merged = is_merged(after);
    let title = format!(
        "{} · {}/{} #{}",
        text(after, "/title")?,
        a.owner,
        a.repo,
        a.number
    );
    let mut snapshot = Snapshot::new(title, patch, Some(remote), threads);
    overview.github_public = after["github_public"] == true;
    overview.description = after["body"].as_str().map(description::for_storage);
    overview.author = after["user"]["login"].as_str().map(str::to_owned);
    snapshot.overview = overview;
    Ok(snapshot)
}

/// A compare is read-only: it has no PR, account, or reviews, only two resolved commits.
impl GithubReader {
    pub fn compare(&self, a: &CompareAddress, cancel: Cancellation) -> Result<Snapshot> {
        let repo = format!("repos/{}/{}", a.owner, a.repo);
        let range = |base: &str, head: &str| {
            let refs = |r: &str| encode_path(r).replace('/', "%2F");
            format!("{repo}/compare/{}...{}", refs(base), refs(head))
        };
        // Refs move, so resolve them once here and pin every later read to those commits.
        let (meta, named) = std::thread::scope(|s| {
            let meta = s.spawn(|| self.get_json(&a.host, &repo, cancel.clone()));
            let named = self.get_json(&a.host, &range(&a.refs.base, &a.refs.head), cancel.clone());
            (joined(meta), named)
        });
        let (meta, named) = (meta?, named?);
        let owner = text(&meta, "/owner/login")?;
        let name = text(&meta, "/name")?;
        if !owner.eq_ignore_ascii_case(&a.owner) || !name.eq_ignore_ascii_case(&a.repo) {
            return Err(
                "the repository moved to another identity; open the compare at its canonical URL"
                    .into(),
            );
        }
        let base = oid(&named, "/base_commit/sha")?;
        let merge_base = oid(&named, "/merge_base_commit/sha")?;
        if a.refs.direct && merge_base != base {
            return Err(
                "GitHub's API compares against the merge base only, and BASE is not an ancestor of HEAD here, so BASE..HEAD would differ; use BASE...HEAD"
                    .into(),
            );
        }
        // GitHub lists the newest commits, so the last one is the head; none means the head is behind the base.
        let commits = named["commits"]
            .as_array()
            .ok_or("GitHub's compare response is missing its commit list")?;
        let head = match (named["total_commits"].as_u64(), commits.last()) {
            (Some(0), _) => merge_base.clone(),
            (_, Some(last)) => oid(last, "/sha")?,
            _ => return Err("GitHub's compare response has no commits to pin the head to".into()),
        };
        let pinned = range(&base, &head);
        let raw = self.request(&a.host, &pinned, "GET", None, ACCEPT_DIFF, cancel.clone())?;
        let files = named["files"].as_array().cloned().unwrap_or_default();
        let from_files = raw.status == 406;
        let body = match raw.status {
            200 => raw.body,
            406 => patch_from_files(&files),
            status => {
                return Err(format!("GitHub compare diff failed (HTTP {status})").into());
            }
        };
        let patch = parse_patch(&body, ParseLimits::default())?;
        drop(body);
        let remote = RemoteTarget {
            provider: ProviderId::GITHUB,
            repository: RepositoryKey {
                host: a.host.clone(),
                id: number(&meta, "/id")?,
                owner: owner.into(),
                name: name.into(),
            },
            account: String::new(),
            pr: 0,
            target_tip: base,
            comparison_base: merge_base,
            head,
            open: true,
            draft: false,
            merged: false,
            pending_review: false,
            compare: Some(a.refs.clone()),
            entire: None,
        };
        let label = a.refs.label();
        let mut s = Snapshot::with_origin(
            format!("{owner}/{name}  {label}"),
            patch,
            Some(remote),
            vec![],
            format!("github-compare:{}/{owner}/{name}:{label}", a.host),
        );
        // Both caps are GitHub's: 300 files and 250 commits per compare response.
        let capped = files.len() >= 300;
        if from_files {
            let omitted = files
                .iter()
                .filter(|f| f["patch"].is_null() && f["changes"].as_u64().unwrap_or(0) > 0)
                .count();
            s.warnings.push(format!(
                "GitHub refused the unified diff for this compare, so it comes from the per-file listing. That stops at 300 files, and GitHub had already omitted the text for {omitted} of those files."
            ));
        } else if (capped && s.patch.files.len() < files.len())
            || (!capped && s.patch.files.len() != files.len())
        {
            s.warnings.push(format!(
                "coverage disagreement: file listing {}, patch count {}",
                files.len(),
                s.patch.files.len()
            ));
        }
        for f in &files {
            if f["patch"].is_null() && f["changes"].as_u64().unwrap_or(0) > 0 {
                let name = f["filename"].as_str().unwrap_or_default();
                let captured = s.patch.files.iter().any(|p| {
                    p.path().utf8().ok() == Some(name)
                        && (!p.hunks.is_empty()
                            || p.content != diffz_core::patch::ContentKind::Text)
                });
                if !captured {
                    s.warnings.push(format!("provider omitted text for {name}"));
                }
            }
        }
        let total = named["total_commits"].as_u64().unwrap_or(0) as usize;
        if total > commits.len() {
            s.warnings.push(format!(
                "GitHub lists only the newest {} of this compare's {total} commits; the diff still covers all of them.",
                commits.len()
            ));
        }
        s.overview.description = Some(
            commits
                .iter()
                .map(|c| {
                    let sha = c["sha"].as_str().unwrap_or_default();
                    let subject = c["commit"]["message"]
                        .as_str()
                        .and_then(|m| m.lines().next())
                        .unwrap_or_default();
                    format!("- `{}` {subject}\n", &sha[..sha.len().min(7)])
                })
                .collect(),
        );
        s.overview.captured_at = Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        );
        Ok(s)
    }
    /// The release tags on a compare's range and what each changed since the one before.
    /// Read after the compare opens, since a long range takes many more requests.
    pub fn releases(
        &self,
        t: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<(Vec<diffz_core::review_details::Release>, Vec<String>)> {
        use crate::releases::{TAG_PAGES, bounded, folded_warning, members, steps};
        use diffz_core::review_details::{Release, ReleaseFile};
        let refs = t.compare.as_ref().ok_or("only a compare has releases")?;
        let (base, head, target) = (t.target_tip.as_str(), t.head.as_str(), &t.repository);
        let (host, repo) = (
            &target.host,
            format!("repos/{}/{}", target.owner, target.name),
        );
        let mut warnings = vec![];
        let (compare, tags, notes) = std::thread::scope(|s| {
            let tags = s.spawn(|| {
                let mut tags = vec![];
                for page in 1..=TAG_PAGES {
                    let v = self.get_json(
                        host,
                        &format!("{repo}/tags?per_page=100&page={page}"),
                        cancel.clone(),
                    )?;
                    let rows = v.as_array().ok_or("expected GitHub array page")?;
                    for t in rows {
                        // A tag on a tree or blob, such as git's junio-gpg-pub, names no commit.
                        if let Ok(sha) = oid(t, "/commit/sha") {
                            tags.push((text(t, "/name")?.to_owned(), sha));
                        }
                    }
                    if rows.len() < 100 {
                        return Ok((tags, false));
                    }
                }
                Ok::<_, AdapterError>((tags, true))
            });
            // One page of the newest releases; older tags keep their link but show no notes.
            let notes = s.spawn(|| {
                self.get_json(
                    host,
                    &format!("{repo}/releases?per_page=100"),
                    cancel.clone(),
                )
            });
            let compare = self.get_json(
                host,
                &format!("{repo}/compare/{base}...{head}"),
                cancel.clone(),
            );
            (compare, joined(tags), joined(notes))
        });
        let (compare, (tags, truncated), notes) = (compare?, tags?, notes?);
        let listed = compare["commits"].as_array().map_or(&[][..], Vec::as_slice);
        let total = compare["total_commits"].as_u64().unwrap_or(0) as usize;
        // The compare lists at most 250 commits, oldest first; pages of 100 reach the rest.
        let commits = if total <= listed.len() {
            listed.to_vec()
        } else if total > 5000 {
            return Err(format!(
                "the range holds {total} commits, more than the 5,000 that are placed"
            )
            .into());
        } else {
            let pages: Vec<usize> = (1..=total.div_ceil(100)).collect();
            bounded(&pages, |page| {
                self.get_json(
                    host,
                    &format!("{repo}/compare/{base}...{head}?per_page=100&page={page}"),
                    cancel.clone(),
                )
            })?
            .iter()
            .flat_map(|p| p["commits"].as_array().cloned().unwrap_or_default())
            .collect()
        };
        if truncated {
            warnings.push(format!(
                "Only the first {} tags were checked for releases in this range.",
                TAG_PAGES * 100
            ));
        }
        let notes: std::collections::HashMap<&str, &Value> = notes
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(|r| r["draft"] != true)
            .filter_map(|r| Some((r["tag_name"].as_str()?, r)))
            .collect();
        let range = commits
            .iter()
            .map(|c| Ok((oid(c, "/sha")?, oid(c, "/parents/0/sha").ok())))
            .collect::<Result<Vec<_>>>()?;
        let released = notes.keys().map(|t| t.to_string()).collect();
        let (steps, folded) = steps(&range, base, head, &tags, &released);
        warnings.extend(folded_warning(&folded));
        let graph: Vec<(String, Vec<String>)> = commits
            .iter()
            .zip(&range)
            .map(|(c, (sha, _))| {
                let parents = c["parents"].as_array().map_or(&[][..], Vec::as_slice);
                (
                    sha.clone(),
                    parents.iter().filter_map(|p| oid(p, "/sha").ok()).collect(),
                )
            })
            .collect();
        let shas = members(&graph, &steps);
        let stats = |v: &Value| {
            let files = v["files"].as_array().map_or(&[][..], Vec::as_slice);
            (
                v["total_commits"].as_u64().unwrap_or(0),
                files
                    .iter()
                    .map(|f| ReleaseFile {
                        path: f["filename"].as_str().unwrap_or_default().into(),
                        additions: f["additions"].as_u64().unwrap_or(0),
                        deletions: f["deletions"].as_u64().unwrap_or(0),
                        previous: f["previous_filename"].as_str().map(str::to_owned),
                    })
                    .collect::<Vec<_>>(),
            )
        };
        // A single step spanning the whole compare is the compare already read.
        let stats = match &steps[..] {
            [only] if only.from == base && only.to == head => vec![stats(&compare)],
            _ => bounded(&steps, |step| {
                self.get_json(
                    host,
                    &format!("{repo}/compare/{}...{}?per_page=1", step.from, step.to),
                    cancel.clone(),
                )
                .map(|v| stats(&v))
            })?,
        };
        let dates: std::collections::HashMap<&str, &str> = commits
            .iter()
            .filter_map(|c| {
                Some((
                    c["sha"].as_str()?,
                    c["commit"]["committer"]["date"].as_str()?,
                ))
            })
            .collect();
        let releases = steps
            .into_iter()
            .zip(stats)
            .zip(shas)
            .map(|((step, (commits, files)), shas)| {
                let name = step.tag.as_deref().unwrap_or(&refs.head);
                if files.len() >= 300 {
                    warnings.push(format!(
                        "GitHub lists only the first 300 files of {name}, so the file tree may leave some of its files out and its +/− totals may be low."
                    ));
                }
                let release = step.tag.as_deref().and_then(|t| notes.get(t));
                Release {
                    url: step.tag.as_deref().map(|t| {
                        release
                            .and_then(|r| r["html_url"].as_str())
                            .map_or_else(
                                || {
                                    format!(
                                        "https://{host}/{}/{}/releases/tag/{}",
                                        target.owner,
                                        target.name,
                                        encode_path(t)
                                    )
                                },
                                str::to_owned,
                            )
                    }),
                    notes: release
                        .and_then(|r| r["body"].as_str())
                        .filter(|b| !b.trim().is_empty())
                        .map(str::to_owned),
                    date: dates.get(step.to.as_str()).map(|d| d.to_string()),
                    tag: step.tag,
                    commit: step.to,
                    commits,
                    files,
                    shas,
                }
            })
            .collect();
        Ok((releases, warnings))
    }
}
/// Blame is expensive for GitHub to compute, so one GraphQL query asks for this many files.
pub const BLAME_BATCH: usize = 4;
impl GithubReader {
    /// Head blame for each span, [`BLAME_BATCH`] files to a GraphQL query. A query that fails
    /// leaves its files `None`; ranges outside a span are dropped.
    pub fn blame(
        &self,
        t: &RemoteTarget,
        spans: &[Span],
        cancel: Cancellation,
    ) -> Result<Vec<Option<Blame>>> {
        let batches: Vec<&[Span]> = spans.chunks(BLAME_BATCH).collect();
        let found = crate::releases::bounded(&batches, |batch| {
            Ok(self
                .blame_batch(t, batch, cancel.clone())
                .unwrap_or_else(|_| vec![None; batch.len()]))
        })?;
        Ok(found.into_iter().flatten().collect())
    }
    fn blame_batch(
        &self,
        t: &RemoteTarget,
        batch: &[Span],
        cancel: Cancellation,
    ) -> Result<Vec<Option<Blame>>> {
        // Paths travel as variables, so none is ever quoted into the query text.
        let (params, fields): (String, String) = (0..batch.len())
            .map(|i| {
                (
                    format!(", $p{i}: String!"),
                    format!(
                        " f{i}: blame(path: $p{i}) {{ ranges {{ startingLine endingLine commit {{ oid }} }} }}"
                    ),
                )
            })
            .unzip();
        let mut variables = serde_json::json!({
            "owner": t.repository.owner,
            "name": t.repository.name,
            "head": t.head,
        });
        for (i, (path, _, _)) in batch.iter().enumerate() {
            variables[format!("p{i}")] = path.as_str().into();
        }
        let query = format!(
            "query($owner: String!, $name: String!, $head: String!{params}) {{ repository(owner: $owner, name: $name) {{ object(expression: $head) {{ ... on Commit {{{fields} }} }} }} }}"
        );
        let r = self.request(
            &t.repository.host,
            "graphql",
            "POST",
            Some(&serde_json::json!({ "query": query, "variables": variables })),
            "Accept: application/vnd.github+json",
            cancel,
        )?;
        if r.status != 200 {
            return Err(format!("GitHub blame failed with HTTP {}", r.status).into());
        }
        let v: Value = serde_json::from_slice(&r.body)?;
        let commit = &v["data"]["repository"]["object"];
        // A file GitHub could not blame comes back null beside an error; the others still count.
        Ok(batch
            .iter()
            .enumerate()
            .map(|(i, (_, first, last))| {
                commit[format!("f{i}")]["ranges"]
                    .as_array()?
                    .iter()
                    .map(|r| {
                        Some((
                            u32::try_from(r["startingLine"].as_u64()?).ok()?,
                            u32::try_from(r["endingLine"].as_u64()?).ok()?,
                            oid(r, "/commit/oid").ok()?,
                        ))
                    })
                    .filter(|r| r.as_ref().is_none_or(|(s, e, _)| s <= last && e >= first))
                    .collect()
            })
            .collect())
    }
}
pub fn check_row(v: &Value, kind: &str) -> Option<diffz_core::review_details::Check> {
    v["id"].as_u64().filter(|id| *id > 0)?;
    let legacy = kind == "Status";
    let (status, conclusion) = if legacy {
        let state = nonempty(&v["state"])?;
        let status = if state == "pending" {
            "queued"
        } else {
            "completed"
        };
        (status, Some(state))
    } else {
        let status = nonempty(&v["status"])?;
        let conclusion = match &v["conclusion"] {
            Value::Null => None,
            value if status == "completed" => Some(nonempty(value)?),
            _ => return None,
        };
        (status, conclusion)
    };
    Some(diffz_core::review_details::Check {
        name: nonempty(&v[if legacy { "context" } else { "name" }])?.into(),
        kind: kind.into(),
        status: status.into(),
        conclusion: conclusion.map(str::to_owned),
        url: v[if legacy { "target_url" } else { "html_url" }]
            .as_str()
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned),
    })
}

fn target(
    a: &PrAddress,
    m: &Value,
    account: String,
    comparison_base: String,
) -> Result<RemoteTarget> {
    let owner = text(m, "/base/repo/owner/login")?;
    let name = text(m, "/base/repo/name")?;
    if !owner.eq_ignore_ascii_case(&a.owner) || !name.eq_ignore_ascii_case(&a.repo) {
        return Err(
            "the repository moved to another identity; open the PR at its canonical URL".into(),
        );
    }
    Ok(RemoteTarget {
        provider: diffz_core::domain::ProviderId::GITHUB,
        repository: RepositoryKey {
            host: a.host.clone(),
            id: number(m, "/base/repo/id")?,
            owner: owner.into(),
            name: name.into(),
        },
        account,
        pr: a.number,
        target_tip: oid(m, "/base/sha")?,
        comparison_base,
        head: oid(m, "/head/sha")?,
        open: m["state"] == "open",
        draft: m["draft"] == true,
        merged: is_merged(m),
        pending_review: false,
        compare: None,
        entire: None,
    })
}
/// REST reports a merged pull request as `closed` with `merged` set.
fn is_merged(m: &Value) -> bool {
    m["merged"] == true || m["merged_at"].is_string()
}

fn thread(v: &Value) -> Result<ThreadComment> {
    let id = number(v, "/id")?;
    let side = |value: &Value| match value.as_str() {
        Some("LEFT") => Some(Side::Left),
        Some("RIGHT") => Some(Side::Right),
        _ => None,
    };
    let start_line = v["start_line"].as_u64().and_then(|n| n.try_into().ok());
    let start_side = side(&v["start_side"]);
    let single = v["start_line"].is_null() && v["start_side"].is_null();
    Ok(ThreadComment {
        id,
        root_id: v["in_reply_to_id"].as_u64().unwrap_or(id),
        // Missing anchor metadata must not discard this note or its siblings.
        path: v["path"].as_str().unwrap_or_default().into(),
        side: if v["subject_type"] == "file" && v["line"].is_null() && single && v["side"].is_null()
        {
            // File comments are addressed by the listed path, with no line side.
            Some(Side::Right)
        } else if single || (start_line.is_some() && start_side.is_some()) {
            side(&v["side"])
        } else {
            None
        },
        line: v["line"].as_u64().and_then(|n| n.try_into().ok()),
        start_line,
        start_side,
        gitlab_refs: None,
        file_level: Some(v["subject_type"] == "file"),
        body: text(v, "/body")?.into(),
        author: text(v, "/user/login")?.into(),
        commit_id: v["commit_id"].as_str().unwrap_or_default().into(),
        created_at: v["created_at"].as_str().map(Into::into),
    })
}

pub struct GithubRules;

// Fingerprinted: structs, not json! maps (key order follows preserve_order), in this field order.
#[derive(Serialize)]
struct Payload<'a> {
    commit_id: &'a str,
    event: &'static str,
    body: &'a str,
    comments: Vec<PayloadComment<'a>>,
}
#[derive(Serialize)]
#[serde(untagged)]
enum PayloadComment<'a> {
    File {
        path: &'a str,
        body: &'a str,
        subject_type: &'static str,
    },
    Line {
        path: &'a str,
        body: &'a str,
        line: u32,
        side: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        start_line: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        start_side: Option<&'static str>,
    },
}

impl ReviewRules for GithubRules {
    fn id(&self) -> ProviderId {
        ProviderId::GITHUB
    }
    fn name(&self) -> &str {
        "GitHub"
    }
    fn open_label(&self) -> &str {
        "GitHub"
    }
    fn address_label(&self) -> &str {
        "Pull request or compare URL"
    }
    fn address_hint(&self) -> &str {
        "Enter owner/repo#123, a GitHub pull request URL, or a compare URL"
    }
    fn address_help(&self) -> &str {
        "Enter a PR link or use owner/repository#number. A compare URL opens read-only."
    }
    fn write_flag(&self) -> &str {
        "--allow-github-writes"
    }
    fn reopen_address(&self, t: &RemoteTarget) -> String {
        let r = &t.repository;
        if let Some(c) = &t.compare {
            let dots = if c.direct { ".." } else { "..." };
            return format!(
                "https://{}/{}/{}/compare/{}{dots}{}",
                r.host,
                r.owner,
                r.name,
                encode_path(&c.base),
                encode_path(&c.head)
            );
        }
        format!("https://{}/{}/{}/pull/{}", r.host, r.owner, r.name, t.pr)
    }
    fn line_url(&self, t: &RemoteTarget, path: &str, revision: &str, line: u32) -> String {
        let r = &t.repository;
        format!(
            "https://{}/{}/{}/blob/{}/{}#L{line}",
            r.host,
            encode(&r.owner),
            encode(&r.name),
            encode(revision),
            encode(path)
        )
    }
    fn payload(&self, p: &PreparedReview) -> Box<RawValue> {
        let comments = p
            .comments
            .iter()
            .map(|c| {
                if c.file_level {
                    return PayloadComment::File {
                        path: &c.path,
                        body: &c.body,
                        subject_type: "file",
                    };
                }
                let range = c.start_line < c.line;
                PayloadComment::Line {
                    path: &c.path,
                    body: &c.body,
                    line: c.line,
                    side: c.side.api(),
                    start_line: range.then_some(c.start_line),
                    start_side: range.then(|| c.side.api()),
                }
            })
            .collect();
        serde_json::value::to_raw_value(&Payload {
            commit_id: &p.target.head,
            event: p.verdict.api(),
            body: &p.summary,
            comments,
        })
        .expect("plain serializable review payload")
    }
}

pub struct GithubProvider {
    store: Option<Arc<crate::store::Store>>,
    reader: Option<Arc<GithubReader>>,
}
impl GithubProvider {
    pub fn new(reader: Option<Arc<GithubReader>>) -> Self {
        Self {
            reader,
            store: None,
        }
    }
    pub fn with_store(mut self, store: Arc<crate::store::Store>) -> Self {
        self.store = Some(store);
        self
    }
    fn read(
        &self,
        address: &str,
        cancel: Cancellation,
        excerpt: Option<diffz_core::provider::ExcerptSink>,
    ) -> Result<Snapshot> {
        match GithubTarget::parse(address)? {
            GithubTarget::Pr(a) => {
                let reader = self.reader()?;
                // Only interactive opens subscribe to late checks. Inspect and
                // explicit refresh need a complete, synchronous capture.
                let progressive = excerpt.is_some();
                let saved = self.store.as_ref().and_then(|store| {
                    if cancel.cancelled() {
                        return None;
                    }
                    pinned::candidate(store, &a, excerpt)
                });
                reader.snapshot_with_previous(&a, cancel, saved, progressive)
            }
            GithubTarget::Compare(a) => self.reader()?.compare(&a, cancel),
        }
    }
    fn reader(&self) -> Result<&Arc<GithubReader>> {
        self.reader
            .as_ref()
            .ok_or_else(|| "Install gh, then run gh auth login for this host".into())
    }
}
impl ReviewProvider for GithubProvider {
    fn github_scope_reader(&self) -> Option<&GithubReader> {
        self.reader.as_deref()
    }
    fn rules(&self) -> Arc<dyn ReviewRules> {
        Arc::new(GithubRules)
    }
    fn open(&self, address: &str, cancel: Cancellation) -> Result<Snapshot> {
        self.read(address, cancel, None)
    }
    fn open_with_excerpt(
        &self,
        address: &str,
        cancel: Cancellation,
        excerpt: Option<diffz_core::provider::ExcerptSink>,
    ) -> Result<crate::provider::ProviderOpen> {
        self.read(address, cancel, excerpt)
            .map(Box::new)
            .map(crate::provider::ProviderOpen::Snapshot)
    }
    fn accepts(&self, address: &str) -> bool {
        GithubTarget::parse(address).is_ok()
    }
    fn source(
        &self,
        t: &RemoteTarget,
        path: &str,
        revision: &str,
        cancel: Cancellation,
    ) -> Result<Vec<u8>> {
        self.reader()?.source(t, path, revision, cancel)
    }
    fn image_blob(
        &self,
        snapshot: &Snapshot,
        file: &FileId,
        side: Side,
        cap: u64,
        cancel: Cancellation,
    ) -> BlobRead {
        let verified = snapshot.file(file).and_then(|file| {
            diffz_core::revisions::github_image(snapshot, file)?;
            Some((snapshot.remote.as_ref()?, file))
        });
        let Some((target, file)) = verified.filter(|_| snapshot.verify_identity()) else {
            return BlobRead::Unavailable("Cannot verify this image in the pull request.".into());
        };
        if file.is_empty_on(side) {
            return BlobRead::Bytes(Vec::new());
        }
        match self.reader() {
            Ok(reader) => reader.image_blob(target, file, side, cap, cancel),
            Err(_) => BlobRead::Unavailable("Install gh to preview pull request images.".into()),
        }
    }
    fn remote(&self) -> Result<Arc<dyn ReviewRemote>> {
        Ok(Arc::new(GithubWriter::new(self.reader()?.clone())))
    }
    fn releases(
        &self,
        t: &RemoteTarget,
        cancel: Cancellation,
    ) -> Result<(Vec<diffz_core::review_details::Release>, Vec<String>)> {
        self.reader()?.releases(t, cancel)
    }
    fn blame(
        &self,
        t: &RemoteTarget,
        spans: &[Span],
        cancel: Cancellation,
    ) -> Result<Vec<Option<Blame>>> {
        self.reader()?.blame(t, spans, cancel)
    }
}

/// Distinct from the read-only GithubReader on purpose; the application builds one only after a write opt-in.
pub struct GithubWriter {
    reader: Arc<GithubReader>,
}
impl GithubWriter {
    pub fn new(reader: Arc<GithubReader>) -> Self {
        Self { reader }
    }
}
impl ReviewRemote for GithubWriter {
    fn current(&self, t: &RemoteTarget) -> Result<RemoteTarget> {
        self.reader.current_target(t, Cancellation::default())
    }
    fn reviews(&self, t: &RemoteTarget) -> Result<Vec<Value>> {
        self.reader.reviews(t, Cancellation::default())
    }
    fn comments(&self, t: &RemoteTarget, id: u64) -> Result<Vec<Value>> {
        self.reader.review_comments(t, id, Cancellation::default())
    }
    fn send(&self, p: &PreparedReview) -> SendOutcome {
        if !p.verify(&GithubRules) {
            return SendOutcome::Rejected(422);
        }
        let Ok(payload) = serde_json::from_str::<Value>(GithubRules.payload(p).get()) else {
            return SendOutcome::Rejected(422);
        };
        let a = PrAddress::from_target(&p.target);
        match self.reader.request(
            &a.host,
            &format!("{}/reviews", a.root()),
            "POST",
            Some(&payload),
            "Accept: application/vnd.github+json",
            Cancellation::default(),
        ) {
            Ok(r) if r.status == 200 || r.status == 201 => match serde_json::from_slice(&r.body) {
                Ok(v) => SendOutcome::Accepted(v),
                Err(_) => SendOutcome::Unknown(
                    "the server reported success but the response body could not be read".into(),
                ),
            },
            Ok(r) if (400..500).contains(&r.status) && r.status != 408 => {
                SendOutcome::Rejected(r.status)
            }
            Ok(r) => SendOutcome::Unknown(format!(
                "the write got HTTP {}; retrying it automatically is not safe",
                r.status
            )),
            // A local cooldown prevented spawning gh. No POST was issued.
            Err(AdapterError::GithubLimited(_)) => SendOutcome::Rejected(429),
            Err(e) => SendOutcome::Unknown(e.to_string()),
        }
    }
}

/// GitHub rejects the unified diff once a pull request passes 300 files (HTTP 406).
/// Rebuild an equal patch using the per-file API, that keeps hunk text for every
/// file aside from the ones GitHub marks too large; those stay header-only.
pub fn patch_from_files(files: &[Value]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in files {
        let Some(name) = f["filename"].as_str() else {
            continue;
        };
        let prev = f["previous_filename"]
            .as_str()
            .filter(|p| !p.is_empty())
            .unwrap_or(name);
        let status = f["status"].as_str().unwrap_or("modified");
        let changes = f["changes"].as_u64().unwrap_or(0);
        let patch = f["patch"].as_str();
        out.extend_from_slice(
            format!(
                "diff --git {} {}\n",
                quote_path("a/", prev),
                quote_path("b/", name)
            )
            .as_bytes(),
        );
        match status {
            "added" => out.extend_from_slice(b"new file mode 100644\n"),
            "removed" => out.extend_from_slice(b"deleted file mode 100644\n"),
            "renamed" | "copied" if prev != name => {
                let verb = if status == "copied" { "copy" } else { "rename" };
                out.extend_from_slice(
                    format!(
                        "{verb} from {}\n{verb} to {}\n",
                        quote_path("", prev),
                        quote_path("", name)
                    )
                    .as_bytes(),
                );
            }
            _ => {}
        }
        if patch.is_none() && changes > 0 {
            out.extend_from_slice(
                format!("{changes}-line change; GitHub {OMITTED_TEXT}\n").as_bytes(),
            );
        }
        if patch.is_some() || changes > 0 {
            let old = if status == "added" {
                "/dev/null".to_string()
            } else {
                quote_path("a/", prev)
            };
            let new = if status == "removed" {
                "/dev/null".to_string()
            } else {
                quote_path("b/", name)
            };
            out.extend_from_slice(format!("--- {old}\n+++ {new}\n").as_bytes());
        }
        if let Some(p) = patch {
            out.extend_from_slice(p.as_bytes());
            if !p.ends_with('\n') {
                out.push(b'\n');
            }
        }
    }
    out
}
/// The quoting Git uses in C style, for paths holding quotes, backslashes, control bytes, or bytes outside ASCII.
pub(crate) fn quote_path(prefix: &str, path: &str) -> String {
    let plain = path
        .bytes()
        .all(|b| (0x20..0x7f).contains(&b) && b != b'"' && b != b'\\');
    if plain {
        return format!("{prefix}{path}");
    }
    let mut s = format!("\"{prefix}");
    for b in path.bytes() {
        match b {
            b'"' => s.push_str("\\\""),
            b'\\' => s.push_str("\\\\"),
            b'\t' => s.push_str("\\t"),
            b'\n' => s.push_str("\\n"),
            0x20..=0x7e => s.push(b as char),
            _ => s.push_str(&format!("\\{b:03o}")),
        }
    }
    s.push('"');
    s
}
fn joined<T>(handle: std::thread::ScopedJoinHandle<'_, Result<T>>) -> Result<T> {
    handle
        .join()
        .unwrap_or_else(|_| Err("a GitHub read stopped unexpectedly".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked_thread(
        note: &Value,
        patch: &diffz_core::patch::PatchReport,
        listing: &blob::Listing<'_>,
    ) -> Result<ThreadComment> {
        Ok(
            placement::checked_threads(std::slice::from_ref(note), patch, listing, false)?
                .remove(0),
        )
    }
    #[test]
    fn review_comment_retains_range_side_and_text_without_a_revision() {
        let mut note = serde_json::json!({"id":1,"user":{"login":"Bo"}, "path":"a.rs",
            "body":"Keep this", "side":"RIGHT", "line":12, "start_line":11, "start_side":"LEFT"});
        let c = thread(&note).unwrap();
        assert_eq!(c.start_side, Some(Side::Left));
        assert_eq!(c.side, Some(Side::Right));
        assert!(c.commit_id.is_empty());
        assert_eq!(c.body, "Keep this");
        note["start_side"] = Value::Null;
        assert!(thread(&note).unwrap().side.is_none());
        note["path"] = Value::Null;
        let unplaced = thread(&note).unwrap();
        assert!(unplaced.path.is_empty());
        assert_eq!(unplaced.body, "Keep this");
    }
    #[test]
    fn only_a_hunk_from_the_same_commit_and_line_can_contradict_an_anchor() {
        use serde_json::json;
        let patch = parse_patch(b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,4 @@\n first\n-old\n+price\n+tax\n last\n\\ No newline at end of file\n", Default::default()).unwrap();
        let head = "b".repeat(40);
        let original = "a".repeat(40);
        let mut note = json!({"id":1,"user":{"login":"Bo"},"body":"Keep","path":"f",
            "side":"RIGHT","line":2,"commit_id":head,"original_line":2,"original_commit_id":original});
        let side = |note: &Value| {
            checked_thread(note, &patch, &Default::default())
                .unwrap()
                .side
        };
        for stale in [
            "@@ -1,3 +1,3 @@\n first\n-old\n+price",
            "@@ -1,3 +1,5 @@\n first\n-old\n+price",
        ] {
            assert!(!patch.files[0].matches_excerpt(stale, Side::Right, 2));
            note["diff_hunk"] = json!(stale);
            assert_eq!(side(&note), Some(Side::Right));
        }
        note["original_line"] = json!(3);
        note["diff_hunk"] = json!("@@ -1,3 +1,5 @@\n first\n-old\n+audit\n+price");
        assert_eq!(side(&note), Some(Side::Right));
        note["original_commit_id"] = json!(head.to_uppercase());
        assert_eq!(side(&note), Some(Side::Right));
        note["original_line"] = json!(2);
        assert_eq!(side(&note), None);
        for key in ["original_line", "original_commit_id"] {
            let mut missing = note.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert_eq!(side(&missing), Some(Side::Right));
        }
    }
    #[test]
    fn supplied_hunks_must_match_the_loaded_rows_through_the_anchor() {
        let patch = parse_patch(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -10,2 +10,2 @@\n context\n-old\n+new\n", Default::default()).unwrap();
        let mut note = serde_json::json!({"id":1, "user":{"login":"Bo"}, "body":"Keep", "path":"a.rs", "side":"LEFT", "line":11,
            "commit_id":"b".repeat(40),"original_commit_id":"b".repeat(40),"original_line":11});
        for (text, valid) in [
            ("@@ -10,2 +10,2 @@\n context\n-old", true),
            ("@@ -10,2 +10,2 @@\n context\n-else", false),
            ("@@ -10,2 +10,2 @@\n context\n+old", false),
            ("@@ -10,2 +11,2 @@\n context\n-old", false),
            ("@@ -10,2 +10,2 @@\n context", false),
        ] {
            note["diff_hunk"] = text.into();
            let comment = checked_thread(&note, &patch, &Default::default()).unwrap();
            let saved: ThreadComment =
                serde_json::from_value(serde_json::to_value(comment).unwrap()).unwrap();
            assert_eq!(saved.side.is_some(), valid);
            assert_eq!(saved.body, "Keep");
        }
        note["side"] = "RIGHT".into();
        note["diff_hunk"] = "@@ -10,2 +10,2 @@\n context\n-old\n+new".into();
        assert_eq!(
            checked_thread(&note, &patch, &Default::default())
                .unwrap()
                .side,
            Some(Side::Right)
        );
        note["line"] = Value::Null;
        note["side"] = Value::Null;
        note["subject_type"] = "file".into();
        assert_eq!(thread(&note).unwrap().side, Some(Side::Right));
    }
    #[test]
    fn signed_rows_require_both_cursors_even_for_empty_ranges() {
        let patch = parse_patch(b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -10,3 +20,3 @@\n context\n-old\n+new\n last\n@@ -30,0 +31 @@\n+insert\n@@ -41 +41,0 @@\n-remove\n", Default::default()).unwrap();
        for (side, line, hunk, valid) in [
            ("LEFT", 11, "@@ -11 +999,0 @@\n-old", false),
            ("RIGHT", 21, "@@ -999,0 +21 @@\n+new", false),
            ("LEFT", 11, "@@ -11 +20,0 @@\n-old", true),
            ("RIGHT", 21, "@@ -11,0 +21 @@\n+new", true),
            ("LEFT", 11, "@@ -11 +21,0 @@\n-old", false),
            ("RIGHT", 21, "@@ -10,0 +21 @@\n+new", false),
            ("LEFT", 11, "@@ -11,2 +21,2 @@\n-old", true),
            ("LEFT", 11, "@@ -11 +21,2 @@\n-old", false),
            ("LEFT", 11, "@@ -11,2 +21 @@\n-old", false),
            ("LEFT", 11, "@@ -11 +20,0 @@\n-old\n+new", false),
            ("LEFT", 11, "@@ -11,2 +20,2 @@\n-old", false),
            ("RIGHT", 21, "@@ -11 +21 @@\n+new", false),
            ("RIGHT", 31, "@@ -30,0 +31 @@\n+insert", true),
            ("LEFT", 41, "@@ -41 +41,0 @@\n-remove", true),
        ] {
            let note = serde_json::json!({"id":1,"user":{"login":"Bo"},"body":"Keep","path":"a.rs","side":side,"line":line,"diff_hunk":hunk,
                "commit_id":"b".repeat(40),"original_commit_id":"b".repeat(40),"original_line":line});
            let comment = checked_thread(&note, &patch, &Default::default()).unwrap();
            let saved: ThreadComment =
                serde_json::from_value(serde_json::to_value(comment).unwrap()).unwrap();
            assert_eq!(saved.side.is_some(), valid, "{hunk}");
            assert_eq!(saved.body, "Keep");
        }
    }

    #[test]
    fn truncated_hunks_respect_each_sides_known_end() {
        let eof = "\\ No newline at end of file\n";
        for (old_end, new_end) in [(eof, ""), ("", eof), (eof, eof), ("", "")] {
            let text = format!(
                "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n context\n-old\n{old_end}+new\n{new_end}"
            );
            let patch = parse_patch(text.as_bytes(), Default::default()).unwrap();
            let hunk = &patch.files[0].hunks[0];
            for (old, new, valid) in [
                (2, 2, true),
                (3, 2, old_end.is_empty()),
                (2, 3, new_end.is_empty()),
                (3, 3, old_end.is_empty() && new_end.is_empty()),
            ] {
                let prefix = format!("@@ -1,{old} +1,{new} @@\n context\n-old");
                assert_eq!(
                    hunk.matches_excerpt(&prefix, Side::Left, 2),
                    valid,
                    "{text} vs {prefix}"
                );
            }
            // The removal can prove EOF before the supplied prefix even starts.
            assert_eq!(
                hunk.matches_excerpt("@@ -3 +2 @@\n+new", Side::Right, 2),
                old_end.is_empty()
            );
        }
    }

    #[test]
    fn truncated_hunks_can_reach_but_not_pass_a_later_known_end() {
        let patch = parse_patch(b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n@@ -8 +8 @@\n-last\n\\ No newline at end of file\n+changed\n", Default::default()).unwrap();
        let file = &patch.files[0];
        assert!(file.matches_excerpt("@@ -1,8 +1,9 @@\n-old\n+new", Side::Right, 1));
        assert!(!file.matches_excerpt("@@ -1,9 +1,9 @@\n-old\n+new", Side::Right, 1));
    }

    #[test]
    fn truncated_hunks_cannot_continue_on_an_absent_side() {
        let patch = parse_patch(b"diff --git a/f b/f\n--- /dev/null\n+++ b/f\n@@ -0,0 +1 @@\n+new\ndiff --git a/g b/g\n--- a/g\n+++ /dev/null\n@@ -1 +0,0 @@\n-old\n", Default::default()).unwrap();
        let added = &patch.files[0];
        let deleted = &patch.files[1];
        assert!(added.matches_excerpt("@@ -0,0 +1 @@\n+new", Side::Right, 1));
        assert!(!added.matches_excerpt("@@ -1 +1 @@\n+new", Side::Right, 1));
        assert!(deleted.matches_excerpt("@@ -1 +0,0 @@\n-old", Side::Left, 1));
        assert!(!deleted.matches_excerpt("@@ -1 +1 @@\n-old", Side::Left, 1));
    }

    // Git diff of lines 1..=15 with replacements at 2 and 14 and no final LF.
    const TWO_HUNKS: &str = "diff --git a/f b/f
--- a/f
+++ b/f
@@ -1,5 +1,5 @@
 1
-2
+new 2
 3
 4
 5
@@ -11,5 +11,5 @@
 11
 12
 13
-14
+new 14
 15
\\ No newline at end of file
";

    #[test]
    fn truncated_hunk_endpoints_follow_later_edits_and_context() {
        let patch = parse_patch(TWO_HUNKS.as_bytes(), Default::default()).unwrap();
        let file = &patch.files[0];
        for old in 2..=16 {
            for new in 2..=16 {
                let prefix = format!("@@ -1,{old} +1,{new} @@\n 1\n-2\n+new 2");
                // Only the removal at 14 advances one cursor without the other.
                let valid = (old == new && old <= 15) || (old, new) == (14, 13);
                assert_eq!(
                    file.matches_excerpt(&prefix, Side::Right, 2),
                    valid,
                    "{prefix}"
                );
            }
        }
    }

    #[test]
    fn truncated_hunk_endpoints_can_stop_inside_insertions_and_deletions() {
        // Git diff -U0: insert three lines after 3, remove 7..=9, replace 13.
        let patch = parse_patch(b"diff --git a/t b/t\n--- a/t\n+++ b/t\n@@ -1 +1 @@\n-1\n+one\n@@ -3,0 +4,3 @@\n+a\n+b\n+c\n@@ -7,3 +9,0 @@\n-7\n-8\n-9\n@@ -13 +13 @@\n-13\n+last\n", Default::default()).unwrap();
        for (old, new, valid) in [
            (3, 3, true),
            (3, 4, true),
            (3, 6, true),
            (4, 5, false),
            (4, 7, true),
            (6, 9, true),
            (7, 9, true),
            (9, 9, true),
            (8, 10, false),
            (10, 10, true),
            (12, 13, false),
            (13, 12, true),
            (13, 14, true),
            (14, 13, true),
            (14, 12, false),
        ] {
            let prefix = format!("@@ -1,{old} +1,{new} @@\n-1");
            assert_eq!(
                patch.files[0].matches_excerpt(&prefix, Side::Left, 1),
                valid,
                "{prefix}"
            );
        }
    }

    #[test]
    fn truncated_hunk_endpoints_near_the_line_limit_do_not_wrap() {
        let patch = parse_patch(b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n@@ -4294967294 +4294967294 @@\n-last\n+changed\n", Default::default()).unwrap();
        let last = u32::MAX - 1;
        for (old, new, valid) in [
            (last - 1, last - 1, true),
            (last, last - 1, true),
            (last - 1, last, false),
            (last, last, true),
            (last, u32::MAX, false),
        ] {
            let prefix = format!("@@ -1,{old} +1,{new} @@\n-old");
            assert_eq!(
                patch.files[0].matches_excerpt(&prefix, Side::Left, 1),
                valid,
                "{prefix}"
            );
        }
    }

    const FROM_EMPTY: &str = "diff --git a/f b/f
index e69de29bb2d1d6434b8b29ae775ad8c2e48c5391..6d4e150796aec4d9ee5a728616ba079ea2121ab3 100644
--- a/f
+++ b/f
@@ -0,0 +1 @@
+value
";
    const TO_EMPTY: &str = "diff --git a/f b/f
index 4766ea6703e100dc2ff083dd262b8f87fbe684cc05f4b21b04169b0fcbe25f39..473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813 100644
--- a/f
+++ b/f
@@ -1 +0,0 @@
-value
";

    #[test]
    fn truncated_hunks_respect_only_full_empty_blob_ids_on_existing_paths() {
        for (text, side, valid, invalid, short) in [
            (
                FROM_EMPTY,
                Side::Right,
                "@@ -0,0 +1 @@\n+value",
                "@@ -1 +1 @@\n+value",
                "e69de29..6d4e150",
            ),
            (
                TO_EMPTY,
                Side::Left,
                "@@ -1 +0,0 @@\n-value",
                "@@ -1 +1 @@\n-value",
                "4766ea6..473a0f4",
            ),
        ] {
            let patch = parse_patch(text.as_bytes(), Default::default()).unwrap();
            let file = &patch.files[0];
            assert!(file.old_path.is_some() && file.new_path.is_some());
            assert!(file.matches_excerpt(valid, side, 1));
            assert!(!file.matches_excerpt(invalid, side, 1));
            let index = text.lines().nth(1).unwrap();
            for replacement in [format!("index {short} 100644"), String::new()] {
                let text = text.replace(index, &replacement);
                let patch = parse_patch(text.as_bytes(), Default::default()).unwrap();
                assert!(patch.files[0].matches_excerpt(invalid, side, 1));
            }
        }
    }

    #[test]
    fn only_consistent_unique_listings_prove_an_empty_text_head() {
        use serde_json::json;

        let patch = parse_patch(TO_EMPTY.as_bytes(), Default::default()).unwrap();
        let mut file = patch.files[0].clone();
        let entry = json!({"filename":"f", "status":"modified", "sha":file.new_oid,
            "changes":1, "additions":0, "deletions":1, "patch":"@@ -1 +0,0 @@\n-value"});
        file.new_oid = Some("473a0f4".into());
        let proven = |files: &[diffz_core::patch::FileChange], rows: &[Value]| {
            blob::empty_head(&files[0], &blob::unique_entries(files, rows))
        };
        let files = std::slice::from_ref(&file);
        let rows = std::slice::from_ref(&entry);
        assert!(proven(files, rows));
        assert!(!proven(files, &[]));
        assert!(!proven(files, &[entry.clone(), entry.clone()]));
        assert!(!proven(&[file.clone(), file.clone()], rows));
        let mut context = file.clone();
        context.hunks[0].new_start = 1;
        assert!(!proven(&[context], rows));
        let mut conflict = entry.clone();
        conflict["sha"] = json!("a".repeat(64));
        let conflicts = std::slice::from_ref(&conflict);
        let listing = blob::unique_entries(&patch.files, conflicts);
        assert!(listing.blob_conflicts.contains("f"));
        assert!(
            blob::unique_entries(files, &[conflict.clone(), entry.clone()])
                .blob_conflicts
                .is_empty()
        );
        assert!(
            blob::unique_entries(&[file.clone(), file.clone()], conflicts)
                .blob_conflicts
                .is_empty()
        );
        let note = json!({"id":1,"user":{"login":"Bo"},"body":"Keep","path":"f",
            "side":"LEFT","line":1,"diff_hunk":"@@ -1 +1 @@\n-value",
            "commit_id":"b".repeat(40),"original_commit_id":"b".repeat(40),"original_line":1});
        assert_eq!(checked_thread(&note, &patch, &listing).unwrap().side, None);
        for (key, value) in [
            ("filename", json!("other")),
            ("status", json!("removed")),
            ("status", json!("renamed")),
            ("previous_filename", json!("other")),
            ("sha", json!("473a0f4")),
            ("sha", Value::Null),
            ("sha", json!("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391")),
            ("additions", json!(1)),
            ("deletions", Value::Null),
            ("changes", json!(2)),
        ] {
            let mut row = entry.clone();
            row[key] = value;
            assert!(!proven(files, &[row]), "{key}");
        }
        for (status, previous, expected) in [
            ("removed", None, false),
            ("renamed", None, false),
            ("copied", Some("f"), false),
            ("renamed", Some("old"), true),
            ("copied", Some("old"), true),
        ] {
            let mut row = entry.clone();
            row["status"] = status.into();
            row["previous_filename"] = json!(previous);
            let rows = [row];
            let patch = parse_patch(&patch_from_files(&rows), Default::default()).unwrap();
            assert_eq!(proven(&patch.files, &rows), expected, "{status}");
        }
    }

    #[test]
    fn truncated_hunk_past_context_eof_keeps_comments_without_a_location_after_resume() {
        let rows = " first\r\n-old\r\n+new\r";
        let text = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n{rows}\n last\n\\ No newline at end of file\n"
        );
        check_unplaced_after_resume(
            &text,
            2,
            &format!("@@ -1,3 +1,103 @@\n{rows}"),
            &format!("@@ -1,3 +1,3 @@\n{rows}"),
        );
    }

    #[test]
    fn truncated_hunk_contradictions_stay_unplaced_after_resume() {
        check_unplaced_after_resume(
            TWO_HUNKS,
            2,
            "@@ -1,14 +1,15 @@\n 1\n-2\n+new 2",
            "@@ -1,15 +1,15 @@\n 1\n-2\n+new 2",
        );
        check_unplaced_after_resume(
            FROM_EMPTY,
            1,
            "@@ -1 +1 @@\n+value",
            "@@ -0,0 +1 @@\n+value",
        );
    }

    fn check_unplaced_after_resume(text: &str, line: u32, invalid: &str, valid: &str) {
        use diffz_core::review_details::{ThreadIndex, ThreadLocation};
        use serde_json::json;

        let patch = parse_patch(text.as_bytes(), Default::default()).unwrap();
        let head = "b".repeat(40);
        let remote = target(
            &PrAddress::parse("o/r#1").unwrap(),
            &json!({
                "base":{"repo":{"owner":{"login":"o"},"name":"r","id":1},"sha":"a".repeat(40)},
                "head":{"sha":head},"state":"open"
            }),
            "reader".into(),
            "c".repeat(40),
        )
        .unwrap();
        let mut note = json!({"id":1,"user":{"login":"Bo"},"body":"Keep","path":"f",
            "side":"RIGHT","line":line,"commit_id":head,"diff_hunk":invalid,
            "original_commit_id":head,"original_line":line});
        let root = checked_thread(&note, &patch, &Default::default()).unwrap();
        assert_eq!(root.side, None);
        note["id"] = 2.into();
        note["in_reply_to_id"] = 1.into();
        note["body"] = "Reply".into();
        note["diff_hunk"] = valid.into();
        let reply = checked_thread(&note, &patch, &Default::default()).unwrap();
        assert_eq!(reply.side, Some(Side::Right));
        let snapshot = Snapshot::new("Demo".into(), patch, Some(remote), vec![root, reply]);
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path()).unwrap();
        store.put_snapshot(&snapshot).unwrap();
        let saved = store.snapshot(&snapshot.id).unwrap();
        let threads = ThreadIndex::new(&saved);
        assert_eq!(saved.comments[0].body, "Keep");
        assert_eq!(saved.comments[1].body, "Reply");
        assert_eq!(threads.groups().len(), 1);
        assert_eq!(threads.groups()[0].messages, [0, 1]);
        assert_eq!(threads.location(1), ThreadLocation::Outdated);
        let file = saved.patch.files[0].id.clone();
        assert!(threads.markers(&file).is_empty());
        let point = SourcePoint {
            snapshot: saved.id.clone(),
            file,
            side: Side::Right,
            line,
            byte_column: 0,
        };
        assert!(threads.roots_at(&saved, &point).is_empty());
    }

    #[test]
    fn excerpt_crlf_distinguishes_source_cr_at_eof() {
        for (source, excerpt, valid) in [
            ("value\r\n", "value\r", true),
            ("value\r\n", "value\r\n", true),
            ("value\r\n", "value", true),
            ("value\n", "value\r", false),
            ("value\r\r\n", "value\r\r", true),
            ("value\r\r\n", "value\r", false),
            ("value\r\n\\ No newline at end of file\n", "value\r\n", true),
            (
                "value\r\n\\ No newline at end of file\n",
                "value\r\n\\ No newline at end of file",
                true,
            ),
            ("value\r\n\\ No newline at end of file\n", "value\r", true),
            ("value\r\n\\ No newline at end of file\n", "value", false),
            ("value\r\n", "value\r\n\\ No newline at end of file", false),
        ] {
            let header = "@@ -1 +1 @@\n-before\r\n+";
            let text = format!("diff --git a/a b/a\n--- a/a\n+++ b/a\n{header}{source}");
            let patch = parse_patch(text.as_bytes(), Default::default()).unwrap();
            assert_eq!(
                patch.files[0].hunks[0].matches_excerpt(
                    &format!("{header}{excerpt}"),
                    Side::Right,
                    1
                ),
                valid,
                "{source:?} vs {excerpt:?}"
            );
        }
    }

    #[test]
    fn review_comment_anchor_kind_distinguishes_file_from_missing_line() {
        let base = serde_json::json!({
            "id": 1,
            "path": "src/review.rs",
            "body": "note",
            "user": {"login": "reviewer"},
            "commit_id": "head",
            "side": "RIGHT"
        });
        let mut file = base.clone();
        file["subject_type"] = "file".into();
        assert_eq!(thread(&file).unwrap().file_level, Some(true));
        assert_eq!(thread(&base).unwrap().file_level, Some(false));
    }
    #[test]
    fn patch_rebuilt_from_file_api_parses_like_a_unified_diff() {
        use diffz_core::patch::ChangeKind;
        let files = vec![
            serde_json::json!({"filename":"src/new.rs","status":"added","changes":2,"patch":"@@ -0,0 +1,2 @@\n+a\n+b"}),
            serde_json::json!({"filename":"dir with space/new name.txt","previous_filename":"dir with space/older.txt","status":"renamed","changes":1,"patch":"@@ -1 +1 @@\n-x\n+y"}),
            serde_json::json!({"filename":"gone.md","status":"removed","changes":1,"patch":"@@ -1 +0,0 @@\n-bye"}),
            serde_json::json!({"filename":"vendor/huge.lock","status":"modified","changes":4035}),
            serde_json::json!({"filename":"empty","status":"added","changes":0}),
            serde_json::json!({"filename":"docs/naïve \"q\".md","status":"modified","changes":1,"patch":"@@ -1 +1 @@\n-x\n+y"}),
        ];
        let report = parse_patch(&patch_from_files(&files), ParseLimits::default()).unwrap();
        assert_eq!(report.files.len(), 6);
        assert_eq!(report.files[0].kind, ChangeKind::Added);
        assert_eq!(report.files[0].additions(), 2);
        assert_eq!(report.files[1].kind, ChangeKind::Renamed);
        assert_eq!(
            report.files[1].display_path(),
            "dir with space/new name.txt"
        );
        assert_eq!(
            report.files[1].old_path.as_ref().unwrap().utf8().unwrap(),
            "dir with space/older.txt"
        );
        assert_eq!(report.files[2].kind, ChangeKind::Deleted);
        assert!(report.files[3].hunks.is_empty());
        assert!(
            report.files[3]
                .metadata
                .iter()
                .any(|m| m.contains("omitted"))
        );
        assert!(report.files[4].hunks.is_empty());
        assert_eq!(report.files[5].display_path(), "docs/naïve \"q\".md");
        assert_eq!(report.files[5].additions(), 1);
    }
    #[test]
    fn target_marks_draft_and_ready_prs() {
        fn address() -> PrAddress {
            PrAddress {
                host: "github.com".into(),
                owner: "o".into(),
                repo: "r".into(),
                number: 1,
            }
        }
        fn meta(draft: bool) -> serde_json::Value {
            serde_json::json!({
                "base": {
                    "repo": {"owner": {"login": "o"}, "name": "r", "id": 1},
                    "sha": "a".repeat(40),
                },
                "head": {"sha": "b".repeat(40)},
                "state": "open",
                "draft": draft,
            })
        }
        let pledge = "c".repeat(40);
        let draft_pr = target(&address(), &meta(true), "me".into(), pledge.clone()).unwrap();
        assert!(draft_pr.draft);
        let ready_pr = target(&address(), &meta(false), "me".into(), pledge).unwrap();
        assert!(!ready_pr.draft);
    }

    #[test]
    fn target_tells_merged_from_closed_prs() {
        let address = PrAddress {
            host: "github.com".into(),
            owner: "o".into(),
            repo: "r".into(),
            number: 1,
        };
        let meta = |state: &str, merged: bool, merged_at: serde_json::Value| {
            serde_json::json!({
                "base": {
                    "repo": {"owner": {"login": "o"}, "name": "r", "id": 1},
                    "sha": "a".repeat(40),
                },
                "head": {"sha": "b".repeat(40)},
                "state": state,
                "merged": merged,
                "merged_at": merged_at,
            })
        };
        let pledge = "c".repeat(40);
        let t = |m| target(&address, &m, "me".into(), pledge.clone()).unwrap();
        let merged = t(meta("closed", true, "2026-01-01T00:00:00Z".into()));
        assert!(merged.merged && !merged.open);
        let closed = t(meta("closed", false, serde_json::Value::Null));
        assert!(!closed.merged && !closed.open);
        let open = t(meta("open", false, serde_json::Value::Null));
        assert!(!open.merged && open.open);
        // The list endpoint omits `merged` but still carries `merged_at`.
        let by_date = t(serde_json::json!({
            "base": {"repo": {"owner": {"login": "o"}, "name": "r", "id": 1}, "sha": "a".repeat(40)},
            "head": {"sha": "b".repeat(40)},
            "state": "closed",
            "merged_at": "2026-01-01T00:00:00Z",
        }));
        assert!(by_date.merged);
    }
}
