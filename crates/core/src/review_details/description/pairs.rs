//! Only accepted occurrences can pair, but ambiguity belongs to the original
//! root. A competing picture may be unsupported or past the projection limit.
use super::{Block, Node, tag};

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
        Node::Paragraph(_) => 0,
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
fn image_alt(node: &Node) -> Option<&str> {
    match node {
        Node::Paragraph(p) => p.children.iter().find_map(image_alt),
        Node::Image(i) => Some(&i.alt),
        Node::ImageReference(i) => Some(&i.alt),
        Node::Html(h) if h.value.starts_with("<img ") => Some(tag(&h.value).map_or("", |t| t.alt)),
        _ => None,
    }
}

fn competing_before(prefix: &[Node]) -> bool {
    let Some((previous, rest)) = prefix.split_last() else {
        return false;
    };
    caption(previous).is_some()
        || image_alt(previous).is_some_and(|alt| {
            label(alt) == Some(BEFORE) || matches!(rest.last().and_then(caption), Some((BEFORE, _)))
        })
}

fn competing_after(tail: &[Node], depth: Option<u8>) -> bool {
    for node in tail {
        if matches!(caption(node), Some((AFTER, _))) {
            return true;
        }
        if matches!(node, Node::Heading(_)) {
            break;
        }
        if let Some(alt) = image_alt(node) {
            return depth.is_some() || label(alt) == Some(AFTER);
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
