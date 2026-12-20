//! No ambient credentials, automatic redirects or address-bearing diagnostics. All
//! process output (including response headers) belongs only to this read.
mod policy;
mod response;
#[cfg(all(test, unix))]
mod tests;

use crate::process::{ProcessOutput, ProcessRequest, Runner};
use diffz_core::{
    domain::Snapshot,
    media::Budget,
    provider::Cancellation,
    review_details::description::{Access, Failure, Source, VideoPrompt, VideoSource},
};
pub(crate) use policy::{access, artifact_access, video_prompt, video_route};
use response::Kind;
use std::{
    net::IpAddr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) struct Client {
    pub(crate) resolver: PathBuf,
    pub(crate) curl: PathBuf,
}
impl Default for Client {
    fn default() -> Self {
        Self {
            resolver: if cfg!(target_os = "macos") {
                "/usr/bin/dscacheutil"
            } else {
                "/usr/bin/getent"
            }
            .into(),
            curl: "/usr/bin/curl".into(),
        }
    }
}

struct Read<'a> {
    kind: Kind,
    cancel: &'a Cancellation,
    deadline: Instant,
    headers: usize,
    bytes: usize,
}
impl<'a> Read<'a> {
    fn new(cancel: &'a Cancellation, kind: Kind) -> Self {
        Self {
            kind,
            cancel,
            deadline: Instant::now() + Duration::from_secs(20),
            headers: 32 * 1024,
            bytes: Budget::default().source_bytes as usize,
        }
    }

    fn remaining(&self) -> Result<Duration, Failure> {
        if self.cancel.cancelled() {
            return Err(Failure::Cancelled);
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .ok_or(Failure::Unavailable)
    }

    fn run(&self, mut request: ProcessRequest) -> Result<ProcessOutput, Failure> {
        request.deadline = request.deadline.min(self.remaining()?);
        let run = match self.kind {
            Kind::Video => Runner::run_video_isolated,
            Kind::Image => Runner::run_isolated,
        };
        let result = run(request, self.cancel.clone());
        self.remaining()?;
        result
            .ok()
            .filter(|r| r.status.success())
            .ok_or(Failure::Unavailable)
    }

    fn resolve(&self, client: &Client, name: &str) -> Result<IpAddr, Failure> {
        // A fully qualified name prevents the resolver appending a search domain.
        let fqdn = format!("{name}.");
        let mut req = ProcessRequest::new(client.resolver.clone());
        if cfg!(target_os = "macos") {
            req = req.args(["-q", "host", "-a", "name", &fqdn]);
        } else {
            req = req.args(["ahosts", &fqdn]);
        }
        req.deadline = Duration::from_secs(5);
        req.stdout_limit = 8192;
        req.stderr_limit = 0;
        let response = self.run(req)?;
        let output = std::str::from_utf8(&response.stdout).map_err(|_| Failure::Blocked)?;
        let mut first = None;
        for line in output.lines().filter(|line| !line.is_empty()) {
            let mut words = line.split_ascii_whitespace();
            let value = if cfg!(target_os = "macos") {
                match words.next() {
                    Some("name:" | "alias:") => continue,
                    Some("ip_address:" | "ipv6_address:") => words.next(),
                    _ => None,
                }
            } else {
                let address = words.next();
                address.filter(|_| matches!(words.next(), Some("STREAM" | "DGRAM" | "RAW")))
            };
            let ip = value
                .and_then(|s| s.parse().ok())
                .filter(|&ip| policy::public(ip))
                .ok_or(Failure::Blocked)?;
            first.get_or_insert(ip);
        }
        first.ok_or(Failure::Unavailable)
    }

    fn get(&mut self, client: &Client, name: &str, url: &str) -> Result<response::Reply, Failure> {
        if self.headers == 0 || self.bytes == 0 {
            return Err(Failure::Invalid);
        }
        let pin = match self.resolve(client, name)? {
            IpAddr::V4(v4) => format!("{name}:443:{v4}"),
            IpAddr::V6(v6) => format!("{name}:443:[{v6}]"),
        };
        // Keep the URL hostname for SNI and certificate checks. The two pipes have
        // independent aggregate budgets. --raw forbids even implicit dechunking.
        let mut req = ProcessRequest::new(client.curl.clone()).args([
            "--disable",
            "--silent",
            "--globoff",
            "--http1.1",
            "--proto",
            "=https",
            "--proxy",
            "",
            "--noproxy",
            "*",
            "--max-redirs",
            "0",
            "--raw",
            "--header",
            "Accept-Encoding: identity",
            "--connect-timeout",
            "5",
            "--speed-limit",
            "1",
            "--speed-time",
            "5",
            "--max-time",
            "20",
            "--max-filesize",
            &self.bytes.to_string(),
            "--resolve",
            &pin,
            "--dump-header",
            "/dev/stderr",
            "--config",
            "-",
        ]);
        // The literal URL grammar excludes quotes, escapes, controls and globbing.
        req.stdin = format!("url = \"{url}\"\n").into_bytes();
        req.stdout_limit = self.bytes;
        req.stderr_limit = self.headers;
        let output = self.run(req)?;
        self.headers -= output.stderr.len();
        self.bytes -= output.stdout.len();
        response::parse_for(self.kind, &output.stderr, output.stdout)
    }
}

impl Client {
    pub(crate) fn fetch_video(
        &self,
        current: &Arc<Snapshot>,
        source: &VideoSource,
        approved: VideoPrompt,
        cancel: &Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        let mut read = Read::new(cancel, Kind::Video);
        read.remaining()?;
        let prompt = video_prompt(current, source).ok_or(Failure::Blocked)?;
        if approved != prompt {
            return Err(Failure::ConsentRequired);
        }
        let initial = source.address(current).ok_or(Failure::Blocked)?;
        walk(
            &mut read,
            initial,
            !prompt.route.redirects.is_empty(),
            |read, name, url| read.get(self, name, url),
        )
    }

    pub(crate) fn fetch(
        &self,
        current: &Arc<Snapshot>,
        source: &Source,
        load: Option<Access>,
        cancel: Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        let decision = access(current, source);
        let initial = source.address(current).ok_or(Failure::Blocked)?;
        self.fetch_classified(decision, initial, load, cancel)
    }

    pub(crate) fn fetch_artifact(
        &self,
        current: &Arc<Snapshot>,
        body: &Arc<str>,
        source: &Source,
        load: Option<Access>,
        cancel: Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        let decision = artifact_access(current, body, source);
        let initial = source
            .artifact_address(current, body)
            .ok_or(Failure::Blocked)?;
        self.fetch_classified(decision, initial, load, cancel)
    }

    fn fetch_classified(
        &self,
        decision: Access,
        initial: &str,
        load: Option<Access>,
        cancel: Cancellation,
    ) -> Result<Vec<u8>, Failure> {
        let mut read = Read::new(&cancel, Kind::Image);
        read.remaining()?;
        let allow_redirect = match decision {
            Access::Blocked => return Err(Failure::Blocked),
            Access::Attachment => true,
            prompt @ Access::Load { .. } if load.as_ref() == Some(&prompt) => false,
            _ => return Err(Failure::ConsentRequired),
        };
        walk(&mut read, initial, allow_redirect, |read, name, url| {
            read.get(self, name, url)
        })
    }
}

fn walk(
    read: &mut Read<'_>,
    initial: &str,
    allow_redirect: bool,
    mut get: impl FnMut(&mut Read<'_>, &str, &str) -> Result<response::Reply, Failure>,
) -> Result<Vec<u8>, Failure> {
    let mut next = initial.to_owned();
    let mut seen = Vec::new();
    loop {
        read.remaining()?;
        let name = if seen.is_empty() {
            policy::host(&next).ok_or(Failure::Blocked)?
        } else {
            if !allow_redirect || seen.len() > 3 || seen.contains(&next) {
                return Err(Failure::Redirect);
            }
            match read.kind {
                Kind::Image => policy::redirect_host(&next),
                Kind::Video => policy::video_redirect_host(&next),
            }
            .ok_or(Failure::Redirect)?
        };
        let reply = get(read, name, &next);
        read.remaining()?;
        match reply? {
            response::Reply::Body(bytes) => return Ok(bytes),
            response::Reply::Redirect(location) => {
                seen.push(next);
                next = location;
            }
        }
    }
}
