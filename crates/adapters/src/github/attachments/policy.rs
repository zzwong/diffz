//! Admission uses the literal spelling, before any URL parser or HTTP client can
//! normalize it. DNS is a separate, later check, even for the two download hosts.
use diffz_core::{
    domain::Snapshot,
    review_details::description::{Access, Source, VideoPrompt, VideoRoute, VideoSource},
};
use std::{net::IpAddr, sync::Arc};

const DOWNLOAD: [&str; 2] = [
    "private-user-images.githubusercontent.com",
    "user-images.githubusercontent.com",
];

pub(super) fn host(raw: &str) -> Option<&str> {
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
        || !query.bytes().all(|b| unreserved(b) || b"=&+/".contains(&b))
        || url::Url::parse(raw).ok()?.as_str() != raw
    {
        return None;
    }
    Some(name)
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
    host(raw).filter(|name| DOWNLOAD.contains(name))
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
            redirects: &DOWNLOAD,
        },
        name => VideoRoute {
            host: DOWNLOAD.into_iter().find(|s| *s == name)?,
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

pub(crate) fn access(current: &Arc<Snapshot>, source: &Source) -> Access {
    if !github_pr(current) {
        return Access::Blocked;
    }
    let Some(raw) = source.address(current) else {
        return Access::Blocked;
    };
    match host(raw) {
        Some("github.com") if attachment(raw) => Access::Attachment,
        Some("github.com") | None => Access::Blocked,
        Some(name) if DOWNLOAD.contains(&name) || super::super::description::sensitive_url(raw) => {
            Access::Blocked
        }
        Some(name) => Access::Load {
            host: name.into(),
            source: source.clone(),
        },
    }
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
