//! One budget per reader, shared by the inbox, snapshots, images and scopes.
//! Never cache response bodies or credentials. GitHub's primary quotas are
//! independent. A secondary limit pauses the whole host.
use super::{AdapterError, Cancellation, HttpResponse, Result};
use std::{
    collections::HashMap,
    sync::{Condvar, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

// One snapshot wave can use six slots. Concurrent opens share that ceiling.
const SLOTS: usize = 6;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Bucket {
    Core,
    Search,
    Graphql,
    Host,
}

#[derive(Default)]
struct State {
    active: usize,
    until: HashMap<(String, Bucket), Instant>,
}

#[derive(Default)]
pub(super) struct Budget {
    state: Mutex<State>,
    changed: Condvar,
}

pub(super) struct Permit<'a> {
    budget: &'a Budget,
    host: String,
    bucket: Bucket,
}

impl Budget {
    pub(super) fn acquire(
        &self,
        host: &str,
        path: &str,
        cancel: &Cancellation,
        deadline: &mut Duration,
    ) -> Result<Permit<'_>> {
        let started = Instant::now();
        let host = host.to_ascii_lowercase();
        let bucket = if path == "graphql" {
            Bucket::Graphql
        } else if path.starts_with("search/") {
            Bucket::Search
        } else {
            Bucket::Core
        };
        let mut state = self.state.lock().unwrap();
        loop {
            if cancel.cancelled() {
                return Err("process cancelled".into());
            }
            let now = Instant::now();
            state.until.retain(|_, end| *end > now);
            if let Some(until) = state
                .until
                .iter()
                .filter(|((h, b), _)| h == &host && (*b == bucket || *b == Bucket::Host))
                .map(|(_, end)| *end)
                .max()
            {
                return Err(limited(until, now));
            }
            let left = deadline
                .checked_sub(started.elapsed())
                .ok_or("GitHub request timed out waiting for a slot")?;
            if state.active < SLOTS {
                state.active += 1;
                *deadline = left;
                return Ok(Permit {
                    budget: self,
                    host,
                    bucket,
                });
            }
            // Cancellation has no notification, so bound the wait between checks.
            state = self
                .changed
                .wait_timeout(state, left.min(Duration::from_millis(50)))
                .unwrap()
                .0;
        }
    }
}

fn limited(until: Instant, now: Instant) -> AdapterError {
    AdapterError::GithubLimited((until - now).as_millis().div_ceil(1000).max(1) as u64)
}

impl Permit<'_> {
    // Record even the successful response that used the last request.
    // Only rejected reads get a diagnostic in place of the HTTP result.
    pub(super) fn observe(&self, response: &HttpResponse) -> Result<()> {
        let Some((primary, wait)) = cooldown(response, SystemTime::now()) else {
            return Ok(());
        };
        let now = Instant::now();
        let mut state = self.budget.state.lock().unwrap();
        let key = (
            self.host.clone(),
            if primary { self.bucket } else { Bucket::Host },
        );
        let end = state.until.entry(key).or_insert(now);
        *end = (*end).max(now + wait);
        if matches!(response.status, 403 | 429) {
            return Err(limited(*end, now));
        }
        Ok(())
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.budget.state.lock().unwrap().active -= 1;
        self.budget.changed.notify_all();
    }
}

fn cooldown(response: &HttpResponse, now: SystemTime) -> Option<(bool, Duration)> {
    let header = |key: &str| {
        response
            .headers
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .and_then(|(_, v)| v.trim().parse::<u64>().ok())
    };
    let primary = header("x-ratelimit-remaining") == Some(0);
    let retry = header("retry-after");
    let secondary = response.status == 429
        || (response.status == 403 && (retry.is_some() || secondary_limit(&response.body)));
    if !primary && !secondary {
        return None;
    }
    let reset = if primary {
        header("x-ratelimit-reset").map(|at| {
            at.saturating_sub(now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs())
        })
    } else {
        None
    };
    // Bound malformed server hints. A missing hint on a rejection means
    // waiting at least a minute before another user-initiated read.
    let secs = reset
        .max(retry)
        .filter(|&s| (1..=86400).contains(&s))
        .unwrap_or(60);
    Some((primary, Duration::from_secs(secs)))
}

fn secondary_limit(body: &[u8]) -> bool {
    if body.len() > 64 * 1024 {
        return false;
    }
    let Ok(error) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    error["message"]
        .as_str()
        .is_some_and(|s| s.to_ascii_lowercase().contains("secondary rate limit"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(status: u16, headers: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers.into(),
            body: Vec::new(),
        }
    }
    fn permit<'a>(budget: &'a Budget, host: &str, path: &str) -> Result<Permit<'a>> {
        budget.acquire(
            host,
            path,
            &Cancellation::default(),
            &mut Duration::from_secs(1),
        )
    }
    #[test]
    fn denied_access_is_distinct_from_rate_limiting() {
        let now = UNIX_EPOCH + Duration::from_secs(100);
        assert_eq!(
            cooldown(&response(403, "x-ratelimit-remaining: 2"), now),
            None
        );
        let mut denied = response(403, "");
        denied.body = br#"{"message":"You have exceeded a secondary rate limit."}"#.to_vec();
        assert_eq!(
            cooldown(&denied, now),
            Some((false, Duration::from_secs(60)))
        );
        for status in [200, 403, 429] {
            let r = response(
                status,
                "X-RateLimit-Remaining: 0\r\nx-RATELIMIT-reset: 320\r\nRetry-After: 3",
            );
            assert_eq!(cooldown(&r, now), Some((true, Duration::from_secs(220))));
        }
        assert_eq!(
            cooldown(&response(429, "Retry-After: 18446744073709551615"), now),
            Some((false, Duration::from_secs(60)))
        );
    }
    #[test]
    fn the_last_successful_search_only_pauses_search_on_that_host() {
        let b = Budget::default();
        permit(&b, "github.com", "search/issues?q=a")
            .unwrap()
            .observe(&response(200, "x-ratelimit-remaining: 0"))
            .unwrap();
        assert!(matches!(
            permit(&b, "GITHUB.COM", "search/issues?q=b"),
            Err(AdapterError::GithubLimited(_))
        ));
        assert!(permit(&b, "github.com", "user").is_ok());
        assert!(permit(&b, "github.com", "graphql").is_ok());
        assert!(permit(&b, "other.example", "search/issues").is_ok());
        for deadline in b.state.lock().unwrap().until.values_mut() {
            *deadline = Instant::now();
        }
        assert!(permit(&b, "github.com", "search/issues").is_ok());
    }
    #[test]
    fn concurrent_responses_cannot_shorten_a_host_pause() {
        let b = Budget::default();
        let a = permit(&b, "github.com", "user").unwrap();
        let other = permit(&b, "github.com", "repos/org/repo").unwrap();
        assert!(a.observe(&response(403, "Retry-After: 120")).is_err());
        assert!(other.observe(&response(429, "Retry-After: 1")).is_err());
        assert!(
            matches!(permit(&b,"github.com","graphql"), Err(AdapterError::GithubLimited(n)) if n>100)
        );
        assert!(permit(&b, "example.org", "graphql").is_ok());
    }
    #[test]
    fn saturation_honors_deadlines_cancellation_and_release() {
        let b = Budget::default();
        let mut slots = (0..SLOTS)
            .map(|_| permit(&b, "github.com", "user").unwrap())
            .collect::<Vec<_>>();
        let cancel = Cancellation::default();
        assert!(
            b.acquire("github.com", "user", &cancel, &mut Duration::from_millis(1))
                .is_err()
        );
        cancel.cancel();
        assert!(
            b.acquire("github.com", "user", &cancel, &mut Duration::from_secs(1))
                .is_err()
        );
        slots.pop();
        assert!(permit(&b, "github.com", "user").is_ok());
    }
}
