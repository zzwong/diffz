use super::{ThreadIndex, shared_text, visible_markdown};
use crate::domain::Snapshot;
use markdown::mdast::Node;
use std::{collections::HashSet, sync::Arc};

#[derive(Debug, PartialEq, Eq)]
pub enum ThreadPart {
    Markdown(String),
    /// Original bytes between the fence lines, including the last line ending.
    Suggestion(Arc<str>),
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
                vec![ThreadPart::Markdown(visible_markdown(&comment.body))]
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
                parts.push(ThreadPart::Markdown(std::mem::take(prose)));
            }
            parts.push(ThreadPart::Suggestion(lines.into()));
        } else {
            prose.push_str(literal);
        }
    }) else {
        return vec![ThreadPart::Markdown("Markdown preview unavailable".into())];
    };
    if !tail.is_empty() {
        parts.push(ThreadPart::Markdown(tail));
    }
    parts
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
            assert_eq!(parts(body), [Markdown(visible_markdown(body))], "{body:?}");
        }
    }
}
