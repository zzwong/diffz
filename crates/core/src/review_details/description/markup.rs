use super::{
    html::{self, Kind},
    video,
};
use markdown::mdast::{Definition, Node};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
};

pub(in crate::review_details) const UNAVAILABLE: &str = "[Image unavailable]";
pub(super) const ESCAPED_UNAVAILABLE: &str = r"\[Image unavailable\]";

// The pinned parser folds case and removes internal whitespace in identifiers.
const UNAVAILABLE_ID: &str = "imageunavailable";
const MAX_PASSES: usize = 8;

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
            ESCAPED_UNAVAILABLE
        } else {
            UNAVAILABLE
        }
    }

    pub fn embedded_definition(&self, d: &Definition) -> bool {
        embedded(&d.url, self.image_labels.contains(d.identifier.as_str()))
    }
}

pub(in crate::review_details) fn has_placeholder(text: &str) -> bool {
    text.contains(UNAVAILABLE) || text.contains(ESCAPED_UNAVAILABLE)
}

// Removing comments or splitting paragraphs can expose new definitions.
// Unwrapping one link can in turn activate an outer one. Bound the reparses
// as for nested images, and only pass the checked tree to the renderer.
pub(in crate::review_details) fn literal_placeholders(
    text: &mut String,
    mut root: Node,
) -> Option<Node> {
    if !has_placeholder(text) {
        return Some(root);
    }
    for pass in 0..=MAX_PASSES {
        let Some(literal) = unlink_placeholders(text, &root) else {
            return Some(root);
        };
        if pass == MAX_PASSES {
            break;
        }
        *text = literal;
        root = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).ok()?;
    }
    None
}

// Only the projected tree distinguishes a shortcut from [Guide][Image unavailable]
// or an explicit inline link. Keep the prose of links around withheld pictures.
fn unlink_placeholders(text: &str, root: &Node) -> Option<String> {
    let mut out = String::new();
    let mut kept = 0;
    for node in Document::new(root).nodes {
        if !matches!(node, Node::LinkReference(_) | Node::Link(_)) {
            continue;
        }
        let range = span(node)?;
        let raw = &text[range.clone()];
        if range.start < kept || !raw.starts_with('[') {
            continue;
        }
        let label = if raw == UNAVAILABLE {
            ESCAPED_UNAVAILABLE.into()
        } else if has_placeholder(raw)
            && let Some(label) = unlinked_label(text, node, range.start + 1)
        {
            label
        } else {
            continue;
        };
        out.push_str(&text[kept..range.start]);
        out.push_str(&label);
        kept = range.end;
    }
    if kept == 0 {
        return None;
    }
    out.push_str(&text[kept..]);
    Some(out)
}

// Only prose inside the label can be a placeholder. Leave code examples,
// destinations and the identifier of a full reference alone.
fn unlinked_label(text: &str, link: &Node, start: usize) -> Option<String> {
    let end = span(link.children()?.last()?)?.end;
    let mut label = String::new();
    let mut kept = start;
    for node in Document::new(link).nodes {
        if let Node::Text(t) = node
            && t.value.contains(UNAVAILABLE)
        {
            let range = span(node)?;
            label.push_str(&text[kept..range.start]);
            label.push_str(&text[range.clone()].replace(UNAVAILABLE, ESCAPED_UNAVAILABLE));
            kept = range.end;
        }
    }
    if kept == start {
        return None;
    }
    label.push_str(&text[kept..end]);
    Some(label)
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

#[derive(Clone, Copy)]
pub(super) enum Media {
    Image,
    Video,
}

impl Media {
    fn for_link(url: &str) -> Self {
        if video::recognized(url) {
            Self::Video
        } else {
            Self::Image
        }
    }
}

enum Replacement {
    Remove,
    Anchor,
    Unavailable(Media),
    AfterLabel(Media),
}
type Edits = Vec<(Range<usize>, Replacement)>;

// The image scanner deliberately looks through HTML. For standalone uploads
// use the same block boundaries and wrappers as the renderer.
fn filter_videos(
    body: &str,
    root: &Node,
    code: &[Range<usize>],
    signed: fn(&str) -> bool,
    edits: &mut Edits,
) -> Option<()> {
    let display;
    let ranges;
    let (tree, code) = if body.contains('<') {
        display = markdown::to_mdast(body, &markdown::ParseOptions::gfm()).ok()?;
        ranges = super::super::code_ranges(&display)?;
        (&display, ranges.as_slice())
    } else {
        (root, code)
    };
    let comments = super::super::comment_ranges(body, code);
    let containers = html::containers(body, code, &comments);
    for (start, candidate) in video::candidates(tree, body, code, &containers, signed) {
        if let video::Content::Unavailable(media) = candidate.content {
            edits.push((start..candidate.end, Replacement::Unavailable(media)));
        }
    }
    Some(())
}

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
    let nested = nested_images(body, &doc, &options, signed, 0, &mut edits);
    for node in &nested {
        if let Node::ImageReference(i) = node {
            doc.image_labels.insert(&i.identifier);
        }
        doc.nodes.push(node);
    }
    let Some(code) = super::super::code_ranges(&root) else {
        return UNAVAILABLE.into();
    };
    if (body.contains("://") || body.contains('&'))
        && filter_videos(body, &root, &code, signed, &mut edits).is_none()
    {
        return UNAVAILABLE.into();
    }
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
        embedded(url, media)
            || video::credentialed(url)
            || (signed(url) && (media || image_address(url)))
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
    for &node in &doc.nodes {
        let range = span(node).unwrap();
        let remove = match node {
            Node::Image(i) => sensitive(&i.url, true),
            Node::ImageReference(i) => labels.contains(i.identifier.as_str()),
            Node::Definition(d) if sensitive_def(d) => {
                edits.push((range, Replacement::Remove));
                continue;
            }
            Node::Link(l) => sensitive(&l.url, wraps_image(range.clone())),
            Node::LinkReference(l) => labels.contains(l.identifier.as_str()),
            Node::InlineCode(c) => {
                !c.value.contains(char::is_whitespace)
                    && signed(&c.value)
                    && image_address(&c.value)
            }
            _ => false,
        };
        if remove {
            // A repeated address is not an independent label, even in backticks.
            let destination = match node {
                Node::Link(l) => Some(&l.url),
                Node::LinkReference(l) => {
                    doc.definitions.get(l.identifier.as_str()).map(|d| &d.url)
                }
                _ => None,
            };
            let media = match node {
                Node::InlineCode(c) => Media::for_link(&c.value),
                _ => destination.map_or(Media::Image, |url| Media::for_link(url)),
            };
            let repeated = match node.children().map(Vec::as_slice) {
                Some([Node::InlineCode(c)]) => Some(&c.value) == destination,
                Some([Node::Text(t)]) => Some(&t.value) == destination,
                _ => false,
            };
            if !repeated
                && body[range.clone()].starts_with('[')
                && let Some(last) = node.children().and_then(|children| children.last())
                && let Some(label) = span(last)
            {
                edits.push((range.start..range.start + 1, Replacement::Remove));
                edits.push((label.end..range.end, Replacement::AfterLabel(media)));
            } else {
                edits.push((range, Replacement::Unavailable(media)));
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

// GFM discards an image's children when building its alt text. Turn just
// the enclosing openers into ordinary labels, keeping byte offsets, code
// and reference definitions intact. Bound the passes even for deep input.
fn nested_images(
    body: &str,
    doc: &Document<'_>,
    options: &markdown::ParseOptions,
    signed: fn(&str) -> bool,
    offset: usize,
    edits: &mut Edits,
) -> Vec<Node> {
    let parents_in = |doc: &Document<'_>| {
        doc.nodes
            .iter()
            .filter(|n| matches!(n, Node::Image(_) | Node::ImageReference(_)))
            .filter_map(|n| span(n))
            .filter(|r| body[r.start + 2..r.end].contains("!["))
            .collect::<Vec<_>>()
    };
    let mut parents = parents_in(doc);
    let mut nested = Vec::new();
    if parents.is_empty() {
        return nested;
    }
    let mut masked = body.to_owned();
    for _ in 0..MAX_PASSES {
        for r in &parents {
            masked.replace_range(r.start..r.start + 1, "x");
        }
        let Ok(root) = markdown::to_mdast(&masked, options) else {
            break;
        };
        let mut layer = Document::new(&root);
        layer.nodes.retain(|n| {
            matches!(n, Node::Image(_) | Node::ImageReference(_))
                && span(n).is_some_and(|r| html::inside(&parents, r.start))
        });
        parents = parents_in(&layer);
        nested.extend(layer.nodes.into_iter().cloned());
        if parents.is_empty() {
            return nested;
        }
    }
    // At the limit check destination tails once, rather than reparse every
    // ancestor. Withhold the unresolved image, never the surrounding prose.
    for r in parents {
        if body[r.clone()].split("](").skip(1).any(|tail| {
            let url = html::decode(tail.trim_start().trim_start_matches('<'));
            embedded(&url, true) || signed(&url)
        }) {
            edits.push((
                offset + r.start..offset + r.end,
                Replacement::Unavailable(Media::Image),
            ));
        }
    }
    nested
}

fn filter_html(
    tags: &[html::Tag<'_>],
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
                if let Some(url) = tag.sources.iter().find(|url| sensitive(url, media)) {
                    // Keep the boundary so a multiline thumbnail can't become a
                    // standalone image when the signed destination disappears.
                    edits.push((tag.span.clone(), Replacement::Anchor));
                    let at = close.map_or(tag.span.end, |t| t.span.end);
                    edits.push((at..at, Replacement::AfterLabel(Media::for_link(url))));
                }
            }
            Kind::Image | Kind::Source if tag.sources.iter().any(|url| sensitive(url, true)) => {
                edits.push((tag.span.clone(), Replacement::Unavailable(Media::Image)));
            }
            _ => (),
        }
    }
}

fn apply(body: &str, mut edits: Edits, placeholder: &str) -> String {
    // On equal spans keep the whole-line upload classification ahead of the GFM autolink.
    edits.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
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
            Replacement::Unavailable(media) | Replacement::AfterLabel(media) => {
                // Separate both sides without leaving Markdown escapes in plain copy.
                if result.ends_with(['!', ']']) || matches!(replacement, Replacement::AfterLabel(_))
                {
                    result.push(' ');
                }
                result.push_str(match media {
                    Media::Image => placeholder,
                    Media::Video => video::UNAVAILABLE,
                });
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
        || image_extension(&path)
}

pub(super) fn image_extension(lowercase_path: &str) -> bool {
    lowercase_path.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif"
        )
    })
}

fn data_examples(raw: &str, offset: usize, signed: fn(&str) -> bool, edits: &mut Edits) {
    let options = markdown::ParseOptions::gfm();
    if let Ok(root) = markdown::to_mdast(raw, &options) {
        let doc = Document::new(&root);
        let nested = nested_images(raw, &doc, &options, signed, offset, edits);
        for node in doc.nodes.into_iter().chain(&nested) {
            if let Node::Image(i) = node
                && (embedded(&i.url, true) || signed(&i.url))
                && let Some(range) = span(node)
            {
                edits.push((
                    offset + range.start..offset + range.end,
                    Replacement::Unavailable(Media::Image),
                ));
            }
        }
    }
}
