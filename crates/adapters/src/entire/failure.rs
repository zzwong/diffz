//! Failed Entire reads: what the user is told, and which reads get another
//! attempt. Only the status, the `Retry-After` and `Entire-Path` headers and
//! the problem `type` are read. Body text never reaches a message, because the
//! server controls it and it can echo request details.
use super::*;
use std::time::Instant;

/// A read is sent at most this many times.
const ATTEMPTS: u32 = 3;
/// Waits between the attempts of one read add up to at most this.
const WAIT_BUDGET: Duration = Duration::from_secs(10);
const ERRORS: &str = "https://entire.com/errors/";

/// The published problem types. A permission problem is a 404 that denies access
/// rather than a missing resource, so callers can tell storage they may not read
/// from a resource that does not exist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Problem {
    RefNotFound,
    /// An object has not reached this replica yet; the documented answer is to retry.
    ObjectMissing,
    RepoGone,
    PathNotFound,
    PermissionDenied,
}
impl Problem {
    fn parse(body: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Document {
            #[serde(rename = "type")]
            kind: String,
        }
        let document: Document = serde_json::from_slice(body).ok()?;
        let rest = document.kind.strip_prefix(ERRORS)?;
        let (group, kind) = rest.split_once('/')?;
        if group.is_empty() || group.contains('/') {
            return None;
        }
        if group == "git-read" {
            return Some(match kind {
                "ref-not-found" => Self::RefNotFound,
                "object-missing" => Self::ObjectMissing,
                "repo-gone" => Self::RepoGone,
                "path-not-found" => Self::PathNotFound,
                _ => return None,
            });
        }
        Some(match kind {
            "permission-denied"
            | "access-denied"
            | "forbidden"
            | "checkpoint-storage-inaccessible" => Self::PermissionDenied,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    Unauthorized,
    Forbidden,
    /// A 404 without a published type means no access, or none of the published causes.
    NotFound(Option<Problem>),
    /// The raw-file route resolved the ref but found no file: a 404 that names
    /// the path in `Entire-Path` and has no problem body.
    MissingFile,
    /// Seconds from `Retry-After`, when it carries a delay rather than a date.
    RateLimited(Option<u64>),
    Unavailable(Option<u64>),
    Server(u16),
    Refused(u16),
}
impl Failure {
    /// `headers` is the final response's header block. `body` is read only for its problem type.
    pub(super) fn read(status: u16, headers: &str, body: &[u8]) -> Self {
        let retry_after = header(headers, "retry-after")
            .filter(|v| !v.is_empty() && v.len() <= 9 && v.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|v| v.parse().ok());
        match status {
            401 => Self::Unauthorized,
            403 => Self::Forbidden,
            404 => match Problem::parse(body) {
                None if header(headers, "entire-path").is_some() => Self::MissingFile,
                problem => Self::NotFound(problem),
            },
            429 => Self::RateLimited(retry_after),
            503 => Self::Unavailable(retry_after),
            500..=599 => Self::Server(status),
            _ => Self::Refused(status),
        }
    }

    pub(super) fn message(self) -> String {
        match self {
            Self::Unauthorized => {
                "Entire did not accept this login; run entire login, then try again.".into()
            }
            Self::Forbidden => "Entire denied this login access to the repository; check the repository or project permissions, or switch logins with entire login.".into(),
            Self::NotFound(Some(Problem::RefNotFound)) => "Entire cannot find a branch or commit this Change needs; it may have been deleted, or the repository has no commits yet.".into(),
            Self::NotFound(Some(Problem::ObjectMissing)) => "Entire's replica has not caught up with this Change yet; try again in a minute.".into(),
            Self::NotFound(Some(Problem::RepoGone)) => {
                "The Entire repository is empty or has been deleted.".into()
            }
            Self::NotFound(Some(Problem::PathNotFound)) => {
                "Entire cannot find this path at the captured revision.".into()
            }
            Self::NotFound(Some(Problem::PermissionDenied)) => {
                "Entire denied this login access to the repository; check the repository or project permissions, or switch logins with entire login.".into()
            }
            Self::NotFound(None) => "Entire could not find this resource, or this login cannot read it; check the Change URL and your repository access.".into(),
            Self::MissingFile => "This file does not exist at the captured revision.".into(),
            Self::RateLimited(after) => {
                format!("Entire is rate limiting these reads; {}.", try_again(after))
            }
            Self::Unavailable(after) => format!(
                "Entire is temporarily unavailable or its code host is rate limiting it; {}.",
                try_again(after)
            ),
            Self::Server(status) => {
                format!("Entire could not answer this read (HTTP {status}); try again later.")
            }
            Self::Refused(status) => format!("Entire refused this read (HTTP {status})."),
        }
    }

    /// A permission refusal is not a missing resource, even when its status is 404.
    pub(super) fn is_permission_denied(self) -> bool {
        matches!(
            self,
            Self::Forbidden | Self::NotFound(Some(Problem::PermissionDenied))
        )
    }

    /// How long to wait before sending attempt `made + 1`, if another attempt is worth it.
    fn delay(self, made: u32, waited: Duration) -> Option<Duration> {
        let delay = match self {
            Self::NotFound(Some(Problem::ObjectMissing)) => Duration::from_secs(made.into()),
            Self::RateLimited(Some(seconds)) | Self::Unavailable(Some(seconds)) => {
                Duration::from_secs(seconds)
            }
            _ => return None,
        };
        (made < ATTEMPTS && waited + delay <= WAIT_BUDGET).then_some(delay)
    }
}

fn try_again(after: Option<u64>) -> String {
    match after {
        None => "try again later".into(),
        Some(0) => "try again in a moment".into(),
        Some(1) => "try again in 1 second".into(),
        Some(seconds @ 0..=90) => format!("try again in {seconds} seconds"),
        Some(seconds) => format!("try again in about {} minutes", seconds.div_ceil(60)),
    }
}

/// The status and header block of the last response in `head`. A proxy's
/// CONNECT reply or an interim response can come first.
pub(super) fn last_response(head: &str) -> Option<(u16, &str)> {
    let mut found = None;
    let mut offset = 0;
    for line in head.split_inclusive('\n') {
        offset += line.len();
        let mut words = line.split_whitespace();
        if words.next().is_some_and(|w| w.starts_with("HTTP/"))
            && let Some(status) = words.next().and_then(|s| s.parse::<u16>().ok())
        {
            found = Some((status, offset));
        }
    }
    found.map(|(status, start)| (status, &head[start..]))
}

fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers
        .lines()
        .take_while(|line| !line.trim().is_empty())
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

/// Sends `attempt` again while it fails for a reason a later attempt can fix and
/// the bound allows. Before each repeat, `current` says whether the read is
/// still wanted; `false` stops without sending it again and yields `None`.
pub(super) fn retrying_typed<T>(
    cancel: &Cancellation,
    current: &mut dyn FnMut() -> Result<bool>,
    mut attempt: impl FnMut() -> Result<std::result::Result<T, Failure>>,
) -> Result<Option<std::result::Result<T, Failure>>> {
    let mut waited = Duration::ZERO;
    let mut made = 0;
    loop {
        made += 1;
        let failure = match attempt()? {
            Ok(value) => return Ok(Some(Ok(value))),
            Err(failure) => failure,
        };
        let Some(delay) = failure.delay(made, waited) else {
            return Ok(Some(Err(failure)));
        };
        pause(delay, cancel)?;
        waited += delay;
        if !current()? {
            return Ok(None);
        }
    }
}

pub(super) fn retrying<T>(
    cancel: &Cancellation,
    current: &mut dyn FnMut() -> Result<bool>,
    attempt: impl FnMut() -> Result<std::result::Result<T, Failure>>,
) -> Result<Option<T>> {
    match retrying_typed(cancel, current, attempt)? {
        None => Ok(None),
        Some(Ok(value)) => Ok(Some(value)),
        Some(Err(failure)) => Err(failure.message().into()),
    }
}

/// `retrying` for a read that stays wanted however long it takes.
pub(super) fn retry<T>(
    cancel: &Cancellation,
    attempt: impl FnMut() -> Result<std::result::Result<T, Failure>>,
) -> Result<T> {
    retrying(cancel, &mut || Ok(true), attempt)?
        .ok_or_else(|| "Entire stopped a read that was still wanted".into())
}

fn pause(delay: Duration, cancel: &Cancellation) -> Result<()> {
    let until = Instant::now() + delay;
    loop {
        if cancel.cancelled() {
            return Err("Entire read was cancelled".into());
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(Duration::from_millis(20)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAG: &[u8] =
        br#"{"type":"https://entire.com/errors/git-read/object-missing","detail":"BODY TEXT"}"#;

    #[test]
    fn only_published_git_read_types_are_recognised() {
        for (kind, problem) in [
            ("ref-not-found", Some(Problem::RefNotFound)),
            ("object-missing", Some(Problem::ObjectMissing)),
            ("repo-gone", Some(Problem::RepoGone)),
            ("path-not-found", Some(Problem::PathNotFound)),
            ("something-new", None),
        ] {
            let body = format!(r#"{{"type":"https://entire.com/errors/git-read/{kind}"}}"#);
            assert_eq!(Problem::parse(body.as_bytes()), problem, "{kind}");
        }
        for kind in [
            "permission-denied",
            "access-denied",
            "forbidden",
            "checkpoint-storage-inaccessible",
        ] {
            let body = format!(r#"{{"type":"https://entire.com/errors/checkpoints/{kind}"}}"#);
            assert_eq!(
                Problem::parse(body.as_bytes()),
                Some(Problem::PermissionDenied),
                "{kind}"
            );
        }
        assert!(
            Failure::read(
                404,
                "",
                br#"{"type":"https://entire.com/errors/checkpoints/permission-denied"}"#
            )
            .is_permission_denied()
        );
        assert!(Failure::Forbidden.is_permission_denied());
        assert!(!Failure::read(404, "", b"").is_permission_denied());
        for body in [
            &b""[..],
            b"not json",
            br#"{"type":"about:blank"}"#,
            br#"{"type":7}"#,
            br#"{"code":"object-missing"}"#,
            br#"{"type":"https://example.com/errors/git-read/object-missing"}"#,
        ] {
            assert_eq!(Problem::parse(body), None);
        }
    }

    #[test]
    fn status_headers_and_type_choose_the_failure() {
        let missing = "entire-path: src/lib.rs\r\nEntire-Size: 0\r\n";
        assert_eq!(Failure::read(404, missing, b""), Failure::MissingFile);
        assert_eq!(
            Failure::read(404, missing, LAG),
            Failure::NotFound(Some(Problem::ObjectMissing))
        );
        assert_eq!(Failure::read(404, "", b""), Failure::NotFound(None));
        assert_eq!(
            Failure::read(429, "Retry-After: 12\r\n", b""),
            Failure::RateLimited(Some(12))
        );
        for date in ["Wed, 21 Oct 2026 07:28:00 GMT", "+5", "-1", ""] {
            assert_eq!(
                Failure::read(503, &format!("Retry-After: {date}\r\n"), b""),
                Failure::Unavailable(None),
                "{date}"
            );
        }
        // A header after the end of the block belongs to nothing.
        assert_eq!(
            Failure::read(429, "\r\nRetry-After: 3\r\n", b""),
            Failure::RateLimited(None)
        );
        assert_eq!(Failure::read(502, "", LAG), Failure::Server(502));
        assert_eq!(Failure::read(302, "", b""), Failure::Refused(302));
    }

    #[test]
    fn a_zero_retry_after_reads_as_a_moment() {
        assert_eq!(
            Failure::RateLimited(Some(0)).message(),
            "Entire is rate limiting these reads; try again in a moment."
        );
    }

    #[test]
    fn every_message_is_a_sentence_with_its_period() {
        for failure in [
            Failure::Unauthorized,
            Failure::Forbidden,
            Failure::NotFound(None),
            Failure::NotFound(Some(Problem::RefNotFound)),
            Failure::NotFound(Some(Problem::ObjectMissing)),
            Failure::NotFound(Some(Problem::RepoGone)),
            Failure::NotFound(Some(Problem::PathNotFound)),
            Failure::MissingFile,
            Failure::RateLimited(None),
            Failure::Unavailable(Some(30)),
            Failure::Server(500),
            Failure::Refused(409),
        ] {
            let message = failure.message();
            assert!(message.ends_with('.'), "{message}");
            assert!(!message.ends_with(".."), "{message}");
        }
    }

    #[test]
    fn the_last_response_block_wins() {
        let head =
            "HTTP/1.1 200 Connection established\r\n\r\nHTTP/2 429\r\nretry-after: 2\r\n\r\n";
        let (status, headers) = last_response(head).unwrap();
        assert_eq!(status, 429);
        assert_eq!(header(headers, "Retry-After"), Some("2"));
        assert_eq!(last_response("curl: (6) Could not resolve host"), None);
    }

    #[test]
    fn waits_stay_within_three_attempts_and_ten_seconds() {
        let lag = Failure::NotFound(Some(Problem::ObjectMissing));
        assert_eq!(lag.delay(1, Duration::ZERO), Some(Duration::from_secs(1)));
        assert_eq!(
            lag.delay(2, Duration::from_secs(1)),
            Some(Duration::from_secs(2))
        );
        assert_eq!(lag.delay(3, Duration::from_secs(3)), None);
        let limited = Failure::RateLimited(Some(6));
        assert_eq!(
            limited.delay(1, Duration::ZERO),
            Some(Duration::from_secs(6))
        );
        assert_eq!(limited.delay(2, Duration::from_secs(6)), None);
        assert_eq!(
            Failure::RateLimited(Some(11)).delay(1, Duration::ZERO),
            None
        );
        assert_eq!(
            Failure::Unavailable(Some(10)).delay(1, Duration::ZERO),
            Some(Duration::from_secs(10))
        );
        for failure in [
            Failure::Unauthorized,
            Failure::Forbidden,
            Failure::NotFound(None),
            Failure::NotFound(Some(Problem::RefNotFound)),
            Failure::MissingFile,
            Failure::RateLimited(None),
            Failure::Unavailable(None),
            Failure::Server(500),
        ] {
            assert_eq!(failure.delay(1, Duration::ZERO), None, "{failure:?}");
        }
    }

    #[test]
    fn a_stale_read_is_not_sent_again() {
        let mut sent = 0;
        let result = retrying(&Cancellation::default(), &mut || Ok(false), || {
            sent += 1;
            Ok::<_, AdapterError>(Err::<(), _>(Failure::RateLimited(Some(0))))
        })
        .unwrap();
        assert_eq!((result, sent), (None, 1));
    }

    #[test]
    fn cancellation_ends_a_wait() {
        let cancel = Cancellation::default();
        cancel.cancel();
        let started = Instant::now();
        let error = retry(&cancel, || {
            Ok::<_, AdapterError>(Err::<(), _>(Failure::RateLimited(Some(9))))
        })
        .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
