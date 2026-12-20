//! Ephemeral blocks for a pull request description. Offsets always refer to the original
//! Markdown. A text block (including a link) never authorizes a read.
use crate::{domain::Snapshot, media::Budget};
use markdown::mdast::Node;
use std::{
    ops::Range,
    sync::{Arc, Weak},
};

pub(super) mod html;
mod links;
mod markup;
pub(super) use markup::Document;
mod pairs;
#[cfg(test)]
mod tests;
mod video;

pub(super) use links::shared_references;
pub(super) use markup::UNAVAILABLE;
pub use markup::{filter_media, filter_media_excerpt};

const MAX_BODY: usize = 128 * 1024;
const MAX_IMAGES: usize = 32;
const MAX_MARKUP: usize = 4096;

pub enum Block {
    Text(String),
    Image(Picture),
    /// Keep one prose slot between pictures: image identities use block indices.
    WithVideos(Vec<Passage>),
}

pub enum Passage {
    Text(String),
    Video {
        offset: usize,
        name: String,
        source: VideoSource,
    },
}

/// Only an admitted literal card can supply a video address. Never convert a
/// display name, image source or saved permission to a video request.
#[derive(Clone, PartialEq, Eq)]
pub struct VideoSource {
    literal: Source,
    number: usize,
}

impl VideoSource {
    pub fn number(&self) -> usize {
        self.number
    }

    pub fn address<'a>(&self, current: &'a Arc<Snapshot>) -> Option<&'a str> {
        self.literal.address(current)
    }

    pub fn offset(&self) -> usize {
        self.literal.address.start
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct VideoRoute {
    pub host: &'static str,
    pub redirects: &'static [&'static str],
}

#[derive(Clone, PartialEq, Eq)]
pub struct VideoPrompt {
    pub source: VideoSource,
    pub route: VideoRoute,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VideoFailure {
    Request,
    Preview(crate::media::video::Failure),
}

pub struct Picture {
    pub span: Range<usize>,
    pub alt: String,
    /// A source-side label remains useful even without a matching partner.
    pub caption: Option<&'static str>,
    /// The next accepted image is the matching After in the same section.
    pub paired_before: bool,
    pub dimensions: Option<(u32, u32)>,
    pub source: Source,
}

/// Only the parser constructs references. A refresh can replace the description without
/// changing the snapshot ID. Keep neither the old review nor an address alive.
#[derive(Clone, Debug)]
enum Origin {
    Description(Weak<Snapshot>),
    Artifact {
        review: Weak<Snapshot>,
        body: Weak<str>,
    },
}
impl PartialEq for Origin {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Description(a), Self::Description(b)) => a.ptr_eq(b),
            (
                Self::Artifact {
                    review: ra,
                    body: ba,
                },
                Self::Artifact {
                    review: rb,
                    body: bb,
                },
            ) => ra.ptr_eq(rb) && ba.ptr_eq(bb),
            _ => false,
        }
    }
}
impl Eq for Origin {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    origin: Origin,
    address: Range<usize>,
}

impl Source {
    pub(super) fn description(review: &Arc<Snapshot>, address: Range<usize>) -> Self {
        Self {
            origin: Origin::Description(Arc::downgrade(review)),
            address,
        }
    }

    fn artifact(review: &Arc<Snapshot>, body: &Arc<str>, address: Range<usize>) -> Self {
        Self {
            origin: Origin::Artifact {
                review: Arc::downgrade(review),
                body: Arc::downgrade(body),
            },
            address,
        }
    }

    /// For the adapter. The address is untrusted, even for a GitHub review.
    pub fn address<'a>(&self, current: &'a Arc<Snapshot>) -> Option<&'a str> {
        let Origin::Description(review) = &self.origin else {
            return None;
        };
        if !review.ptr_eq(&Arc::downgrade(current)) {
            return None;
        }
        current
            .overview
            .description
            .as_deref()?
            .get(self.address.clone())
    }

    /// Resolve an image source bound to an immutable pull request artifact revision.
    pub fn artifact_address<'a>(
        &self,
        current: &'a Arc<Snapshot>,
        body: &'a Arc<str>,
    ) -> Option<&'a str> {
        let Origin::Artifact {
            review,
            body: origin_body,
        } = &self.origin
        else {
            return None;
        };
        if !review.ptr_eq(&Arc::downgrade(current)) || !origin_body.ptr_eq(&Arc::downgrade(body)) {
            return None;
        }
        body.get(self.address.clone())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Access {
    Blocked,
    Attachment,
    Load { host: String, source: Source },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("This image source is blocked.")]
    Blocked,
    #[error("Choose Load to request this image.")]
    ConsentRequired,
    #[error("Image redirect blocked.")]
    Redirect,
    #[error("This image requires permission.")]
    Permission,
    #[error("The response is not a supported image.")]
    Invalid,
    #[error("Image unavailable.")]
    Unavailable,
    #[error("The image request was cancelled.")]
    Cancelled,
}

struct Tag<'a> {
    src: &'a str,
    alt: &'a str,
    size: Option<(u32, u32)>,
}

// Match one quoted tag, not an HTML fragment. No entities, duplicate keys, event
// handlers, CSS sizing, trailing markup or inference of missing dimensions.
fn tag(raw: &str) -> Option<Tag<'_>> {
    let mut rest = raw.strip_prefix("<img ")?.strip_suffix('>')?;
    rest = rest.strip_suffix('/').unwrap_or(rest).trim_matches(' ');
    let mut attrs = std::collections::BTreeMap::new();
    while !rest.is_empty() {
        let (key, value) = rest.split_once('=')?;
        if !matches!(key, "width" | "height" | "alt" | "src") {
            return None;
        }
        let quote = value.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
        let (value, tail) = value[1..].split_once(quote)?;
        if value.contains(['<', '>', '&'])
            || value.contains(char::is_control)
            || attrs.insert(key, value).is_some()
            || (!tail.is_empty() && !tail.starts_with(' '))
        {
            return None;
        }
        rest = tail.trim_start_matches(' ');
    }
    let budget = Budget::default();
    let dimension = |key| {
        let s: &&str = attrs.get(key)?;
        if !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<u32>()
            .ok()
            .filter(|v| (1..=budget.side).contains(v))
    };
    let size = dimension("width")
        .zip(dimension("height"))
        .filter(|&(w, h)| u64::from(w) * u64::from(h) <= budget.pixels);
    Some(Tag {
        src: attrs.get("src")?,
        alt: attrs.get("alt").copied().unwrap_or("Image"),
        size,
    })
}

fn supported(src: &str) -> bool {
    let path = src
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    src.starts_with("https://")
        && !path.ends_with(".svg")
        && !path.ends_with(".svgz")
        && !src.contains(['%', '\\', '<', '>', '"', '\'', '(', ')', '[', ']'])
        && src.bytes().all(|b| b.is_ascii_graphic())
}

fn picture(
    review: &Arc<Snapshot>,
    artifact_body: Option<&Arc<str>>,
    body: &str,
    node: &Node,
) -> Option<Picture> {
    let only = match node {
        Node::Paragraph(p) if p.children.len() == 1 => &p.children[0],
        Node::Html(_) => node,
        _ => return None,
    };
    let pos = only.position()?;
    let span = pos.start.offset..pos.end.offset;
    if span.len() > MAX_MARKUP {
        return None;
    }
    let raw = body.get(span.clone())?;
    let (alt, src, dimensions, offset) = match only {
        Node::Image(i) => {
            // A parser may unescape a destination. Require the literal bytes in the source.
            let suffix = raw
                .strip_suffix(')')?
                .strip_suffix(&i.url)?
                .strip_suffix("](")?;
            // GFM flattens nested labels into alt text and can omit inner images entirely.
            let label = suffix.strip_prefix("![")?;
            if i.title.is_some() || label.contains(['[', ']', '<', '>', '\n', '\r']) {
                return None;
            }
            (i.alt.as_str(), i.url.as_str(), None, suffix.len() + 2)
        }
        Node::Html(_) => {
            let t = tag(raw)?;
            (
                t.alt,
                t.src,
                Some(t.size?),
                t.src.as_ptr() as usize - raw.as_ptr() as usize,
            )
        }
        _ => return None,
    };
    if !supported(src) || alt.len() > 512 || alt.contains(char::is_control) {
        return None;
    }
    let start = span.start + offset;
    let range = start..start + src.len();
    let source = match artifact_body {
        Some(owned) => Source::artifact(review, owned, range),
        None => Source::description(review, range),
    };
    Some(Picture {
        span,
        alt: alt.into(),
        caption: None,
        paired_before: false,
        dimensions,
        source,
    })
}

/// Parse off the UI thread. Only root blocks in the *original* tree can be pictures.
pub fn blocks(review: &Arc<Snapshot>) -> Vec<Block> {
    let Some(body) = review.overview.description.as_deref() else {
        return vec![];
    };
    blocks_in(review, None, body)
}

/// Parse an immutable pull request artifact revision's Markdown body using the same
/// guarded parser and image extraction rules as pull request descriptions.
pub fn blocks_for_artifact(review: &Arc<Snapshot>, body: &Arc<str>) -> Vec<Block> {
    blocks_in(review, Some(body), body.as_ref())
}

fn blocks_in(review: &Arc<Snapshot>, artifact_body: Option<&Arc<str>>, body: &str) -> Vec<Block> {
    let unavailable = || vec![Block::Text("Markdown preview unavailable".into())];
    if body.len() > MAX_BODY {
        return unavailable();
    }
    let Ok(root @ Node::Root(_)) = markdown::to_mdast(body, &markdown::ParseOptions::gfm()) else {
        return unavailable();
    };
    let Some(code) = super::code_ranges(&root) else {
        return unavailable();
    };
    let comments = super::comment_ranges(body, &code);
    let Some(links) = links::Links::new(body, &root, &comments) else {
        return unavailable();
    };
    let containers = html::containers(body, &code, &comments);
    let mut candidates = root
        .children()
        .into_iter()
        .flatten()
        .filter_map(|n| picture(review, artifact_body, body, n))
        .filter(|p| !html::inside(&containers, p.span.start))
        .peekable();
    let mut blocks = Vec::new();
    let mut videos = if artifact_body.is_none() {
        video::candidates(&root, body, &code, &containers, |_| false)
    } else {
        std::collections::BTreeMap::new()
    };
    let mut prose = video::Prose::default();
    let mut count = 0;
    let (tail, _) = super::visible_with(
        body,
        &code,
        &comments,
        super::Projection::Description(&mut |at, visible| {
            while candidates.peek().is_some_and(|p| p.span.start < at) {
                candidates.next();
            }
            if count < MAX_IMAGES && candidates.peek().is_some_and(|p| p.span.start == at) {
                let p = candidates.next()?;
                let end = p.span.end;
                prose.finish(std::mem::take(visible), &mut blocks);
                blocks.push(Block::Image(p));
                count += 1;
                return Some(end);
            }
            if let Some(video) = videos.remove(&at) {
                return Some(prose.video(review, body, visible, at, video));
            }
            links.write(at, visible, &mut prose.withheld)
        }),
    );
    prose.finish(tail, &mut blocks);
    pairs::mark(root.children().unwrap(), &mut blocks);
    blocks
}
