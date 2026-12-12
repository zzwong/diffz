//! Only accepted occurrences can pair, but ambiguity belongs to the original
//! root. A competing picture may be unsupported or past the projection limit.
use super::{Block, Node, UNAVAILABLE, html, tag};

const BEFORE: &str = "Before";
const AFTER: &str = "After";

fn label(text: &str) -> Option<&'static str> {
    let word = text.trim();
    let word = word.strip_suffix(':').unwrap_or(word);
    [BEFORE, AFTER]
        .into_iter()
        .find(|side| word.eq_ignore_ascii_case(side))
}

// Depth zero denotes a standalone inline label, not a heading.
fn caption(node: &Node) -> Option<(&'static str, u8)> {
    let depth = match node {
        Node::Heading(h) => h.depth,
        Node::Paragraph(_) | Node::TableCell(_) => 0,
        _ => return None,
    };
    let text = match node.children()?.as_slice() {
        [Node::Text(t)] => &t.value,
        [Node::Strong(s), rest @ ..] => {
            let [Node::Text(t)] = s.children.as_slice() else {
                return None;
            };
            match rest {
                [] => &t.value,
                [Node::Text(r)] if r.value == ":" && !t.value.trim_end().ends_with(':') => &t.value,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((label(text)?, depth))
}

// Inspect syntax only. Never turn a neighbour into a Source or a read.
fn competes(root: &Node, side: &str, any_picture: bool) -> bool {
    let matches = |alt: &str| any_picture || label(alt) == Some(side);
    // A link, list or table can contain several pictures. Code is a leaf.
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node {
            Node::Image(i) if matches(&i.alt) => return true,
            Node::ImageReference(i) if matches(&i.alt) => return true,
            Node::Text(t) if any_picture && t.value.trim() == UNAVAILABLE => return true,
            Node::Html(h) if !h.value.starts_with("<!--") => {
                if html::tags(&h.value, 0, &[]).iter().any(|t| {
                    t.kind == html::Kind::Image
                        && matches(tag(&h.value[t.span.clone()]).map_or("", |img| img.alt))
                }) {
                    return true;
                }
            }
            _ => {
                if caption(node).is_some_and(|(name, _)| name == side) {
                    return true;
                }
                if let Some(children) = node.children() {
                    stack.extend(children);
                }
            }
        }
    }
    false
}

fn competing_before(prefix: &[Node]) -> bool {
    let Some((previous, rest)) = prefix.split_last() else {
        return false;
    };
    let labelled = matches!(rest.last().and_then(caption), Some((BEFORE, _)));
    caption(previous).is_some() || competes(previous, BEFORE, labelled)
}

fn competing_after(tail: &[Node], depth: Option<u8>) -> bool {
    for node in tail {
        if matches!(node, Node::Heading(_)) {
            return matches!(caption(node), Some((AFTER, _)));
        }
        if competes(node, AFTER, depth.is_some()) {
            return true;
        }
        // Only a heading can describe pictures beyond the next root block.
        if !matches!(depth, Some(1..)) {
            break;
        }
    }
    false
}

pub(super) fn mark(nodes: &[Node], blocks: &mut [Block]) {
    let mut roots = nodes.iter().enumerate();
    let mut pictures = Vec::new();
    for block in blocks {
        let Block::Image(p) = block else { continue };
        let Some((at, _)) = roots.find(|(_, n)| {
            n.position()
                .is_some_and(|pos| pos.start.offset <= p.span.start && pos.end.offset >= p.span.end)
        }) else {
            return;
        };
        let external = at.checked_sub(1).and_then(|n| caption(&nodes[n]));
        p.caption = external.map(|(side, _)| side).or_else(|| label(&p.alt));
        pictures.push((at, external, p));
    }
    for i in 1..pictures.len() {
        let (a, left, first) = &pictures[i - 1];
        let (b, right, second) = &pictures[i];
        let (start, depth) = match (left, right) {
            (None, None)
                if *b == a + 1
                    && label(&first.alt) == Some(BEFORE)
                    && label(&second.alt) == Some(AFTER) =>
            {
                (*a, None)
            }
            (Some((BEFORE, depth)), Some((AFTER, other)))
                if *b == a + 2
                    && depth == other
                    && label(&first.alt) != Some(AFTER)
                    && label(&second.alt) != Some(BEFORE) =>
            {
                (a - 1, Some(*depth))
            }
            _ => continue,
        };
        pictures[i - 1].2.paired_before =
            !competing_before(&nodes[..start]) && !competing_after(&nodes[b + 1..], depth);
    }
}
