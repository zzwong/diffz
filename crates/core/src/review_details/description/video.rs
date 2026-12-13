mod line;

use super::{
    Block, MAX_MARKUP, Passage, html, links,
    markup::{self, Media, span},
};
use markdown::mdast::Node;
use std::{collections::BTreeMap, ops::Range};

pub(super) const UNAVAILABLE: &str = "Video unavailable";

struct Upload<'a> {
    name: &'a str,
    credentialed: bool,
}

// Recognize the authority and upload directory independently of the file type.
// Neither a split username nor decoration on the name makes userinfo safe.
fn route(raw: &str) -> Option<Upload<'_>> {
    let path = raw.split(['?', '#']).next()?;
    let (authority, path) = path.strip_prefix("https://")?.split_once('/')?;
    let host = authority.rsplit('@').next()?;
    let name = match host {
        "github.com" => path.strip_prefix("user-attachments/assets/")?,
        "user-images.githubusercontent.com" | "private-user-images.githubusercontent.com" => {
            let (id, name) = path.split_once('/')?;
            if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            name
        }
        _ => return None,
    };
    Some(Upload {
        name,
        credentialed: host != authority,
    })
}

fn video_name(name: &str) -> bool {
    !name.contains('/')
        && name.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty() && matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "mov" | "webm")
        })
}

pub(super) fn recognized(raw: &str) -> bool {
    route(&raw.to_ascii_lowercase()).is_some_and(|u| video_name(u.name))
}

// A credentialed address is never eligible, even in a saved description.
pub(super) fn credentialed(raw: &str) -> bool {
    raw.contains('@')
        && route(&raw.to_ascii_lowercase()).is_some_and(|u| u.credentialed && video_name(u.name))
}

pub(super) struct Candidate<'a> {
    pub end: usize,
    pub content: Content<'a>,
}

pub(super) enum Content<'a> {
    Card { name: &'a str, paragraph_end: usize },
    Unavailable(Media),
}

// A bare line can share a paragraph with prose. Never infer its context from
// the surrounding lines: the parser knows about lazy continuations and code.
fn children_from(nodes: &[Node], at: usize) -> Option<&[Node]> {
    let i = nodes.partition_point(|n| span(n).is_some_and(|r| r.end <= at));
    span(nodes.get(i)?)?.contains(&at).then_some(&nodes[i..])
}

fn standalone<'a>(
    root: &Node,
    start: usize,
    token: &'a str,
    prefix: usize,
    upload: Upload<'_>,
) -> Option<Candidate<'a>> {
    let at = start + prefix;
    let node @ Node::Paragraph(p) = children_from(root.children()?, at)?.first()? else {
        return None;
    };
    let (child, rest) = children_from(&p.children, at)?.split_first()?;
    let range = span(child)?;
    // A literal '<' can follow an autolink. An actual tag, code sample or
    // author link in the same run is inline content, not punctuation.
    let end = start + token.len();
    for next in rest {
        let r = span(next)?;
        if r.start >= end {
            break;
        }
        match next {
            Node::Text(_) => (),
            Node::Link(l) if token[r.start - start..].starts_with(&l.url) => (),
            _ => return None,
        }
    }
    let link = match child {
        Node::Link(l) if range.start == at => Some(l),
        Node::Text(_) => None,
        _ => return None,
    };
    // The parser may omit trailing punctuation or split the token. Either
    // spelling can justify withholding, but only an exact literal can open.
    let name = upload.name.trim_end_matches(|c: char| !c.is_alphanumeric());
    if !video_name(name)
        && (name.contains(char::is_whitespace) || !link.is_some_and(|l| recognized(&l.url)))
    {
        return None;
    }
    let literal = route(token).filter(|u| {
        link.is_some_and(|l| range.end == end && l.url == token)
            && token.len() <= MAX_MARKUP
            && !u.credentialed
            && !token.contains(['?', '#'])
            && video_name(u.name)
            && !u.name.starts_with('.')
            && u.name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_.".contains(c))
    });
    let paragraph_end = span(node)?.end;
    Some(Candidate {
        end,
        content: literal.map_or(Content::Unavailable(Media::Video), |u| Content::Card {
            name: u.name,
            paragraph_end,
        }),
    })
}

pub(super) fn candidates<'a>(
    root: &Node,
    body: &'a str,
    code: &[Range<usize>],
    containers: &[Range<usize>],
    signed: fn(&str) -> bool,
) -> BTreeMap<usize, Candidate<'a>> {
    let mut found = BTreeMap::new();
    for line in body.split(['\r', '\n']) {
        let token = line.trim();
        let Some((prefix, address, _)) = line::address(token) else {
            continue;
        };
        let folded = address.to_ascii_lowercase();
        let Some(upload) = route(&folded) else {
            continue;
        };
        let start = token.as_ptr() as usize - body.as_ptr() as usize;
        let end = start + token.len();
        if html::inside(code, start + prefix) {
            continue;
        }
        // Userinfo can split into several GFM nodes, none of which contains
        // the address. Withhold sensitive tokens even inside HTML wrappers.
        if upload.credentialed || signed(&address) {
            // Punctuation can follow the token, not precede its query or fragment.
            // Hyphens and underscores belong to the filename even at the end.
            let name = if folded.contains(['?', '#']) {
                upload.name
            } else {
                upload
                    .name
                    .trim_end_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | '_'))
            };
            let media = if markup::image_extension(name) {
                Media::Image
            } else {
                Media::Video
            };
            found.insert(
                start,
                Candidate {
                    end,
                    content: Content::Unavailable(media),
                },
            );
        } else if !html::inside(containers, start + prefix)
            && let Some(video) = standalone(root, start, token, prefix, upload)
        {
            found.insert(start, video);
        }
    }
    found
}

// A caption can lose its brackets when its destination is withheld. Escape
// the scheme before a later parse can turn the line into a card or autolink.
pub(super) fn caption(
    body: &str,
    label: Range<usize>,
    code: &[Range<usize>],
) -> Vec<(Range<usize>, &'static str)> {
    let mut edits = Vec::new();
    for line in body[label].split(['\r', '\n']) {
        let token = line.trim();
        let angle = token.strip_prefix('<').and_then(|s| s.strip_suffix('>'));
        let raw = angle.unwrap_or(token);
        let Some((_, url, colon)) = line::address(raw) else {
            continue;
        };
        let start = raw.as_ptr() as usize - body.as_ptr() as usize;
        if html::inside(code, start)
            || !recognized(url.trim_end_matches('>'))
            || url.contains(['@', '?'])
        {
            continue;
        }
        edits.push((start + colon.start..start + colon.end, "\\:"));
        // Without the autolink, inline Markdown can consume filename
        // punctuation (for example, emphasis in `_demo_.mp4`). Character
        // references already decode as literal text.
        for (offset, _) in raw.match_indices(['_', '*', '~', '`', '[', ']', '<', '>', '\\']) {
            let at = start + offset;
            edits.push((at..at, "\\"));
        }
        if angle.is_some() {
            // Autolink delimiters aren't part of the visible address.
            let end = start + raw.len();
            edits.push((start - 1..start, ""));
            edits.push((end..end + 1, ""));
        }
    }
    edits
}

#[derive(Default)]
pub(super) struct Prose {
    parts: Vec<Passage>,
    pub(super) withheld: markup::Withheld,
    continued: bool,
    cards: usize,
}

impl Prose {
    fn text(&mut self, text: String) {
        if !text.trim().is_empty() {
            self.parts.push(Passage::Text(links::checked(
                text,
                self.continued,
                std::mem::take(&mut self.withheld),
            )));
        }
        self.continued = false;
    }

    pub fn video(
        &mut self,
        review: &super::Arc<super::Snapshot>,
        body: &str,
        text: &mut String,
        offset: usize,
        video: Candidate<'_>,
    ) -> usize {
        const MAX_VIDEOS: usize = 32;
        // Count only visible cards, across all prose slots. Overflow stays in
        // the current paragraph and creates neither a section nor a focus stop.
        let (name, paragraph_end) = match video.content {
            Content::Card {
                name,
                paragraph_end,
            } if self.cards < MAX_VIDEOS => (name, paragraph_end),
            // A saved body can still hold a credentialed upload. A reference
            // definition must not turn its replacement label into a link.
            Content::Unavailable(Media::Image) => {
                self.withheld.inserted.push(text.len());
                text.push_str(markup::ESCAPED_UNAVAILABLE);
                return video.end;
            }
            _ => {
                text.push_str(UNAVAILABLE);
                return video.end;
            }
        };
        self.cards += 1;
        self.text(std::mem::take(text));
        self.parts.push(Passage::Video {
            offset,
            name: name.into(),
            source: super::VideoSource {
                literal: super::Source {
                    review: super::Arc::downgrade(review),
                    address: offset..video.end,
                },
                number: self.cards,
            },
        });
        let tail = &body[video.end..paragraph_end];
        let rest = tail.trim_start_matches([' ', '\t', '\r', '\n']);
        self.continued = !rest.is_empty();
        paragraph_end - rest.len()
    }

    pub fn finish(&mut self, text: String, blocks: &mut Vec<Block>) {
        if self.parts.is_empty() {
            if !text.trim().is_empty() {
                blocks.push(Block::Text(links::checked(
                    text,
                    false,
                    std::mem::take(&mut self.withheld),
                )));
            }
        } else {
            self.text(text);
            blocks.push(Block::WithVideos(std::mem::take(&mut self.parts)));
        }
    }
}
