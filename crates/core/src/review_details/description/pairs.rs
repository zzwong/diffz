//! Annotate accepted pictures only. A gap in the original root (including a
//! comment or an unsupported image) must not disappear when prose is projected.
use super::{Block, Node};

#[derive(Clone, Copy, PartialEq)]
enum Label {
    Before,
    After,
}

fn label(text: &str) -> Option<Label> {
    let word = text.trim();
    let word = word.strip_suffix(':').unwrap_or(word);
    if word.eq_ignore_ascii_case("before") {
        Some(Label::Before)
    } else if word.eq_ignore_ascii_case("after") {
        Some(Label::After)
    } else {
        None
    }
}

// Depth zero denotes a standalone inline label, not a heading.
fn caption(node: &Node) -> Option<(Label, u8)> {
    let depth = match node {
        Node::Heading(h) => h.depth,
        Node::Paragraph(_) => 0,
        _ => return None,
    };
    let children = node.children()?.as_slice();
    let text = match children {
        [Node::Text(t)] => &t.value,
        [Node::Strong(s), ..]
            if children.len() == 1 || matches!(children, [_,Node::Text(t)] if t.value == ":") =>
        {
            match s.children.as_slice() {
                [Node::Text(t)] => &t.value,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some((label(text)?, depth))
}

pub(super) fn mark(nodes: &[Node], blocks: &mut [Block]) {
    let mut roots = nodes.iter().enumerate().peekable();
    let mut pictures = Vec::new();
    for block in blocks {
        let Block::Image(p) = block else { continue };
        while let Some(&(at, node)) = roots.peek() {
            let Some(pos) = node.position() else { return };
            if pos.start.offset > p.span.start {
                return;
            }
            roots.next();
            if pos.end.offset >= p.span.end {
                pictures.push((at, p));
                break;
            }
        }
    }
    use Label::{After, Before};
    for i in 1..pictures.len() {
        let (a, first) = &pictures[i - 1];
        let (b, second) = &pictures[i];
        let left = a.checked_sub(1).and_then(|n| caption(&nodes[n]));
        let right = caption(&nodes[b - 1]);
        let alts = (label(&first.alt), label(&second.alt));
        let paired = match (left, right) {
            (None, None) if *b == a + 1 => {
                alts == (Some(Before), Some(After))
                    && (i < 2
                        || pictures[i - 2].0 + 1 != *a
                        || label(&pictures[i - 2].1.alt) != Some(Before))
                    && !pictures
                        .get(i + 1)
                        .is_some_and(|(n, p)| *n == b + 1 && label(&p.alt) == Some(After))
            }
            (Some((Before, depth)), Some((After, other))) if *b == a + 2 && depth == other => {
                // A heading with multiple pictures does not identify a single side.
                alts.0 != Some(After)
                    && alts.1 != Some(Before)
                    && !pictures.get(i + 1).is_some_and(|(next, _)| {
                        *next == b + 1
                            || (depth > 0
                                && !nodes[b + 1..*next]
                                    .iter()
                                    .any(|n| matches!(n, Node::Heading(_))))
                    })
                    && a.checked_sub(2).and_then(|n| caption(&nodes[n])).is_none()
                    && a.checked_sub(3).and_then(|n| caption(&nodes[n])) != Some((Before, depth))
                    && nodes.get(b + 1).and_then(caption) != Some((After, depth))
            }
            _ => false,
        };
        pictures[i - 1].1.paired_before = paired;
    }
}
