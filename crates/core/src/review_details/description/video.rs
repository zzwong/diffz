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

// A link on its own physical line can share a GFM paragraph with prose. Look
// only at direct children, before hiding comments or rewriting references.
pub(super) fn candidates<'a>(
    root: &Node,
    body: &'a str,
    containers: &[Range<usize>],
) -> BTreeMap<usize, (usize, Option<&'a str>)> {
    let mut found = BTreeMap::new();
    for node in root.children().into_iter().flatten() {
        let Node::Paragraph(p) = node else { continue };
        for child in &p.children {
            let Node::Link(link) = child else { continue };
            let Some(range) = span(child) else { continue };
            let raw = &body[range.clone()];
            if !raw.starts_with("https://") || html::inside(containers, range.start) {
                continue;
            }
            let before = body[..range.start].trim_end_matches([' ', '\t']);
            if !(before.is_empty() || before.ends_with(['\r', '\n'])) {
                continue;
            }
            // GFM leaves terminal punctuation (even a bare '?') outside the
            // autolink. Classify and consume the original token, not its prefix.
            let line = body[range.start..].split(['\r', '\n']).next().unwrap();
            let token = line.trim_end_matches([' ', '\t']);
            if token.contains(char::is_whitespace) || token.contains('<') {
                continue;
            }
            let Some(Upload { name, credentialed }) = upload(token).or_else(|| upload(raw)) else {
                continue;
            };
            // Never pass a decorated or ambiguous download address to Markdown,
            // even when opening an older snapshot that predates ingest filtering.
            let safe = !credentialed
                && token == raw
                && raw == link.url
                && !raw.contains(['?', '#'])
                && raw.len() <= MAX_MARKUP
                && !name.starts_with('.')
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "-_.".contains(c));
            let mut end = range.start + token.len();
            if safe
                && let Some(paragraph) = span(node)
                && end < paragraph.end
            {
                // A continuation can be indented like code. Drop only the gap
                // inside this paragraph, never indentation after a blank line.
                let tail = &body[end..paragraph.end];
                end += tail.len() - tail.trim_start_matches([' ', '\t', '\r', '\n']).len();
            }
            found.insert(range.start, (end, safe.then_some(name)));
        }
    }
    found
}

#[derive(Default)]
pub(super) struct Prose(Vec<Passage>);

impl Prose {
    fn text(&mut self, text: String) {
        if !text.trim().is_empty() {
            self.0.push(Passage::Text(links::checked(text)));
        }
    }

    pub fn video(&mut self, text: &mut String, offset: usize, name: &str) {
        self.text(std::mem::take(text));
        self.0.push(Passage::Video {
            offset,
            name: name.into(),
        });
    }

    pub fn finish(&mut self, text: String, blocks: &mut Vec<Block>) {
        if self.0.is_empty() {
            if !text.trim().is_empty() {
                blocks.push(Block::Text(links::checked(text)));
            }
        } else {
            self.text(text);
            blocks.push(Block::WithVideos(std::mem::take(&mut self.0)));
        }
    }
}
