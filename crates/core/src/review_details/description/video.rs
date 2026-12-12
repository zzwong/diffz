use super::{Block, MAX_MARKUP, Passage, html, links, markup::span};
use markdown::mdast::Node;
use std::{collections::BTreeMap, ops::Range};

pub(super) const UNAVAILABLE: &str = "Video unavailable";

struct Upload<'a> {
    name: &'a str,
    credentialed: bool,
}

// Check literal paths, without normalizing escapes or dot segments.
fn upload(raw: &str) -> Option<Upload<'_>> {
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
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()
        && !name.contains('/')
        && matches!(ext.to_ascii_lowercase().as_str(), "mp4" | "mov" | "webm"))
    .then_some(Upload {
        name,
        credentialed: host != authority,
    })
}

pub(super) fn recognized(raw: &str) -> bool {
    upload(raw).is_some()
}

// A credentialed address is never eligible, even in a saved description.
pub(super) fn credentialed(raw: &str) -> bool {
    raw.contains('@') && upload(raw).is_some_and(|u| u.credentialed)
}

pub(super) struct Candidate<'a> {
    pub end: usize,
    card: Option<Card<'a>>,
}

impl Candidate<'_> {
    pub fn withheld(&self) -> bool {
        self.card.is_none()
    }
}

struct Card<'a> {
    name: &'a str,
    paragraph_end: usize,
}

// A bare line can share a paragraph with prose. Never infer its context from
// the surrounding lines: the parser knows about lazy continuations and code.
fn child_at(nodes: &[Node], at: usize) -> Option<&Node> {
    let i = nodes.partition_point(|n| span(n).is_some_and(|r| r.end <= at));
    nodes
        .get(i)
        .filter(|n| span(n).is_some_and(|r| r.contains(&at)))
}

// Include GFM's trailing punctuation in the range to remove, even when
// there isn't an autolink to supply the end of the address.
fn possible_upload(token: &str) -> Option<Upload<'_>> {
    upload(token.trim_end_matches(['!', '"', '\'', ')', '*', ',', '.', ':', ';', '?', '_', '~']))
}

fn standalone<'a>(
    root: &Node,
    body: &'a str,
    start: usize,
    token: &'a str,
) -> Option<Candidate<'a>> {
    let node @ Node::Paragraph(p) = child_at(root.children()?, start)? else {
        return None;
    };
    let child = child_at(&p.children, start)?;
    let range = span(child)?;
    let (raw, exact) = match child {
        Node::Link(l) if range.start == start => {
            let raw = &body[range];
            (raw, raw == token && raw == l.url)
        }
        Node::Text(_) => (token, false),
        _ => return None,
    };
    // A parser-truncated prefix can justify withholding, never a card.
    let u = possible_upload(token).or_else(|| upload(raw))?;
    let safe = exact
        && token.ends_with(u.name)
        && !u.credentialed
        && !token.contains(['?', '#'])
        && token.len() <= MAX_MARKUP
        && !u.name.starts_with('.')
        && u.name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c));
    let paragraph_end = span(node)?.end;
    Some(Candidate {
        end: start + token.len(),
        card: safe.then_some(Card {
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
        if !token.starts_with("https://") || token.contains(char::is_whitespace) {
            continue;
        }
        let start = token.as_ptr() as usize - body.as_ptr() as usize;
        let end = start + token.len();
        if html::inside(code, start) {
            continue;
        }
        // Userinfo can split into several GFM nodes, none of which contains
        // the address. Withhold sensitive tokens even inside HTML wrappers.
        if possible_upload(token).is_some_and(|u| u.credentialed || signed(token)) {
            found.insert(start, Candidate { end, card: None });
        } else if !html::inside(containers, start)
            && !token.contains('<')
            && let Some(video) = standalone(root, body, start, token)
        {
            found.insert(start, video);
        }
    }
    found
}

#[derive(Default)]
pub(super) struct Prose {
    parts: Vec<Passage>,
    continued: bool,
    cards: usize,
}

impl Prose {
    fn text(&mut self, text: String) {
        if !text.trim().is_empty() {
            self.parts
                .push(Passage::Text(links::checked(text, self.continued)));
        }
        self.continued = false;
    }

    pub fn video(
        &mut self,
        body: &str,
        text: &mut String,
        offset: usize,
        video: Candidate<'_>,
    ) -> usize {
        const MAX_VIDEOS: usize = 32;
        // Count only visible cards, across all prose slots. Overflow stays in
        // the current paragraph and creates neither a section nor a focus stop.
        let Some(card) = video.card.filter(|_| self.cards < MAX_VIDEOS) else {
            text.push_str(UNAVAILABLE);
            return video.end;
        };
        self.cards += 1;
        self.text(std::mem::take(text));
        self.parts.push(Passage::Video {
            offset,
            name: card.name.into(),
        });
        let tail = &body[video.end..card.paragraph_end];
        let rest = tail.trim_start_matches([' ', '\t', '\r', '\n']);
        self.continued = !rest.is_empty();
        card.paragraph_end - rest.len()
    }

    pub fn finish(&mut self, text: String, blocks: &mut Vec<Block>) {
        if self.parts.is_empty() {
            if !text.trim().is_empty() {
                blocks.push(Block::Text(links::checked(text, false)));
            }
        } else {
            self.text(text);
            blocks.push(Block::WithVideos(std::mem::take(&mut self.parts)));
        }
    }
}
