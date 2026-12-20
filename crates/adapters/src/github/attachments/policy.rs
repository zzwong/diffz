//! Admission uses the literal spelling, before any URL parser or HTTP client can
//! normalize it. DNS is a separate, later check, even for the two download hosts.
use diffz_core::{
    domain::Snapshot,
    review_details::description::{Access, Source, VideoPrompt, VideoRoute, VideoSource},
};
use std::{net::IpAddr, sync::Arc};

const VIDEO_DOWNLOAD: [&str; 2] = [
    "private-user-images.githubusercontent.com",
    "user-images.githubusercontent.com",
];

const IMAGE_DOWNLOAD: [&str; 3] = [
    "private-user-images.githubusercontent.com",
    "user-images.githubusercontent.com",
    "github-production-user-asset-6210df.s3.amazonaws.com",
];

fn valid_query(query: &str, allow_percent_ascii: bool) -> bool {
    let unreserved = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    let bytes = query.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if unreserved(b) || b"=&+/".contains(&b) {
            i += 1;
        } else if allow_percent_ascii && b == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            let Some((hi, lo)) = hi.zip(lo) else {
                return false;
            };
            let decoded = ((hi << 4) | lo) as u8;
            // Admit only printable non-control ASCII (e.g. %2F in presigned S3 query params).
            if !(0x20..=0x7e).contains(&decoded) {
                return false;
            }
            i += 3;
        } else {
            return false;
        }
    }
    true
}

fn parse_host(raw: &str, allow_percent_query: bool) -> Option<&str> {
    if raw.len() > 4096 {
        return None;
    }
    let (name, resource) = raw.strip_prefix("https://")?.split_once('/')?;
    let (_, tld) = name.rsplit_once('.')?;
    if name.len() > 253
        || tld.len() < 2
        || !tld.bytes().all(|c| c.is_ascii_lowercase())
        || name.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || label.starts_with("xn--")
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        || matches!(
            tld,
            "arpa"
                | "local"
                | "localhost"
                | "localdomain"
                | "internal"
                | "home"
                | "lan"
                | "onion"
                | "test"
                | "invalid"
                | "example"
                | "alt"
                | "corp"
                | "private"
        )
    {
        return None;
    }
    let (path, query) = resource.split_once('?').unwrap_or((resource, ""));
    let unreserved = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    if path
        .split('/')
        .any(|s| matches!(s, "" | "." | "..") || !s.bytes().all(unreserved))
        || path.to_ascii_lowercase().ends_with(".svg")
        || path.to_ascii_lowercase().ends_with(".svgz")
        || resource.ends_with('?')
        || !valid_query(query, allow_percent_query)
        || url::Url::parse(raw).ok()?.as_str() != raw
    {
        return None;
    }
    Some(name)
}

pub(super) fn host(raw: &str) -> Option<&str> {
    parse_host(raw, false)
}

fn attachment(raw: &str) -> bool {
    let Some(id) = raw.strip_prefix("https://github.com/user-attachments/assets/") else {
        return false;
    };
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
            }
        })
}

pub(super) fn redirect_host(raw: &str) -> Option<&str> {
    parse_host(raw, true).filter(|name| IMAGE_DOWNLOAD.contains(name))
}

pub(super) fn video_redirect_host(raw: &str) -> Option<&str> {
    host(raw).filter(|name| VIDEO_DOWNLOAD.contains(name))
}

fn github_pr(current: &Snapshot) -> bool {
    current.local.is_none()
        && current.remote.as_ref().is_some_and(|target| {
            target.provider.is_github()
                && target.repository.host == "github.com"
                && target.pr != 0
                && target.compare.is_none()
                && target.entire.is_none()
        })
}

/// VideoSource already requires a named literal upload or a numeric-ID download.
/// Intersect that grammar with the transport's ASCII policy, never image consent.
pub(crate) fn video_route(current: &Arc<Snapshot>, source: &VideoSource) -> Option<VideoRoute> {
    let raw = source.address(current)?;
    if !github_pr(current)
        || !raw.to_ascii_lowercase().ends_with(".mp4")
        || raw.contains(['?', '#'])
    {
        return None;
    }
    Some(match host(raw)? {
        "github.com" => VideoRoute {
            host: "github.com",
            redirects: &VIDEO_DOWNLOAD,
        },
        name => VideoRoute {
            host: VIDEO_DOWNLOAD.into_iter().find(|s| *s == name)?,
            redirects: &[],
        },
    })
}

pub(crate) fn video_prompt(current: &Arc<Snapshot>, source: &VideoSource) -> Option<VideoPrompt> {
    Some(VideoPrompt {
        route: video_route(current, source)?,
        source: source.clone(),
    })
}

fn classify(current: &Snapshot, raw: &str, source: &Source) -> Access {
    if !github_pr(current) {
        return Access::Blocked;
    }
    match host(raw) {
        Some("github.com") if attachment(raw) => Access::Attachment,
        Some("github.com") | None => Access::Blocked,
        Some(name)
            if IMAGE_DOWNLOAD.contains(&name) || super::super::description::sensitive_url(raw) =>
        {
            Access::Blocked
        }
        Some(name) => Access::Load {
            host: name.into(),
            source: source.clone(),
        },
    }
}

pub(crate) fn access(current: &Arc<Snapshot>, source: &Source) -> Access {
    let Some(raw) = source.address(current) else {
        return Access::Blocked;
    };
    classify(current, raw, source)
}

pub(crate) fn artifact_access(current: &Arc<Snapshot>, body: &Arc<str>, source: &Source) -> Access {
    let Some(raw) = source.artifact_address(current, body) else {
        return Access::Blocked;
    };
    classify(current, raw, source)
}

// Exclude special-purpose assignments too, not just RFC 1918 and loopback. For
// IPv6 admit only current global unicast, without transition or documentation space.
pub(super) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !matches!(
            v4.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 31, 196, _]
                | [192, 52, 193, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [192, 175, 48, _]
                | [198, 18..=19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(v6) => {
            let [first, second, third, ..] = v6.segments();
            (0x2000..=0x3fff).contains(&first)
                && (first, second, third) != (0x2620, 0x4f, 0x8000)
                && !matches!(
                    (first, second),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}
