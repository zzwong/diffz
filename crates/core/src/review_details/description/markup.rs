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

    // A comment can hide a definition from the original tree. Escape only
    // generated brackets, never an author's shortcut to that definition.
    pub fn projected_placeholder(&self, body: &str, comments: &[Range<usize>]) -> &'static str {
        if self.definitions.contains_key(UNAVAILABLE_ID) {
            return ESCAPED_UNAVAILABLE;
        }
        if !comments.is_empty()
            && let Ok(root) =
                markdown::to_mdast(&omit(body, comments).0, &markdown::ParseOptions::gfm())
            && Document::new(&root)
                .definitions
                .contains_key(UNAVAILABLE_ID)
        {
            return ESCAPED_UNAVAILABLE;
        }
        UNAVAILABLE
    }

    pub fn embedded_definition(&self, d: &Definition) -> bool {
        embedded(&d.url, self.image_labels.contains(d.identifier.as_str()))
    }
}

// Each gap records its projected byte offset and the cumulative bytes omitted.
// This maps link boundaries back through hidden comments without rescanning them.
fn omit(text: &str, cuts: &[Range<usize>]) -> (String, Vec<(usize, usize)>) {
    let mut out = String::with_capacity(text.len());
    let mut gaps = Vec::with_capacity(cuts.len());
    let mut kept = 0;
    for cut in cuts {
        out.push_str(&text[kept..cut.start]);
        kept = cut.end;
        gaps.push((out.len(), kept - out.len()));
    }
    out.push_str(&text[kept..]);
    (out, gaps)
}

// An author can use the same words in a real link. Only the filter knows
// which byte offsets it replaced. Unwrap links there, before saving, so
// both Description previews can render ordinary Markdown without guessing.
pub(super) fn unlink_withheld(mut text: String, mut inserted: Vec<usize>) -> Option<String> {
    if inserted.is_empty() {
        return Some(text);
    }
    for pass in 0..=MAX_PASSES {
        let options = markdown::ParseOptions::gfm();
        let mut root = markdown::to_mdast(&text, &options).ok()?;
        // Removing a comment can expose a reference definition. Check the
        // visible projection, but cut only the wrapper in the stored source.
        let mut gaps = Vec::new();
        if text.contains("<!--") {
            let comments = super::super::comment_ranges(&text, &super::super::code_ranges(&root)?);
            inserted.retain(|&p| !html::inside(&comments, p));
            let visible;
            (visible, gaps) = omit(&text, &comments);
            root = markdown::to_mdast(&visible, &options).ok()?;
        }
        let original = |at| {
            let i = gaps.partition_point(|&(pos, _)| pos <= at);
            at + if i == 0 { 0 } else { gaps[i - 1].1 }
        };
        let mut edits = Vec::new();
        let mut label_end = 0;
        for node in Document::new(&root).nodes {
            if !matches!(node, Node::Link(_) | Node::LinkReference(_)) {
                continue;
            }
            let range = span(node)?;
            let Some(last) = node.children()?.last() else {
                continue;
            };
            let start = original(range.start);
            if start < label_end {
                // GFM reports bare URLs inside the label as nested links. Escape
                // the scheme so no line of the label becomes a standalone video.
                if let Node::Link(link) = node
                    && text[start..].starts_with("https://")
                    && video::recognized(&link.url)
                {
                    let colon = start + "https".len();
                    edits.push((colon..colon, "\\"));
                }
                continue;
            }
            let end = original(span(last)?.end);
            let i = inserted.partition_point(|&p| p <= start);
            if inserted.get(i).is_some_and(|&p| p < end) && text[start..].starts_with('[') {
                label_end = end;
                // A link cannot span paragraphs. At the depth limit, anchor
                // both ends of the split to keep inline pictures inline.
                let boundary = if pass == MAX_PASSES {
                    "&#x200B;\n\n&#x200B;"
                } else {
                    ""
                };
                edits.push((start..start + 1, boundary));
                edits.push((end..original(range.end - 1) + 1, boundary));
                // Punctuation outside the wrapper can now follow the label
                // directly. Protect it before it can form a link or definition.
                for &p in inserted[i..].iter().take_while(|&&p| p < end) {
                    if text[p..].starts_with(UNAVAILABLE) {
                        edits.push((p..p + UNAVAILABLE.len(), ESCAPED_UNAVAILABLE));
                    }
                }
            }
        }
        if edits.is_empty() {
            return Some(text);
        }
        // Removing a link can expose another around it. Carry the generated
        // offsets through both deletions and escapes in the same pass.
        edits.sort_unstable_by_key(|(range, _)| range.start);
        edits.push((text.len()..text.len(), ""));
        let mut out = String::with_capacity(text.len());
        let mut kept = 0;
        let mut positions = std::mem::take(&mut inserted).into_iter().peekable();
        for (range, replacement) in edits {
            while let Some(p) = positions.next_if(|&p| p <= range.start) {
                if p >= kept {
                    inserted.push(out.len() + (p - kept));
                }
            }
            out.push_str(&text[kept..range.start]);
            out.push_str(replacement);
            kept = range.end;
        }
        text = out;
    }
    Some(text)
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
    if edits.is_empty() {
        return body.into();
    }
    let comments = if !plain && body.contains("<!--") {
        super::super::comment_ranges(body, &code)
    } else {
        vec![]
    };
    let placeholder = if plain {
        UNAVAILABLE
    } else {
        doc.projected_placeholder(body, &comments)
    };
    apply(body, edits, placeholder, plain, &comments)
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

fn apply(
    body: &str,
    mut edits: Edits,
    placeholder: &str,
    plain: bool,
    comments: &[Range<usize>],
) -> String {
    // On equal spans keep the whole-line upload classification ahead of the GFM autolink.
    edits.sort_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
    let mut result = String::with_capacity(body.len());
    let mut inserted = Vec::new();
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
                let mut before = range.start;
                let mut after = range.end;
                if matches!(media, Media::Image) && placeholder == ESCAPED_UNAVAILABLE {
                    let i = comments.partition_point(|c| c.end < before);
                    if let Some(c) = comments.get(i).filter(|c| c.end == before) {
                        before = c.start;
                    }
                    let i = comments.partition_point(|c| c.start < after);
                    if let Some(c) = comments.get(i).filter(|c| c.start == after) {
                        after = c.end;
                    }
                }
                if result.ends_with(['!', ']'])
                    || (before < range.start && body[..before].ends_with(['!', ']']))
                    || matches!(replacement, Replacement::AfterLabel(_))
                {
                    result.push(' ');
                }
                result.push_str(match media {
                    Media::Image => {
                        if !plain {
                            inserted.push(result.len());
                        }
                        placeholder
                    }
                    Media::Video => video::UNAVAILABLE,
                });
                if body[after..].starts_with(['(', '[', ':']) {
                    result.push(' ');
                }
            }
        }
        kept = range.end;
    }
    result.push_str(&body[kept..]);
    if !body.contains('[') {
        return result;
    }
    unlink_withheld(result, inserted).unwrap_or_else(|| ESCAPED_UNAVAILABLE.into())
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
