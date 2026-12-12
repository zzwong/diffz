//! Ephemeral blocks for a pull request description. Offsets always refer to the original
//! Markdown. A text block (including a link) never authorizes a read.
use crate::{domain::Snapshot, media::Budget};
use markdown::mdast::Node;
use std::{
    ops::Range,
    sync::{Arc, Weak},
};

#[cfg(test)]
mod tests;

const MAX_BODY: usize = 128 * 1024;
const MAX_IMAGES: usize = 32;
const MAX_MARKUP: usize = 4096;

pub enum Block {
    Text(String),
    Image(Picture),
}

pub struct Picture {
    pub span: Range<usize>,
    pub alt: String,
    pub dimensions: Option<(u32, u32)>,
    pub source: Source,
}

/// Only the parser constructs references. A refresh can replace the description without
/// changing the snapshot ID. Keep neither the old review nor an address alive.
#[derive(Clone, Debug)]
pub struct Source {
    review: Weak<Snapshot>,
    address: Range<usize>,
}
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.review.ptr_eq(&other.review) && self.address == other.address
    }
}
impl Eq for Source {}

impl Source {
    /// For the adapter. The address is untrusted, even for a GitHub review.
    pub fn address<'a>(&self, current: &'a Arc<Snapshot>) -> Option<&'a str> {
        if !self.review.ptr_eq(&Arc::downgrade(current)) {
            return None;
        }
        current
            .overview
            .description
            .as_deref()?
            .get(self.address.clone())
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

fn picture(review: &Arc<Snapshot>, body: &str, node: &Node) -> Option<Picture> {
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
            if i.title.is_some() || suffix.contains(['<', '>', '\n', '\r']) {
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
    Some(Picture {
        span,
        alt: alt.into(),
        dimensions,
        source: Source {
            review: Arc::downgrade(review),
            address: start..start + src.len(),
        },
    })
}

// A saved description can predate the ingest filter. Do not turn an embedded
// payload into a clickable fallback link. Code remains literal.
fn embedded(root: &Node) -> std::collections::BTreeMap<usize, usize> {
    let mut ranges = std::collections::BTreeMap::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        let url = match node {
            Node::Image(image) => &image.url,
            Node::Link(link) => &link.url,
            Node::Definition(definition) => &definition.url,
            _ => {
                if let Some(children) = node.children() {
                    pending.extend(children);
                }
                continue;
            }
        };
        if url
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
            && let Some(pos) = node.position()
        {
            ranges.insert(pos.start.offset, pos.end.offset);
        } else if let Some(children) = node.children() {
            pending.extend(children);
        }
    }
    ranges
}

/// Parse off the UI thread. Only root blocks in the *original* tree can be pictures.
pub fn blocks(review: &Arc<Snapshot>) -> Vec<Block> {
    let Some(body) = review.overview.description.as_deref() else {
        return vec![];
    };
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
    let payloads = embedded(&root);
    let mut candidates = root
        .children()
        .into_iter()
        .flatten()
        .filter_map(|n| picture(review, body, n))
        .peekable();
    let mut blocks = Vec::new();
    let text = |blocks: &mut Vec<Block>, s: String| {
        if !s.trim().is_empty() {
            blocks.push(Block::Text(s));
        }
    };
    let mut count = 0;
    let tail = super::visible_with(body, &code, |at, visible, kept| {
        while candidates.peek().is_some_and(|p| p.span.start < at) {
            candidates.next();
        }
        if count < MAX_IMAGES && candidates.peek().is_some_and(|p| p.span.start == at) {
            let p = candidates.next()?;
            let end = p.span.end;
            text(&mut blocks, super::finish_text(visible, kept));
            blocks.push(Block::Image(p));
            count += 1;
            return Some(end);
        }
        if let Some(&end) = payloads.get(&at) {
            visible.push_str("[Image unavailable]");
            return Some(end);
        }
        // Preserve a link for an inline or table img, never another image opener.
        let rest = body[at..].strip_prefix("<img ")?;
        let end = at + 5 + rest.bytes().take(MAX_MARKUP).position(|b| b == b'>')? + 1;
        let src = tag(&body[at..end])?.src;
        if !supported(src) {
            return None;
        }
        visible.push_str("[image](");
        visible.push_str(src);
        visible.push(')');
        Some(end)
    });
    text(&mut blocks, tail);
    blocks
}
