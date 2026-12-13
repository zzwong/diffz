use super::{ThreadIndex, shared_text, visible_markdown};
use crate::domain::Snapshot;
use markdown::mdast::Node;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Debug, PartialEq, Eq)]
pub enum ThreadPart {
    Markdown(ThreadProse),
    /// Original bytes between the fence lines, including the last line ending.
    Suggestion(Arc<str>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct ThreadProse {
    pub source: String,
    /// Flattening Markdown would turn definitions into visible text on the card.
    pub plain_preview: Option<String>,
}

impl From<String> for ThreadProse {
    fn from(source: String) -> Self {
        Self {
            source,
            plain_preview: None,
        }
    }
}

impl From<&str> for ThreadProse {
    fn from(source: &str) -> Self {
        source.to_owned().into()
    }
}

impl ThreadIndex {
    /// The card previews only the root, but a reply can propose a change too.
    /// Skip parsing unrelated replies until the reader opens.
    pub fn suggestion_count(&self, snapshot: &Snapshot, group: &super::ThreadGroup) -> usize {
        *group.suggestions.get_or_init(|| {
            if !group.line_thread {
                return 0;
            }
            group
                .messages
                .iter()
                .copied()
                .filter(|&i| snapshot.comments[i].body.contains("```suggestion"))
                .flat_map(|i| self.message(snapshot, i))
                .filter(|part| matches!(part, ThreadPart::Suggestion(_)))
                .count()
        })
    }

    /// Project on first use, never from a shortened preview. A refresh replaces
    /// the index even if the snapshot ID and comment IDs are unchanged.
    pub fn message(&self, snapshot: &Snapshot, index: usize) -> &[ThreadPart] {
        self.bodies[index].get_or_init(|| {
            let comment = &snapshot.comments[index];
            if self.group(comment.root_id).is_some_and(|g| g.line_thread)
                && comment.body.contains("```suggestion")
            {
                parts(&comment.body)
            } else {
                vec![ThreadPart::Markdown(visible_markdown(&comment.body).into())]
            }
        })
    }
}

fn parts(body: &str) -> Vec<ThreadPart> {
    let Ok(root) = markdown::to_mdast(body, &markdown::ParseOptions::gfm()) else {
        return vec![ThreadPart::Markdown("Markdown preview unavailable".into())];
    };
    // The parser also calls indented, nested and unterminated examples code.
    // Only consider direct children and check the literal delimiters below.
    let candidates: HashSet<_> = root
        .children()
        .into_iter()
        .flatten()
        .filter_map(|node| {
            let Node::Code(block) = node else { return None };
            (block.lang.as_deref() == Some("suggestion") && block.meta.is_none())
                .then_some(node.position()?.start.offset)
        })
        .collect();
    let mut parts = Vec::new();
    let Some(tail) = shared_text(body, &root, |at, literal, prose| {
        if candidates.contains(&at)
            && let Some(lines) = replacement(literal)
        {
            if !prose.is_empty() {
                parts.push(ThreadPart::Markdown(std::mem::take(prose).into()));
            }
            parts.push(ThreadPart::Suggestion(lines.into()));
        } else {
            prose.push_str(literal);
        }
    }) else {
        return vec![ThreadPart::Markdown("Markdown preview unavailable".into())];
    };
    if !tail.text.is_empty() {
        parts.push(ThreadPart::Markdown(tail.text.into()));
    }
    if parts.len() > 1 && body.contains("]:") {
        share_definitions(&mut parts, tail.references_resolved);
    }
    parts
}

// Parse only the visible prose, with a block boundary where each change was.
// Never import definitions from hidden comments, examples or replacement code.
fn share_definitions(parts: &mut [ThreadPart], references_resolved: bool) {
    let mut visible = String::new();
    let mut starts = Vec::new();
    for part in parts.iter() {
        starts.push(visible.len());
        match part {
            ThreadPart::Markdown(text) => visible.push_str(&text.source),
            ThreadPart::Suggestion(_) => visible.push_str("\n\n---\n\n"),
        }
    }
    let options = markdown::ParseOptions::gfm();
    let Ok(root) = markdown::to_mdast(&visible, &options) else {
        return;
    };
    let doc = super::description::Document::new(&root);
    if doc.definitions.is_empty() {
        return;
    }
    let mut seen = HashSet::new();
    let mut standalone = HashMap::new();
    let mut prefixes = vec![String::new(); parts.len()];
    // One short label can point at a very long URL. Charge each imported
    // definition once per fragment, with one allowance for the whole message.
    let mut remaining = 128 * 1024;
    for node in doc.nodes {
        let Some(pos) = node.position() else { continue };
        let i = starts.partition_point(|&start| start <= pos.start.offset) - 1;
        let ThreadPart::Markdown(prose) = &mut parts[i] else {
            continue;
        };
        let preview = prose.plain_preview.get_or_insert_default();
        match node {
            Node::Text(t) => preview.push_str(&t.value),
            Node::InlineCode(c) => preview.push_str(&c.value),
            Node::Code(c) => preview.push_str(&c.value),
            Node::Paragraph(_) | Node::Break(_) => preview.push(' '),
            // Removing comments can expose new definitions. Never import them
            // after the original tree has resolved or withheld the links.
            Node::LinkReference(_) if references_resolved => continue,
            Node::LinkReference(link) if seen.insert((i, &link.identifier)) => {
                let Some(def) = doc.definitions.get(link.identifier.as_str()) else {
                    continue;
                };
                let Some(p) = &def.position else { continue };
                if (starts[i]..starts[i] + prose.source.len()).contains(&p.start.offset) {
                    continue;
                }
                let literal = &visible[p.start.offset..p.end.offset];
                if literal.len() + 2 > remaining {
                    continue;
                }
                remaining -= literal.len() + 2;
                if *standalone
                    .entry(p.start.offset)
                    .or_insert_with(|| standalone_definition(literal, def))
                {
                    prefixes[i].push_str(literal);
                    prefixes[i].push_str("\n\n");
                }
            }
            _ => {}
        }
    }
    for (part, prefix) in parts.iter_mut().zip(prefixes) {
        if let ThreadPart::Markdown(prose) = part {
            prose.source.insert_str(0, &prefix);
        }
    }
}

// Container prefixes on continuation lines can become prose when moved
// outside a quote or list. Only reuse a self-contained definition.
fn standalone_definition(literal: &str, def: &markdown::mdast::Definition) -> bool {
    let Ok(Node::Root(parsed)) = markdown::to_mdast(literal, &markdown::ParseOptions::gfm()) else {
        return false;
    };
    matches!(parsed.children.as_slice(), [Node::Definition(d)]
        if d.identifier == def.identifier && d.url == def.url && d.title == def.title)
}

fn replacement(literal: &str) -> Option<&str> {
    let (open, rest) = literal.split_once('\n')?;
    if open.trim_end_matches([' ', '\t', '\r']) != "```suggestion" {
        return None;
    }
    let (lines, close) = rest.split_at(rest.rfind('\n').map_or(0, |i| i + 1));
    let indent = close.len() - close.trim_start_matches(' ').len();
    if indent > 3
        || close[indent..].trim_end_matches([' ', '\t']) != "```"
        || lines
            .lines()
            .any(|line| line.trim_start().starts_with("```"))
    {
        return None;
    }
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::{ThreadPart::*, *};

    #[test]
    fn literal_lines_survive_multiple_blocks_and_visible_prose() {
        let text = "π **why**<!-- private -->\r\n```suggestion\r\n\t  one  \r\n\r\n<!-- code -->\r\n```\r\n\r\n```rust\n  let x = 1;\n```\n```suggestion\n\n```\n```suggestion\n```\nAfter ![alt](a)";
        assert_eq!(
            parts(text),
            [
                Markdown("π **why**\r\n".into()),
                Suggestion("\t  one  \r\n\r\n<!-- code -->\r\n".into()),
                Markdown("\r\n\r\n```rust\n  let x = 1;\n```\n".into()),
                Suggestion("\n".into()),
                Markdown("\n".into()),
                Suggestion("".into()),
                Markdown("\nAfter [image: alt](a)".into()),
            ]
        );
    }

    #[test]
    fn reuse_only_referenced_visible_definitions_and_keep_them_out_of_the_card() {
        let body = "[**First**][OK] [ok][] [ok] [hidden] [example] [proposal]\n\n\
            ```suggestion\n[proposal]: #code\n```\n\n\
            <!--\n\n[hidden]: #secret\n\n-->\n\n\
            ```md\n[example]: #literal\n```\n\n\
            [ok]: #visible\n  \"A title\"\n[OK]: #later\n[unused]: #other\n\n![plot][ok]";
        let projected = parts(body);
        let [Markdown(first), Suggestion(_), Markdown(last)] = projected.as_slice() else {
            panic!()
        };
        assert_eq!(
            first.source,
            "[**First**](#visible) [ok](#visible) [ok](#visible) [hidden] [example] [proposal]\n\n"
        );
        assert_eq!(
            first.plain_preview.as_ref().unwrap().trim(),
            "First ok ok [hidden] [example] [proposal]"
        );
        assert!(!last.source.contains("secret"));
        assert!(last.source.contains("```md\n[example]: #literal\n```"));
        assert!(last.source.ends_with("[image: plot][ok]"));
    }

    #[test]
    fn suggestions_keep_the_original_reference_across_hidden_comments() {
        let body = "[Read][guide] [missing]\n\n\
            ```suggestion\n[guide]: #code\n```\n\n\
            <!-- note -->[guide]: #other\n\n<!-- note -->[missing]: #new\n\n\
            [guide]: #original";
        let projected = parts(body);
        let [Markdown(first), Suggestion(code), Markdown(_)] = projected.as_slice() else {
            panic!()
        };
        assert_eq!(first.source, "[Read](#original) [missing]\n\n");
        assert_eq!(code.as_ref(), "[guide]: #code\n");

        let clean = parts(
            "[**First**][OK] [ok][] [ok]\n\n```suggestion\nx\n```\n\n\
             [ok]: #visible\n  \"A title\"\n[OK]: #later",
        );
        let Markdown(first) = &clean[0] else { panic!() };
        assert_eq!(
            first.source,
            "[ok]: #visible\n  \"A title\"\n\n[**First**][OK] [ok][] [ok]\n\n"
        );
    }

    #[test]
    fn a_repeated_reference_cannot_multiply_a_long_definition_without_limit() {
        let body = format!(
            "[x]: #{}\n\n{}",
            "a".repeat(4096),
            "```suggestion\nnew\n```\n[x] [x]\n\n".repeat(200)
        );
        let mut total = 0;
        for part in parts(&body) {
            if let Markdown(text) = part {
                assert!(text.source.matches("[x]:").count() <= 1);
                total += text.source.len();
            }
        }
        assert!(total > body.len());
        assert!(total <= body.len() + 128 * 1024);
    }

    #[test]
    fn only_complete_top_level_literal_fences_qualify() {
        for body in [
            "> ```suggestion\n> example\n> ```",
            "- ```suggestion\n  example\n  ```",
            "    ```suggestion\n    example\n    ```",
            "````md\n```suggestion\nexample\n```\n````",
            "````suggestion\nexample\n````",
            "~~~suggestion\nexample\n~~~",
            "```suggestion\nexample\n````",
            "```suggestion\n```suggestion\nexample\n```\n```",
            "```suggestion\n```rust\nexample\n```\n```",
            "```suggestion\nexample\n``` trailing text\n```",
            "```suggestion\nexample\n```\tmore",
            "```suggestion\nexample\n    ```",
            "```suggestion\nexample\n``` not closed",
            "```suggestion\nexample\n``",
            "```suggestion\nexample\n",
            "```suggestion\n",
            "```suggestion plus\nexample\n```",
            "```suggestion:-1+2\nexample\n```",
            "```suggest&#105;on\nexample\n```",
            "`suggestion` and ```suggestion```",
            "why <!-- hidden\n\n```suggestion\nexample\n```\n\n-->end",
        ] {
            assert_eq!(
                parts(body),
                [Markdown(visible_markdown(body).into())],
                "{body:?}"
            );
        }
    }
}
