use super::html::{self, Kind};
use markdown::mdast::{Definition, Node};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
};

pub(in crate::review_details) const UNAVAILABLE: &str = "[Image unavailable]";

// The pinned parser folds case and removes internal whitespace in identifiers.
const UNAVAILABLE_ID: &str = "imageunavailable";

pub(super) fn span(node: &Node) -> Option<Range<usize>> {
    let p = node.position()?;
    Some(p.start.offset..p.end.offset)
}

pub(super) struct Document<'a> {
    pub nodes: Vec<&'a Node>,
    pub definitions: HashMap<&'a str, &'a Definition>,
    image_labels: HashSet<&'a str>,
}

impl<'a> Document<'a> {
    pub fn new(root: &'a Node) -> Self {
        let mut nodes = vec![];
        let mut definitions = HashMap::new();
        let mut image_labels = HashSet::new();
        let mut stack = vec![root];
        while let Some(node) = stack.pop() {
            match node {
                Node::Definition(d) => {
                    // GFM uses the first definition, even if it follows the reference.
                    definitions.entry(d.identifier.as_str()).or_insert(d);
                }
                Node::ImageReference(i) => {
                    image_labels.insert(i.identifier.as_str());
                }
                _ => (),
            }
            nodes.push(node);
            if let Some(children) = node.children() {
                stack.extend(children.iter().rev());
            }
        }
        Self {
            nodes,
            definitions,
            image_labels,
        }
    }

    pub fn placeholder(&self, following: &str) -> &'static str {
        if self.definitions.contains_key(UNAVAILABLE_ID) || following.starts_with(['(', '[', ':']) {
            r"\[Image unavailable\]"
        } else {
            UNAVAILABLE
        }
    }

    pub fn embedded_definition(&self, d: &Definition) -> bool {
        embedded(&d.url, self.image_labels.contains(d.identifier.as_str()))
    }
}

pub(super) fn embedded(url: &str, image: bool) -> bool {
    let prefix = if image { "data:" } else { "data:image/" };
    url.get(..prefix.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
}

/// Filter new provider descriptions only. The provider recognizes signed addresses;
/// the Markdown tree determines which original bytes belong to each occurrence.
pub fn filter_media(body: &str, signed: fn(&str) -> bool) -> String {
    filter(body, signed, false)
}

/// Plain excerpts don't interpret reference definitions or Markdown escapes.
pub fn filter_media_excerpt(body: &str, signed: fn(&str) -> bool) -> String {
    filter(body, signed, true)
}

enum Replacement {
    Remove,
    Anchor,
    Image,
    AfterLabel,
}
type Edits = Vec<(Range<usize>, Replacement)>;

fn filter(body: &str, signed: fn(&str) -> bool, plain: bool) -> String {
    let mut options = markdown::ParseOptions::gfm();
    // Only the ingest pass looks inside block HTML. Keep inline HTML enabled so
    // quoted attributes never become Markdown. The display tree is unchanged.
    options.constructs.html_flow = false;
    let Ok(root) = markdown::to_mdast(body, &options) else {
        return UNAVAILABLE.into();
    };
    let mut doc = Document::new(&root);
    let mut edits = vec![];
    let Some(code) = super::super::code_ranges(&root) else {
        return UNAVAILABLE.into();
    };
    // GFM can treat a browser-readable unquoted srcset as prose. Scan complete
    // tags independently, excluding literal code, before classifying wrappers.
    let tags = html::tags(body, 0, &code);
    let mut images = BTreeSet::new();
    for &node in &doc.nodes {
        let Some(range) = span(node) else {
            return UNAVAILABLE.into();
        };
        let raw = &body[range.clone()];
        match node {
            Node::Image(_) | Node::ImageReference(_) => {
                images.insert(range.start);
            }
            Node::Html(_) => {
                if let Some(comment) = raw.strip_prefix("<!--").and_then(|s| s.strip_suffix("-->"))
                {
                    data_examples(comment, range.start + 4, signed, &mut edits);
                }
            }
            Node::Text(_) if raw.contains(['\r', '\n']) && raw.contains("![") => {
                // Wrapped data isn't a GFM destination. Preserve byte positions while
                // checking for a complete image within this text node only.
                data_examples(
                    &raw.replace(['\r', '\n'], "_"),
                    range.start,
                    |_| false,
                    &mut edits,
                );
            }
            _ => (),
        }
    }
    for tag in &tags {
        if matches!(tag.kind, Kind::Image | Kind::Source) {
            images.insert(tag.span.start);
        }
    }
    let wraps_image = |range: Range<usize>| images.range(range).next().is_some();
    for &node in &doc.nodes {
        if let Node::LinkReference(link) = node
            && wraps_image(span(node).unwrap())
        {
            doc.image_labels.insert(&link.identifier);
        }
    }
    let sensitive = |url: &str, media: bool| {
        embedded(url, media) || (signed(url) && (media || image_address(url)))
    };
    filter_html(&tags, body.len(), wraps_image, sensitive, &mut edits);
    // Classify a long definition once, regardless of the number of shortcuts.
    let sensitive_def =
        |d: &Definition| sensitive(&d.url, doc.image_labels.contains(d.identifier.as_str()));
    let labels: HashSet<_> = doc
        .definitions
        .iter()
        .filter_map(|(&id, d)| sensitive_def(d).then_some(id))
        .collect();
    let mut link_end = 0;
    for &node in &doc.nodes {
        let range = span(node).unwrap();
        if matches!(node, Node::Link(_) | Node::LinkReference(_)) {
            link_end = range.end;
        }
        let remove = match node {
            Node::Image(i) => sensitive(&i.url, true),
            Node::ImageReference(i) => labels.contains(i.identifier.as_str()),
            Node::Definition(d) if sensitive_def(d) => {
                edits.push((range, Replacement::Remove));
                continue;
            }
            Node::Link(l) => sensitive(&l.url, wraps_image(range.clone())),
            Node::LinkReference(l) => labels.contains(l.identifier.as_str()),
            // Never redact a code-formatted label. Keep the existing guard for a
            // standalone credential URL whose signing key is percent-encoded.
            Node::InlineCode(c) if range.start >= link_end => {
                !c.value.contains(char::is_whitespace)
                    && signed(&c.value)
                    && (image_address(&c.value) || encoded_key(&c.value))
            }
            _ => false,
        };
        if remove {
            // Keep the author's label and any nested edits. Autolinks have no
            // independent label: their displayed text is the destination itself.
            if body[range.clone()].starts_with('[')
                && let Some(last) = node.children().and_then(|children| children.last())
                && let Some(label) = span(last)
            {
                edits.push((range.start..range.start + 1, Replacement::Remove));
                edits.push((label.end..range.end, Replacement::AfterLabel));
            } else {
                edits.push((range, Replacement::Image));
            }
        }
    }
    apply(
        body,
        edits,
        if plain {
            UNAVAILABLE
        } else {
            doc.placeholder("")
        },
    )
}

fn filter_html(
    tags: &[html::Tag],
    end: usize,
    wraps_image: impl Fn(Range<usize>) -> bool,
    sensitive: impl Fn(&str, bool) -> bool,
    edits: &mut Edits,
) {
    let mut anchor = None;
    for tag in tags.iter().rev() {
        match tag.kind {
            Kind::EndAnchor => anchor = Some(tag),
            Kind::Anchor => {
                let close = anchor.take();
                let media = wraps_image(tag.span.end..close.map_or(end, |t| t.span.start));
                if tag.sources.iter().any(|url| sensitive(url, media)) {
                    // Keep the boundary so a multiline thumbnail can't become a
                    // standalone image when the signed destination disappears.
                    edits.push((tag.span.clone(), Replacement::Anchor));
                    let at = close.map_or(tag.span.end, |t| t.span.end);
                    edits.push((at..at, Replacement::AfterLabel));
                }
            }
            Kind::Image | Kind::Source if tag.sources.iter().any(|url| sensitive(url, true)) => {
                edits.push((tag.span.clone(), Replacement::Image));
            }
            _ => (),
        }
    }
}

fn apply(body: &str, mut edits: Edits, placeholder: &str) -> String {
    edits.sort_unstable_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
    let mut result = String::with_capacity(body.len());
    let mut kept = 0;
    for (range, replacement) in edits {
        if range.start < kept {
            continue;
        }
        result.push_str(&body[kept..range.start]);
        match replacement {
            Replacement::Remove => (),
            Replacement::Anchor => result.push_str("<a>"),
            Replacement::Image | Replacement::AfterLabel => {
                // Separate both sides without leaving Markdown escapes in plain copy.
                if result.ends_with(['!', ']']) || matches!(replacement, Replacement::AfterLabel) {
                    result.push(' ');
                }
                result.push_str(placeholder);
                if body[range.end..].starts_with(['(', '[', ':']) {
                    result.push(' ');
                }
            }
        }
        kept = range.end;
    }
    result.push_str(&body[kept..]);
    result
}

fn encoded_key(url: &str) -> bool {
    url.split_once('?').is_some_and(|(_, query)| {
        query
            .split('&')
            .any(|pair| pair.split_once('=').is_some_and(|(k, _)| k.contains('%')))
    })
}

// A nonempty query parameter alone says nothing about an ordinary prose link.
fn image_address(url: &str) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    path.starts_with("https://private-user-images.githubusercontent.com/")
        || path.starts_with("https://user-images.githubusercontent.com/")
        || path.starts_with("https://github.com/user-attachments/assets/")
        || path.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext,
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif"
            )
        })
}

fn data_examples(raw: &str, offset: usize, signed: fn(&str) -> bool, edits: &mut Edits) {
    if let Ok(root) = markdown::to_mdast(raw, &markdown::ParseOptions::gfm()) {
        for node in Document::new(&root).nodes {
            if let Node::Image(i) = node
                && (embedded(&i.url, true) || signed(&i.url))
                && let Some(range) = span(node)
            {
                edits.push((offset + range.start..offset + range.end, Replacement::Image));
            }
        }
    }
}
