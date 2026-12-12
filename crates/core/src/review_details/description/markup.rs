use super::html;
use markdown::mdast::{Definition, Node};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

pub(super) const UNAVAILABLE: &str = "[Image unavailable]";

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
        if self.definitions.contains_key(UNAVAILABLE_ID) || following.starts_with(['(', '[']) {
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
    let Ok(root) = markdown::to_mdast(body, &markdown::ParseOptions::gfm()) else {
        return UNAVAILABLE.into();
    };
    let doc = Document::new(&root);
    let mut edits = vec![];
    let sensitive = |url: &str| embedded(url, true) || signed(url);
    // Classify a long definition once, regardless of the number of shortcuts.
    let sensitive_def = |d: &Definition| doc.embedded_definition(d) || signed(&d.url);
    let labels: HashSet<_> = doc
        .definitions
        .iter()
        .filter_map(|(&id, d)| sensitive_def(d).then_some(id))
        .collect();
    for &node in &doc.nodes {
        let Some(range) = span(node) else {
            return UNAVAILABLE.into();
        };
        let raw = &body[range.clone()];
        let remove = match node {
            Node::Image(i) => sensitive(&i.url),
            Node::ImageReference(i) => labels.contains(i.identifier.as_str()),
            Node::Definition(d) if sensitive_def(d) => {
                edits.push((range, ""));
                continue;
            }
            Node::Link(l) => embedded(&l.url, false) || signed(&l.url),
            Node::LinkReference(l) => labels.contains(l.identifier.as_str()),
            // A credential URL pasted alone in backticks is still a destination.
            // Never scan the contents of a literal example for Markdown syntax.
            Node::InlineCode(c) => !c.value.contains(char::is_whitespace) && signed(&c.value),
            Node::Html(_) => {
                for image in html::images(raw, range.start) {
                    if image.sources.iter().any(|url| sensitive(url)) {
                        edits.push((image.span, UNAVAILABLE));
                    }
                }
                if let Some(comment) = raw.strip_prefix("<!--").and_then(|s| s.strip_suffix("-->"))
                {
                    data_examples(comment, range.start + 4, signed, &mut edits);
                }
                false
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
                false
            }
            _ => false,
        };
        if remove {
            edits.push((range, UNAVAILABLE));
        }
    }
    edits.sort_unstable_by_key(|(range, _)| (range.start, std::cmp::Reverse(range.end)));
    let mut result = String::with_capacity(body.len());
    let mut kept = 0;
    for (range, replacement) in edits {
        if range.start < kept {
            continue;
        }
        result.push_str(&body[kept..range.start]);
        if replacement == UNAVAILABLE {
            result.push_str(doc.placeholder(&body[range.end..]));
        } else {
            result.push_str(replacement);
        }
        kept = range.end;
    }
    result.push_str(&body[kept..]);
    result
}

fn data_examples(
    raw: &str,
    offset: usize,
    signed: fn(&str) -> bool,
    edits: &mut Vec<(Range<usize>, &'static str)>,
) {
    if let Ok(root) = markdown::to_mdast(raw, &markdown::ParseOptions::gfm()) {
        for node in Document::new(&root).nodes {
            if let Node::Image(i) = node
                && (embedded(&i.url, true) || signed(&i.url))
                && let Some(range) = span(node)
            {
                edits.push((offset + range.start..offset + range.end, UNAVAILABLE));
            }
        }
    }
}
