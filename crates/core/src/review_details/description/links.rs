use super::{
    MAX_BODY, MAX_MARKUP, html,
    markup::{self, Document, UNAVAILABLE, embedded, span},
};
use markdown::mdast::Node;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

// A short shortcut can refer to a long destination many times. Bound the sum of
// all generated link markup as well as the size of each occurrence.
#[derive(Default)]
pub(super) struct Links {
    edits: BTreeMap<usize, (usize, String)>,
    labels: markup::Labels,
    bytes: usize,
}

// The shared preview keeps reference syntax unless removing comments could
// change its meaning. It never needs the panel's image or video edits.
pub(in crate::review_details) fn shared_references(
    body: &str,
    root: &Node,
    comments: &[Range<usize>],
) -> Option<BTreeMap<usize, (usize, String)>> {
    if comments.is_empty() {
        return Some(BTreeMap::new());
    }
    Some(Links::references(body, &Document::new(root), comments)?.edits)
}

// A comment can be part of a name or title, hide a whole definition, or
// itself parse as an angle-bracket destination. Mask comments without moving
// byte offsets and check all overlaps in one parse. Only the original tree
// can choose a definition; the masked tree can only confirm its URL.
fn hidden_definitions<'a>(
    body: &str,
    doc: &Document<'a>,
    comments: &[Range<usize>],
) -> Option<HashMap<usize, &'a str>> {
    let mut hidden = HashMap::new();
    for d in doc.definitions.values() {
        let pos = d.position.as_ref()?;
        let i = comments.partition_point(|r| r.end <= pos.start.offset);
        if comments.get(i).is_some_and(|r| r.start < pos.end.offset) {
            hidden.insert(pos.start.offset, d.url.as_str());
        }
    }
    if !hidden.is_empty() {
        let mut masked = body.as_bytes().to_vec();
        for range in comments {
            masked[range.clone()].fill(b'x');
        }
        let masked = std::str::from_utf8(&masked).ok()?;
        let root = markdown::to_mdast(masked, &markdown::ParseOptions::gfm()).ok()?;
        for node in Document::new(&root).nodes {
            if let Node::Definition(d) = node {
                let start = span(node)?.start;
                if hidden.get(&start) == Some(&d.url.as_str()) {
                    hidden.remove(&start);
                }
            }
        }
    }
    Some(hidden)
}

impl Links {
    // Resolve against the original first definition, before removing comments
    // can expose a competitor or a video can split off the definition.
    fn references(body: &str, doc: &Document<'_>, comments: &[Range<usize>]) -> Option<Self> {
        let hidden = hidden_definitions(body, doc, comments)?;
        let mut destinations = HashMap::new();
        let mut links = Self::default();
        for &node in &doc.nodes {
            let Node::LinkReference(l) = node else {
                continue;
            };
            let range = span(node)?;
            if html::inside(comments, range.start) {
                continue;
            }
            let id = l.identifier.as_str();
            let url = destinations.entry(id).or_insert_with(|| {
                doc.definitions
                    .get(id)
                    .filter(|d| {
                        !doc.embedded_definition(d)
                            && d.position
                                .as_ref()
                                .is_some_and(|p| !hidden.contains_key(&p.start.offset))
                    })
                    .and_then(|d| destination(&d.url))
                    .filter(|url| url.len() + 3 <= MAX_MARKUP)
            });
            let Some(url) = url else {
                // Leaving even a shortcut can select a different definition.
                links.withhold(body, range, &l.children)?;
                continue;
            };
            // Keep the original label, including formatting and nested images.
            if let Some(last) = l.children.last() {
                let end = span(last)?.end;
                if body.get(end..range.end)?.starts_with(']') {
                    links.replace(end..range.end, format!("]({url})"));
                }
            }
            if links.bytes > MAX_BODY {
                return None;
            }
        }
        Some(links)
    }

    pub fn new(body: &str, root: &Node, comments: &[Range<usize>]) -> Option<Self> {
        let mut doc = Document::new(root);
        let mut links = Self::references(body, &doc, comments)?;
        links.labels = doc.labels(body);
        doc.definitions.retain(|_, d| {
            d.position.as_ref().is_some_and(|pos| {
                let i = comments.partition_point(|r| r.end <= pos.start.offset);
                comments.get(i).is_none_or(|r| r.start >= pos.end.offset)
            })
        });
        let mut link_end = 0;
        for &node in &doc.nodes {
            let range = span(node)?;
            // Nested links are invalid Markdown. Keep the author's outer link.
            let linked = range.start < link_end;
            if matches!(node, Node::Link(_) | Node::LinkReference(_)) {
                link_end = link_end.max(range.end);
            }
            match node {
                Node::Image(i) => links.image(range, Some(&i.alt), &i.url, linked),
                Node::ImageReference(i) => {
                    let dest = doc
                        .definitions
                        .get(i.identifier.as_str())
                        .map_or("", |d| d.url.as_str());
                    links.image(range, Some(&i.alt), dest, linked);
                }
                Node::Html(_) => {
                    for image in html::tags(&body[range.clone()], range.start, &[]) {
                        if image.kind != html::Kind::Image {
                            continue;
                        }
                        let url = match image.sources.as_slice() {
                            [url] => url.as_str(),
                            _ => "",
                        };
                        links.image(image.span, None, url, linked);
                    }
                }
                Node::Link(l) if embedded(&l.url, false) => {
                    links.withhold(body, range, &l.children)?;
                }
                Node::Definition(d) if doc.embedded_definition(d) => {
                    links.replace(range, String::new())
                }
                _ => (),
            }
            if links.bytes > MAX_BODY {
                return None;
            }
        }
        let mut projected = None;
        for (end, text) in links.edits.values_mut() {
            if text == UNAVAILABLE {
                let placeholder = if body[*end..].starts_with(['(', '[', ':']) {
                    markup::ESCAPED_UNAVAILABLE
                } else {
                    *projected.get_or_insert_with(|| doc.projected_placeholder(body, comments))
                };
                links.bytes += placeholder.len() - text.len();
                *text = placeholder.into();
            }
        }
        (links.bytes <= MAX_BODY).then_some(links)
    }

    fn withhold(&mut self, body: &str, range: Range<usize>, children: &[Node]) -> Option<()> {
        if body[range.clone()].starts_with('[')
            && let Some(last) = children.last()
        {
            self.replace(range.start..range.start + 1, String::new());
            self.replace(span(last)?.end..range.end, String::new());
        } else {
            self.replace(range, UNAVAILABLE.into());
        }
        Some(())
    }

    fn image(&mut self, range: Range<usize>, alt: Option<&str>, url: &str, linked: bool) {
        let Some(url) = destination(url).filter(|_| range.len() <= MAX_MARKUP) else {
            self.replace(range, UNAVAILABLE.into());
            return;
        };
        let mut label = String::from("image");
        if let Some(alt) = alt.filter(|a| !a.is_empty() && !a.contains("<!--")) {
            label.push_str(": ");
            for c in alt.chars() {
                if c.is_ascii_punctuation() {
                    label.push('\\');
                }
                label.push(if c.is_control() { ' ' } else { c });
            }
        }
        self.replace(
            range,
            if linked {
                label
            } else {
                format!("[{label}]({url})")
            },
        );
    }

    fn replace(&mut self, range: Range<usize>, mut text: String) {
        if text.len() > MAX_MARKUP {
            text = UNAVAILABLE.into();
        }
        self.bytes += text.len().saturating_sub(range.len());
        self.edits.insert(range.start, (range.end, text));
    }

    pub fn write(
        &self,
        at: usize,
        out: &mut String,
        withheld: &mut markup::Withheld,
    ) -> Option<usize> {
        let edit = self.edits.get(&at);
        // A resolved reference writes its own closing bracket at this offset.
        if let Some(&id) = self.labels.get(&at)
            && edit.is_none_or(|(_, text)| text.starts_with(']'))
        {
            withheld.labels.insert(out.len(), id);
        }
        let (end, text) = edit?;
        if out.ends_with('!') && text.starts_with('[') {
            out.push_str("<!---->");
        }
        if matches!(text.as_str(), UNAVAILABLE | markup::ESCAPED_UNAVAILABLE) {
            withheld.inserted.push(out.len());
        }
        out.push_str(text);
        Some(*end)
    }
}

fn destination(url: &str) -> Option<String> {
    if url.is_empty()
        || url.len() > MAX_MARKUP
        || url.contains(char::is_control)
        || url.contains("<!--")
    {
        return None;
    }
    let first = url.split(['/', '?', '#']).next()?;
    if first.contains(':')
        && !matches!(
            first.to_ascii_lowercase().as_str(),
            "https:" | "http:" | "mailto:"
        )
    {
        return None;
    }
    let mut encoded = String::new();
    for c in url.chars() {
        match c {
            '&' => encoded.push_str("&amp;"),
            '(' | ')' | '\\' | '<' | '>' | '[' | ']' | '|' | ' ' => {
                use std::fmt::Write;
                write!(encoded, "&#{};", c as u32).unwrap();
            }
            _ => encoded.push(c),
        }
    }
    Some(encoded)
}

// Removing a hidden comment or splitting a paragraph can change the next parse.
// Never promote that parse to a picture or leave a resource for the renderer.
pub(super) fn checked(text: String, continued: bool, withheld: markup::Withheld) -> String {
    let Some(mut text) = markup::unlink_withheld(text, withheld) else {
        return "Markdown preview unavailable".into();
    };
    let options = markdown::ParseOptions::gfm();
    let mut root = markdown::to_mdast(&text, &options);
    // A continuation was inline content, not the start of a definition,
    // list, fence or other block. Anchor the paragraph with zero-width text
    // only when splitting changed its kind, then check the actual rendering.
    if continued
        && let Ok(tree) = &root
        && !matches!(
            tree.children().and_then(|c| c.first()),
            Some(Node::Paragraph(_))
        )
    {
        text.insert_str(0, "&#x200B;");
        root = markdown::to_mdast(&text, &options);
    }
    if let Ok(root) = root
        && Document::new(&root).nodes.iter().all(|node| match node {
            Node::Image(_) | Node::ImageReference(_) => false,
            Node::Html(h) => {
                let html = h.value.to_ascii_lowercase();
                !html.contains("<img") && !html.contains("<image")
            }
            _ => true,
        })
    {
        text
    } else {
        "Markdown preview unavailable".into()
    }
}
