use super::{ThreadIndex, shared_text, visible_markdown};
use crate::domain::{ProviderId, Snapshot};
use markdown::mdast::Node;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Debug, PartialEq, Eq)]
pub enum ThreadPart {
    Markdown(ThreadProse),
    Suggestion(Replacement),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Replacement {
    /// Original bytes between the fence lines, including the last line ending.
    pub text: Arc<str>,
    // GitLab measures from the commented line, even on a multiline note.
    offsets: Option<(u32, u32)>,
}

impl Replacement {
    /// The caller verifies the opening comment and looks up this entire range
    /// on the same hunk side. Never substitute the reply's coordinates.
    pub fn range(&self, start: u32, anchor: u32) -> Option<(u32, u32)> {
        if start == 0 || start > anchor {
            return None;
        }
        let Some((above, below)) = self.offsets else {
            return Some((start, anchor));
        };
        let first = anchor.checked_sub(above)?;
        (first != 0).then_some((first, anchor.checked_add(below)?))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ThreadProse {
    pub source: String,
    /// Flattening Markdown would turn definitions into visible text on the card.
    pub plain_preview: Option<String>,
    /// Keep line breaks so a code fence doesn't turn into inline text.
    pub fenced_preview: bool,
}

impl From<String> for ThreadProse {
    fn from(source: String) -> Self {
        Self {
            source,
            plain_preview: None,
            fenced_preview: false,
        }
    }
}

impl From<&str> for ThreadProse {
    fn from(source: &str) -> Self {
        source.to_owned().into()
    }
}

#[derive(Clone, Copy)]
enum FenceMode {
    Bare,
    Gitlab,
    GitlabRemoval,
}

impl super::ThreadGroup {
    fn fence_mode(&self, snapshot: &Snapshot) -> FenceMode {
        if snapshot
            .remote
            .as_ref()
            .is_none_or(|r| r.provider != ProviderId::GITLAB)
        {
            FenceMode::Bare
        } else if self.unique_root && self.end_kind == Some(crate::patch::RowKind::Removed) {
            // Only a verified deletion rules out suggestions for the discussion.
            FenceMode::GitlabRemoval
        } else {
            FenceMode::Gitlab
        }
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
            if let Some(group) = self.group(comment.root_id)
                && group.line_thread
                && comment.body.contains("```suggestion")
            {
                parts(&comment.body, group.fence_mode(snapshot))
            } else {
                vec![ThreadPart::Markdown(visible_markdown(&comment.body).into())]
            }
        })
    }
}

fn parts(body: &str, mode: FenceMode) -> Vec<ThreadPart> {
    let Ok(root) = markdown::to_mdast(body, &markdown::ParseOptions::gfm()) else {
        return vec![ThreadPart::Markdown("Markdown preview unavailable".into())];
    };
    // The parser also calls indented, nested and unterminated examples code.
    // Only consider direct children and check the literal delimiters below.
    let blocks = root.children().map(Vec::as_slice).unwrap_or_default();
    let candidates: HashMap<_, _> = blocks
        .iter()
        .enumerate()
        .filter_map(|(i, node)| {
            let Node::Code(block) = node else { return None };
            if !block.lang.as_deref()?.starts_with("suggestion") || block.meta.is_some() {
                return None;
            }
            let dangling = blocks
                .get(i + 1)
                .and_then(|next| dangling_fence(next, body));
            Some((node.position()?.start.offset, dangling))
        })
        .collect();
    let mut parts = Vec::new();
    let mut omitted_label = false;
    let Some(tail) = shared_text(body, &root, |at, literal, prose| {
        if let Some(&dangling) = candidates.get(&at)
            && let Some(fence) = suggestion_fence(literal, mode, dangling)
        {
            if matches!(mode, FenceMode::GitlabRemoval) {
                // The Markdown renderer paints language labels over the first
                // line. This tag isn't a language. Keep both fences and the code.
                omitted_label = true;
                prose.push_str(&literal[..fence.label.start]);
                prose.push_str(&literal[fence.label.end..]);
                return;
            }
            if !prose.is_empty() {
                parts.push(ThreadPart::Markdown(std::mem::take(prose).into()));
            }
            parts.push(ThreadPart::Suggestion(Replacement {
                text: fence.lines.into(),
                offsets: fence.offsets,
            }));
        } else {
            prose.push_str(literal);
        }
    }) else {
        return vec![ThreadPart::Markdown("Markdown preview unavailable".into())];
    };
    if matches!(mode, FenceMode::GitlabRemoval) {
        let fenced_preview = omitted_label || tail.text.contains("```suggestion");
        return vec![ThreadPart::Markdown(ThreadProse {
            fenced_preview,
            ..tail.text.into()
        })];
    }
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

fn offsets(info: &str) -> Option<(u32, u32)> {
    if info == "suggestion" {
        return Some((0, 0));
    }
    let suffix = info.strip_prefix("suggestion:")?;
    let (above, below) = if let Some(rest) = suffix.strip_prefix('-') {
        rest.split_once('+').unwrap_or((rest, "0"))
    } else {
        ("0", suffix.strip_prefix('+')?)
    };
    if !above
        .bytes()
        .chain(below.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some((above.parse().ok()?, below.parse().ok()?))
}

fn bare_fence(line: &str) -> usize {
    let ticks = line.trim_start_matches(' ');
    let fence = ticks.trim_end_matches([' ', '\t']);
    if line.len() - ticks.len() <= 3 && fence.bytes().all(|b| b == b'`') {
        fence.len()
    } else {
        0
    }
}

// Blank lines have no node. The next sibling's bare opener can be a stray
// outer close, but not if that sibling has a matching close of its own.
fn dangling_fence(next: &Node, body: &str) -> Option<usize> {
    let Node::Code(code) = next else { return None };
    let pos = code.position.as_ref()?;
    if code.lang.is_some() || pos.start.column > 4 {
        return None;
    }
    let mut lines = body.get(pos.start.offset..pos.end.offset)?.lines();
    let width = bare_fence(lines.next()?);
    (width >= 3
        && lines
            .next_back()
            .is_none_or(|last| bare_fence(last) < width))
    .then_some(width)
}

struct SuggestionFence<'a> {
    label: std::ops::Range<usize>,
    lines: &'a str,
    offsets: Option<(u32, u32)>,
}

fn suggestion_fence(
    literal: &str,
    mode: FenceMode,
    dangling: Option<usize>,
) -> Option<SuggestionFence<'_>> {
    // The node starts at the first backtick, after Markdown indentation. Its
    // value, unlike this slice, has already lost indentation and line endings.
    let (open, rest) = literal.split_once('\n')?;
    let info = open.trim_start_matches('`');
    let width = open.len() - info.len();
    let info = info.trim_end_matches([' ', '\t', '\r']);
    let offsets = match mode {
        FenceMode::Gitlab | FenceMode::GitlabRemoval => Some(offsets(info)?),
        FenceMode::Bare if info == "suggestion" => None,
        FenceMode::Bare => return None,
    };
    let (lines, close) = rest.split_at(rest.rfind('\n').map_or(0, |i| i + 1));
    if width < 3 || bare_fence(close) < width {
        return None;
    }
    // An example wrapped in a fence of the same length ends at its inner
    // closing delimiter. Don't promote that truncated example to a change.
    if dangling.is_some_and(|ticks| ticks >= width)
        && lines.lines().any(|line| {
            let text = line.trim_start_matches(' ');
            line.len() - text.len() <= 3 && text.starts_with(&open[..width])
        })
    {
        return None;
    }
    Some(SuggestionFence {
        label: width..width + info.len(),
        lines,
        offsets,
    })
}

#[cfg(test)]
mod tests {
    use super::{ThreadPart::*, *};

    fn parts(body: &str) -> Vec<ThreadPart> {
        super::parts(body, FenceMode::Bare)
    }

    fn change(text: &str) -> ThreadPart {
        Suggestion(Replacement {
            text: text.into(),
            offsets: None,
        })
    }

    #[test]
    fn literal_lines_survive_multiple_blocks_and_visible_prose() {
        let text = "π **why**<!-- private -->\r\n```suggestion\r\n\t  one  \r\n\r\n<!-- code -->\r\n```\r\n\r\n```rust\n  let x = 1;\n```\n```suggestion\n\n```\n```suggestion\n```\nAfter ![alt](a)";
        assert_eq!(
            parts(text),
            [
                Markdown("π **why**\r\n".into()),
                change("\t  one  \r\n\r\n<!-- code -->\r\n"),
                Markdown("\r\n\r\n```rust\n  let x = 1;\n```\n".into()),
                change("\n"),
                Markdown("\n".into()),
                change(""),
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
        assert_eq!(code.text.as_ref(), "[guide]: #code\n");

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
    fn markdown_delimiters_leave_the_source_between_them_intact() {
        for (open, source, close) in [
            ("````", "example\n", "````"),
            ("```", "example\n", "````"),
            ("```", "example\n``` trailing text\n", "```"),
            ("   ```", "    ```\n\t```\n   ```sh\n", " ```"),
            ("  ````", "```md\r\n\t\r\n  x \r\n```\r\n", "   `````\t"),
            ("`````", "````suggestion\n```\n````\n", "`````"),
        ] {
            let body = format!("π\n{open}suggestion\r\n{source}{close}\r\nAfter");
            let projected = parts(&body);
            assert_eq!(projected[1], change(source), "{body:?}");
            assert_eq!(projected[2], Markdown("\r\nAfter".into()));
        }
    }

    #[test]
    fn a_bare_neighbor_needs_its_own_matching_close() {
        let block = "```suggestion\n  ```sh\nfoo\n```";
        for dangling in [
            "   ```\t",
            "````\nother code\n```",
            "```\n    ```",
            "```\n``` text",
        ] {
            let body = format!("{block}\n \t\n\n{dangling}");
            assert_eq!(parts(&body), [Markdown(body.into())]);
        }
        for independent in [
            "```\n```",
            "   ````\t\nother code\n  `````",
            "    ```",
            "~~~\ncode",
        ] {
            let rest = format!("\n{independent}");
            assert_eq!(
                parts(&format!("{block}{rest}")),
                [change("  ```sh\nfoo\n"), Markdown(rest.into())]
            );
        }
    }

    #[test]
    fn gitlab_offsets_are_strict_and_never_clamp_a_range() {
        for info in [
            "suggestion",
            "suggestion:-0+0",
            "suggestion:-2+0",
            "suggestion:-2",
            "suggestion:+1",
            "suggestion:-1+2",
            "suggestion:-0+4294967295",
        ] {
            let body = format!("```{info}\n```");
            let projected = super::parts(&body, FenceMode::Gitlab);
            let [Suggestion(proposal)] = projected.as_slice() else {
                panic!("{body}")
            };
            assert!(proposal.text.is_empty());
            assert_eq!(
                proposal.range(1, 3),
                match info {
                    "suggestion:-2+0" | "suggestion:-2" => Some((1, 3)),
                    "suggestion:+1" => Some((3, 4)),
                    "suggestion:-1+2" => Some((2, 5)),
                    "suggestion:-0+4294967295" => None,
                    _ => Some((3, 3)),
                }
            );
            assert_eq!(proposal.range(0, 0), None);
            if info == "suggestion:-2+0" {
                assert_eq!(proposal.range(1, 2), None);
                assert_eq!(proposal.range(1, 1), None);
            }
        }
        for suffix in [
            "-1+",
            "-+1",
            "--1+2",
            "-1++2",
            "-1+2x",
            "-1+2 extra",
            "-1+2+3",
            "1+2",
            "",
            "-",
            "+",
            "++1",
            "-4294967296",
            "+4294967296",
            "-1+4294967296",
            "-4294967296+0",
            "-1&#43;2",
        ] {
            let body = format!("```suggestion:{suffix}\nexample\n```");
            assert_eq!(
                super::parts(&body, FenceMode::Gitlab),
                [Markdown(body.into())]
            );
        }
    }

    #[test]
    fn gitlab_changes_cannot_supply_or_expose_reference_definitions() {
        let body = "[Go][id] [missing]\n\n   ````suggestion:-0+1\n[id]: #code\n````\n\n<!-- note -->[missing]: #secret\n\n[id]: #original";
        let projected = super::parts(body, FenceMode::Gitlab);
        let [Markdown(first), Suggestion(_), Markdown(_)] = projected.as_slice() else {
            panic!()
        };
        assert_eq!(first.source.trim(), "[Go](#original) [missing]");
    }

    #[test]
    fn only_complete_top_level_literal_fences_qualify() {
        for body in [
            "> ```suggestion\n> example\n> ```",
            "- ```suggestion\n  example\n  ```",
            "    ```suggestion\n    example\n    ```",
            "````md\n```suggestion\nexample\n```\n````",
            "````suggestion\nexample\n```",
            "````suggestion\nexample\n```\n",
            "  ````suggestion\nexample\n    ````",
            "   ```suggestion\nexample\n\t```",
            "~~~md\n  ````suggestion\nexample\n````\n~~~",
            "~~~suggestion\nexample\n~~~",
            "```suggestion\n```suggestion\nexample\n```\n```",
            "```suggestion\n```rust\nexample\n```\n```",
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
