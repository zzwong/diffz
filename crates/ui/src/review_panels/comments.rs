//! The Comments view: the review's saved threads, conversation comments and local drafts.
use super::item::{Body, Item, item, path_budget, preview};
use crate::{
    app::Workbench,
    design::{
        ButtonStyle, ClickHandler, CodeExcerpt, Excerpt, SPACE_8, button, excerpt, note,
        panel_empty, section_heading,
    },
    theme::Ground,
};
use diffz_core::review_details::{
    ThreadGroup, ThreadLocation, ThreadPart, short_timestamp, visible_markdown,
};
use gpui_kit::{prelude::*, *};
use std::borrow::Cow;

/// How many entries one page of the list holds.
const PAGE: usize = 20;

fn thread_preview(source: &str) -> String {
    const LIMIT: usize = 180;
    let flat = preview(source, LIMIT);
    if !flat.contains('`') && !flat.contains("~~~") {
        return flat;
    }

    // A fence interrupts a paragraph. Flattening first would let a stray backtick
    // in the prose pair with a run inside the block.
    let mut rest = source;
    let mut out = String::new();
    let mut literal_widths = Vec::new();
    while let Some((part, fence)) = preview_part(&mut rest) {
        if part.trim().is_empty() {
            continue;
        }
        if !out.is_empty() {
            if out.chars().count() >= LIMIT - 1 {
                return format!("{out}…");
            }
            out.push(' ');
        }
        let available = LIMIT - out.chars().count();
        let (mut width, code) = if let Some(width) = fence {
            (width, part.as_ref())
        } else {
            let (text, cut) = inline_preview(&part, rest, available, &mut literal_widths);
            if let Some((end, next)) = text.char_indices().nth(available) {
                // Extra escapes can move the cut between a backslash and its backtick.
                let split_escape = next == '`' && text[..end].ends_with('\\');
                out.push_str(&text[..end - usize::from(split_escape)]);
                out.push('…');
                return out;
            }
            out.push_str(&text);
            let Some(span) = cut else { continue };
            span
        };

        let body = preview(code, available);
        // Generated backticks (including for tilde fences) must not pair with
        // literal runs in either the preceding prose or the code itself.
        while literal_widths.contains(&width)
            || backtick_runs(&body).any(|(_, run)| run.len() == width)
        {
            width += 1;
        }
        let budget = LIMIT.saturating_sub(out.chars().count() + 2 * width + 2);
        let cut_code = body.chars().count() > budget;
        if body.is_empty() || (cut_code && budget < 2) {
            return format!("{}…", out.trim_end());
        }
        let ticks = "`".repeat(width);
        if cut_code {
            let mut cut: String = body.chars().take(budget - 1).collect();
            // Cutting a longer run can create a delimiter too.
            if cut.len() - cut.trim_end_matches('`').len() == width {
                cut.pop();
            }
            return format!("{out}{ticks} {cut}… {ticks}");
        }
        out.push_str(&format!("{ticks} {body} {ticks}"));
    }
    out
}

fn preview_part<'a>(rest: &mut &'a str) -> Option<(Cow<'a, str>, Option<usize>)> {
    let source = *rest;
    let line = source.split_inclusive('\n').next()?;
    *rest = &source[line.len()..];
    if let Some((fence, _)) = fence_line(line) {
        let body = take_lines(rest, |line| !closes_fence(line, fence));
        if let Some(close) = rest.split_inclusive('\n').next() {
            *rest = &rest[close.len()..];
        }
        return Some((Cow::Borrowed(body), Some(fence.len())));
    }
    let quote = quote_text(line);
    let first = quote.unwrap_or(line);
    if !first.trim().is_empty() && !standalone_line(first) {
        let list = ordered_item(first).map(|(_, delimiter)| delimiter);
        let continuation = take_lines(rest, |line| {
            let line = if quote.is_some() {
                quote_text(line).unwrap_or(line)
            } else {
                line
            };
            !line.trim().is_empty()
                && fence_line(line).is_none()
                && !standalone_line(line)
                && !starts_container(line, list)
        });
        if quote.is_some() && !continuation.is_empty() {
            // Repeated quote markers are not part of a span that wraps across lines.
            let mut paragraph = line.to_owned();
            for next in continuation.lines() {
                paragraph.push_str(quote_text(next).unwrap_or(next));
                paragraph.push('\n');
            }
            return Some((Cow::Owned(paragraph), None));
        }
    }
    Some((Cow::Borrowed(&source[..source.len() - rest.len()]), None))
}

fn block_start(line: &str) -> Option<&str> {
    let start = line.trim_start_matches(' ');
    (line.len() - start.len() <= 3).then_some(start.trim_end_matches(['\r', '\n']))
}

// Headings and thematic breaks cannot share inline code with either neighbour.
fn standalone_line(line: &str) -> bool {
    let Some(start) = block_start(line) else {
        return false;
    };
    let heading = start.trim_start_matches('#');
    if (1..=6).contains(&(start.len() - heading.len())) {
        return heading.is_empty() || heading.starts_with([' ', '\t']);
    }
    let Some(marker @ (b'*' | b'-' | b'_')) = start.bytes().next() else {
        return false;
    };
    let mut count = 0;
    for byte in start.bytes() {
        if byte == marker {
            count += 1;
        } else if !matches!(byte, b' ' | b'\t') {
            return false;
        }
    }
    count >= 3
}

fn quote_text(line: &str) -> Option<&str> {
    let text = block_start(line)?.strip_prefix('>')?;
    Some(text.strip_prefix([' ', '\t']).unwrap_or(text))
}

fn ordered_item(line: &str) -> Option<(u32, char)> {
    let start = block_start(line)?;
    let tail = start.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = start.len() - tail.len();
    if !(1..=9).contains(&digits)
        || !tail.starts_with(['.', ')'])
        || !tail[1..].starts_with([' ', '\t'])
    {
        return None;
    }
    Some((start[..digits].parse().ok()?, tail.chars().next()?))
}

fn starts_container(line: &str, list: Option<char>) -> bool {
    let Some(start) = block_start(line) else {
        return false;
    };
    // Only item 1 can interrupt prose, but later siblings also end an item.
    start.starts_with('>')
        || start
            .strip_prefix(['-', '*', '+'])
            .is_some_and(|text| text.starts_with([' ', '\t']))
        || ordered_item(line)
            .is_some_and(|(number, delimiter)| number == 1 || list == Some(delimiter))
}

fn take_lines<'a>(rest: &mut &'a str, keep: impl Fn(&str) -> bool) -> &'a str {
    let len = rest
        .split_inclusive('\n')
        .take_while(|line| keep(line))
        .map(str::len)
        .sum();
    let (part, tail) = rest.split_at(len);
    *rest = tail;
    part
}

fn fence_line(line: &str) -> Option<(&str, &str)> {
    let start = block_start(line)?;
    let marker = start.chars().next()?;
    if !matches!(marker, '`' | '~') {
        return None;
    }
    let info = start.trim_start_matches(marker);
    let width = start.len() - info.len();
    (width >= 3 && (marker == '~' || !info.contains('`'))).then_some((&start[..width], info))
}

fn closes_fence(line: &str, opening: &str) -> bool {
    fence_line(line).is_some_and(|(run, info)| {
        run.starts_with(opening) && info.trim_end_matches([' ', '\t']).is_empty()
    })
}

fn backtick_runs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let start = &rest[rest.find('`')?..];
        rest = start.trim_start_matches('`');
        let prefix = &text[..text.len() - start.len()];
        Some((prefix, &start[..start.len() - rest.len()]))
    })
}

fn inline_preview<'a>(
    paragraph: &'a str,
    rest: &str,
    limit: usize,
    literal_widths: &mut Vec<usize>,
) -> (String, Option<(usize, &'a str)>) {
    let flat = preview(paragraph, limit);
    if !flat.contains('`') {
        return (flat, None);
    }
    let mut out = String::new();
    let mut copied = 0;
    let mut open = None;
    // Whitespace folding keeps runs in order, but the cut may split the last run.
    for ((prefix, shown), (before, run)) in backtick_runs(&flat).zip(backtick_runs(paragraph)) {
        out.push_str(&flat[copied..prefix.len()]);
        copied = prefix.len() + shown.len();
        if let Some((_, width, _)) = open {
            out.push_str(shown);
            if run.len() == width && shown == run && out.chars().count() <= limit {
                open = None;
            }
            continue;
        }
        let escaped = (before.len() - before.trim_end_matches('\\').len()) % 2;
        if shown != run || escaped == run.len() {
            out.push_str(shown);
            continue;
        }
        out.push_str(&shown[..escaped]);
        let ticks = &run[escaped..];
        let after = &paragraph[before.len() + run.len()..];
        if let Some((code, _)) = backtick_runs(after).find(|(_, other)| *other == ticks) {
            open = Some((out.len(), ticks.len(), code));
            out.push_str(ticks);
        } else if backtick_runs(rest).any(|(_, other)| other == ticks) {
            // Escapes can show up verbatim in math and links. Only add them
            // when joining blocks would let this run pair with a later one.
            out.push_str(&"\\`".repeat(ticks.len()));
        } else {
            literal_widths.push(ticks.len());
            out.push_str(ticks);
        }
    }
    if let Some((start, width, code)) = open {
        out.truncate(start);
        return (out, Some((width, code)));
    }
    out.push_str(&flat[copied..]);
    (out, None)
}

/// `1 message`, `3 messages`.
fn messages(count: usize) -> String {
    diffz_core::plural::count(count, "message", "messages")
}

/// The list includes edits that are still in memory, even after a failed write.
fn comment_counts(drafts: usize, threads: usize, conversation: usize) -> String {
    use diffz_core::plural::count;
    format!(
        "{} · {} · {}",
        count(drafts, "local draft", "local drafts"),
        count(threads, "review thread", "review threads"),
        count(
            conversation,
            "conversation comment",
            "conversation comments"
        ),
    )
}

impl Workbench {
    pub(super) fn thread_source(&self, group: &ThreadGroup, suggestion: bool) -> Option<Excerpt> {
        let active = self.active.as_ref()?;
        let comment = &active.snapshot.comments[group.root];
        match active.threads.location(comment.root_id) {
            ThreadLocation::Line(p) if group.line_thread && group.unique_root => {
                use diffz_core::domain::{ProviderId, Side};
                let (side, start, end) = if suggestion
                    && p.side == Side::Left
                    && active
                        .snapshot
                        .remote
                        .as_ref()
                        .is_some_and(|r| r.provider == ProviderId::GITLAB)
                {
                    // Resolution verified both coordinates on the same context
                    // row. GitLab offsets start at new_line, not the left span.
                    let refs = comment.gitlab_refs.as_ref()?;
                    if !refs.position_has_new_line {
                        return None;
                    }
                    let new_line = refs.other_line?;
                    (Side::Right, new_line, new_line)
                } else {
                    (p.side, comment.start_line.unwrap_or(p.line), p.line)
                };
                Some(Excerpt::new(
                    &active.excerpts,
                    &active.snapshot,
                    &self.registry,
                    &p.file,
                    side,
                    start,
                    end,
                ))
            }
            _ => None,
        }
    }

    pub(super) fn thread_excerpt(&self, group: &ThreadGroup) -> Option<CodeExcerpt> {
        let comment = &self.active.as_ref()?.snapshot.comments[group.root];
        group.line_thread.then(|| {
            excerpt(
                format!("thread-code-{}", comment.root_id),
                self.thread_source(group, false),
                self.skin(),
            )
        })
    }

    /// Drafts, review threads and conversation comments held with the open review.
    pub(super) fn comment_total(&self) -> usize {
        let Some(active) = &self.active else { return 0 };
        active.drafts.len()
            + active.threads.groups().len()
            + active.snapshot.overview.conversation.len()
    }

    pub(super) fn comments_tab(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let mut out: Vec<AnyElement> = Vec::new();
        if active
            .snapshot
            .remote
            .as_ref()
            .is_some_and(|t| t.provider == diffz_core::domain::ProviderId::ENTIRE)
        {
            out.push(self.entire_conversation(cx));
            out.push(
                section_heading("saved-comments-heading", "Saved with this review", skin)
                    .into_any_element(),
            );
            out.push(
                note(
                    "saved-comments-note",
                    "Comments saved with this review and your local drafts. The counts do not include findings or discussions on Entire.",
                    skin,
                    on,
                )
                .into_any_element(),
            );
        }
        let roots = active.threads.groups();
        let mut summary = comment_counts(
            active.drafts.len(),
            roots.len(),
            active.snapshot.overview.conversation.len(),
        );
        if let Some(secs) = active
            .snapshot
            .overview
            .captured_at
            .filter(|&secs| secs != 0)
        {
            summary.push_str(&format!(
                " · captured {}",
                diffz_core::timefmt::short_unix_timestamp(secs)
            ));
        }
        let total = self.comment_total();
        if total == 0 {
            out.push(
                panel_empty(
                    "comments-empty",
                    "This saved review contains no comments.",
                    skin,
                    on,
                )
                .into_any_element(),
            );
            return out;
        }
        out.push(
            note("comments-summary", summary, skin, on)
                .test_support()
                .into_any_element(),
        );
        let page = self.comment_page.min(total.saturating_sub(1) / PAGE);
        let start = page * PAGE;
        let budget = path_budget(self.overview_width);
        let entries: Vec<(u8, usize)> = (0..active.drafts.len())
            .map(|i| (0, i))
            .chain((0..roots.len()).map(|i| (1, i)))
            .chain((0..active.snapshot.overview.conversation.len()).map(|i| (2, i)))
            .collect();
        for (kind, index) in entries.into_iter().skip(start).take(PAGE) {
            match kind {
                0 => {
                    let d = &active.drafts[index];
                    let id = d.id.clone();
                    let path = active
                        .snapshot
                        .file(&d.file)
                        .map_or("Source".into(), |f| f.display_path());
                    let line_label = if d.is_file_level() {
                        "file comment".to_string()
                    } else {
                        d.side.span(d.start_line, d.line)
                    };
                    let title = if d.is_saved() {
                        "Local draft"
                    } else {
                        "Unsaved draft"
                    };
                    let mut entry = Item::new(("overview-draft", index), title);
                    entry.label = format!("{title} {path}:{line_label}").into();
                    entry.place = Some((path, format!(" · {line_label}")));
                    if !d.is_file_level() {
                        let source = (d.snapshot == active.snapshot.id).then(|| {
                            Excerpt::new(
                                &active.excerpts,
                                &active.snapshot,
                                &self.registry,
                                &d.file,
                                d.side,
                                d.start_line,
                                d.line,
                            )
                        });
                        entry.excerpt = Some(excerpt(("draft-code", index), source, skin));
                    }
                    entry.body = Some(Body::Plain(preview(&d.body, 100)));
                    entry.navigation = true;
                    entry.press = Some(press(cx, move |a, w, c| a.select_draft(id.clone(), w, c)));
                    out.push(item(entry, skin, budget, &active.comments_list));
                }
                1 => {
                    let group = &roots[index];
                    let t = &active.snapshot.comments[group.root];
                    let root = t.root_id;
                    let count = group.messages.len();
                    let location = active.threads.location(root);
                    let suffix = match &location {
                        ThreadLocation::Line(point) => format!(
                            " · {}",
                            point
                                .side
                                .span(t.start_line.unwrap_or(point.line), point.line)
                        ),
                        ThreadLocation::File(_) => " · file comment".to_string(),
                        ThreadLocation::Outdated => String::new(),
                    };
                    let go_label = match &location {
                        ThreadLocation::Line(_) => Some("Go to Line"),
                        ThreadLocation::File(_) => Some("Go to File"),
                        ThreadLocation::Outdated => None,
                    };
                    let mut entry = Item::new(("overview-thread", index), t.author.clone());
                    let parts = active.threads.message(&active.snapshot, group.root);
                    let mut detail = messages(count);
                    let changes = active.threads.suggestion_count(&active.snapshot, group);
                    if changes > 0 {
                        detail.push_str(" · ");
                        detail.push_str(&diffz_core::plural::count(
                            changes,
                            "suggested change",
                            "suggested changes",
                        ));
                    }
                    entry.label =
                        format!("Thread by {} · {}{suffix} · {detail}", t.author, t.path).into();
                    entry.time = t.created_at.as_deref().map(short_timestamp);
                    if matches!(location, ThreadLocation::Outdated) {
                        entry.chips.push(("Location unavailable".into(), None));
                    }
                    entry.place = Some((t.path.clone(), suffix));
                    entry.excerpt = self.thread_excerpt(group);
                    entry.body = parts.iter().find_map(|part| match part {
                        ThreadPart::Markdown(text) if !text.source.trim().is_empty() => {
                            if let Some(plain) = &text.plain_preview {
                                return (!plain.trim().is_empty())
                                    .then(|| Body::Plain(preview(plain, 180)));
                            }
                            Some(Body::Markdown {
                                id: format!("thread-preview-{index}").into(),
                                source: thread_preview(&text.source),
                                selectable: false,
                            })
                        }
                        _ => None,
                    });
                    entry.notes.push(detail);
                    entry.navigation = true;
                    entry.press = Some(press(cx, move |a, w, c| a.show_thread(root, w, c)));
                    if let Some(go_label) = go_label {
                        entry.footer.push((
                            button(("overview-goto", index), go_label, skin)
                                .style(ButtonStyle::Quiet)
                                .on(Ground::Raised)
                                .tooltip("Show this thread location in the diff"),
                            press(cx, move |a, w, c| a.jump_to_thread(root, w, c)),
                        ));
                    }
                    entry.footer.push((
                        button(("overview-open", index), "Open Thread", skin)
                            .style(ButtonStyle::Quiet)
                            .on(Ground::Raised)
                            .tooltip("Read the full conversation"),
                        press(cx, move |a, w, c| a.show_thread(root, w, c)),
                    ));
                    out.push(item(entry, skin, budget, &active.comments_list));
                }
                _ => {
                    let c = &active.snapshot.overview.conversation[index];
                    let mut entry = Item::new(("overview-conversation", index), c.author.clone());
                    entry.time = c.created_at.as_deref().map(short_timestamp);
                    entry.body = Some(Body::Markdown {
                        id: format!("conversation-{index}").into(),
                        source: visible_markdown(&c.body),
                        // Covered views must not take positions in the reader's selection.
                        selectable: self.thread_root.is_none(),
                    });
                    out.push(item(entry, skin, budget, &active.comments_list));
                }
            }
        }
        if total > PAGE {
            // A button with nothing to go to is left out, so its reason needs no room.
            out.push(
                active
                    .comments_list
                    .item(
                        "comments-pager",
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(SPACE_8)
                            .child(div().flex_1().flex().children((page > 0).then(|| {
                                button("comments-prev", "Previous", skin)
                                    .style(ButtonStyle::Quiet)
                                    .on(on)
                                    .on_click(cx.listener(|a, _, w, c| {
                                        a.comment_page = a.comment_page.saturating_sub(1);
                                        a.active.as_ref().unwrap().comments_list.reset_page(w, c);
                                        c.notify();
                                    }))
                            })))
                            .child(note(
                                "comments-range",
                                format!("{}–{} of {total}", start + 1, (start + PAGE).min(total)),
                                skin,
                                on,
                            ))
                            .child(div().flex_1().flex().justify_end().children(
                                (start + PAGE < total).then(|| {
                                    button("comments-next", "Next", skin)
                                        .style(ButtonStyle::Quiet)
                                        .on(on)
                                        .on_click(cx.listener(|a, _, w, c| {
                                            a.comment_page += 1;
                                            a.active
                                                .as_ref()
                                                .unwrap()
                                                .comments_list
                                                .reset_page(w, c);
                                            c.notify();
                                        }))
                                }),
                            )),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

/// A press handler that runs `f` on the workbench.
pub(super) fn press(
    cx: &mut Context<Workbench>,
    f: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) -> ClickHandler {
    let this = cx.entity().downgrade();
    std::rc::Rc::new(move |_, window, cx| {
        let _ = this.update(cx, |a, cx| f(a, window, cx));
    })
}

#[cfg(test)]
mod tests {
    use super::{comment_counts, messages, thread_preview};

    #[test]
    fn thread_preview_closes_a_cut_fence_after_prose() {
        let code = "return safe_total(0);\n".repeat(10);
        let source = format!("Maybe this instead:\n```\n{code}```");
        let flat = code.replace('\n', " ");
        assert_eq!(
            thread_preview(&source),
            format!("Maybe this instead: ``` {}… ```", &flat[..151])
        );
    }

    #[test]
    fn thread_preview_omits_the_language_of_a_cut_fence() {
        for fence in ["```rust", "~~~ rust"] {
            let source = format!("{fence}\nfn main() {{ {}", "x".repeat(200));
            assert_eq!(
                thread_preview(&source),
                format!("``` fn main() {{ {}… ```", "x".repeat(159))
            );
        }
    }

    #[test]
    fn thread_preview_budgets_code_after_the_info_line() {
        let prose = "x".repeat(158);
        let source = format!("{prose}\n```typescript title=example\nreturn total();\n```");
        assert_eq!(
            thread_preview(&source),
            format!("{prose} ``` return total… ```")
        );
    }

    #[test]
    fn thread_preview_leaves_lone_backticks_in_raw_markdown_unchanged() {
        for source in [
            "This costs $5 per run and `cargo test doubles it to $10.",
            "Docs: <https://example.com/a`b> explain it.",
            "<span title=\"a`b\">example</span>",
        ] {
            assert_eq!(thread_preview(source), source);
        }
    }

    #[test]
    fn thread_preview_keeps_all_180_characters_with_a_lone_backtick() {
        let source = format!("Don`t {}", "y".repeat(174));
        assert_eq!(thread_preview(&source), source);
    }

    #[test]
    fn thread_preview_keeps_an_unmatched_backtick_literal() {
        let source = format!(
            "Don`t merge yet, {}",
            "the totals still drift by one cent. ".repeat(6)
        );
        assert_eq!(thread_preview(&source), super::preview(&source, 180));
    }

    #[test]
    fn thread_preview_closes_a_fence_after_an_unmatched_backtick() {
        let source = format!("Run `cargo test and then:\n```\n{}\n```", "x".repeat(200));
        assert_eq!(
            thread_preview(&source),
            format!("Run `cargo test and then: ``` {}… ```", "x".repeat(145))
        );
    }

    #[test]
    fn thread_preview_pairs_inline_runs_only_in_the_same_paragraph() {
        let prose = "More words here. ".repeat(12);
        let different_width = format!("See `foo\n{prose}``");
        assert_eq!(
            thread_preview(&different_width),
            super::preview(&different_width, 180)
        );
        for tail in ["\n\nand `bar` too.", "\n~~~\n`bar`\n~~~"] {
            let source = format!("See `foo\n{prose}{tail}");
            assert_eq!(
                thread_preview(&source),
                super::preview(&source.replacen('`', "\\`", 1), 180)
            );
        }
        let source = format!("See `foo\n{prose}` too.");
        assert!(thread_preview(&source).ends_with("… `"));
    }

    #[test]
    fn thread_preview_stops_inline_matching_at_block_starts() {
        let prose = format!(
            "Is `parse really needed? {}",
            "The totals drift by one cent here. ".repeat(5)
        );
        for marker in [
            "- ",
            "  * ",
            "+ ",
            "1. ",
            "1) ",
            "# ",
            "   ###### ",
            "> ",
            "***\n",
            "---\n",
            "___\n",
            " * * *\n",
        ] {
            let source = format!("{prose}\n{marker}use `try_parse` instead");
            let card = thread_preview(&source);
            assert!(
                card.starts_with("Is \\`parse really needed? "),
                "{marker:?}: {card}"
            );
            assert!(card.ends_with('…'));
        }
        for continuation in ["2. ", "#tag ", "    - ", "**bold** "] {
            let source = format!("{prose}\n{continuation}parse` instead");
            assert!(thread_preview(&source).ends_with("… `"), "{continuation}");
        }
    }

    #[test]
    fn thread_preview_distinguishes_sibling_items_from_a_wrapped_quote() {
        assert_eq!(
            thread_preview("1. Don`t do this\n2. Use `parse` instead."),
            "1. Don\\`t do this 2. Use `parse` instead."
        );
        assert_eq!(
            thread_preview("> Try `foo\n> bar` instead."),
            "> Try `foo bar` instead."
        );
    }

    #[test]
    fn thread_preview_keeps_stray_runs_literal_across_blocks() {
        let source = format!(
            "Don`t do this:\n```js\nconst s = `hello ${{name}}`;\n{}\n```",
            "x".repeat(200)
        );
        let card = thread_preview(&source);
        assert!(
            card.starts_with("Don\\`t do this: ``` const s = `hello ${name}`; "),
            "{card}"
        );
        assert!(card.ends_with("… ```"));
        assert_eq!(card.chars().count(), 180);
        assert_eq!(thread_preview("P `a b\n\nc d `e`"), "P \\`a b c d `e`");
        let prefix = "界".repeat(179);
        assert_eq!(
            thread_preview(&format!("{prefix}`more\n\nNext paragraph")),
            format!("{prefix}`…")
        );
        assert_eq!(
            thread_preview(&format!("{prefix}`more\n\nNext `paragraph`")),
            format!("{prefix}…")
        );
    }

    #[test]
    fn thread_preview_keeps_literal_delimiters_inside_fenced_code() {
        let tail = "x".repeat(200);
        for (fence, ticks) in [("```", "````"), ("~~~", "```")] {
            let source = format!("{fence}\nlet a = b {fence} c; {tail}\n{fence}");
            let card = thread_preview(&source);
            assert!(card.starts_with(&format!("{ticks} let a = b {fence} c; x")));
            assert!(card.ends_with(&format!("… {ticks}")));
            assert_eq!(card.chars().count(), 180);
        }
    }

    #[test]
    fn thread_preview_ends_a_block_only_at_a_closing_fence_line() {
        let source = format!(
            "```rust\r\ncode\r\n``` more\n    ```\n~~~\n   ```` \t\r\n{}",
            "x".repeat(200)
        );
        let card = thread_preview(&source);
        assert!(card.starts_with("```` code ``` more ``` ~~~ ```` x"));
        assert!(card.ends_with("x…"));
        assert_eq!(
            thread_preview("```\ncode\n````\nDone."),
            "``` code ``` Done."
        );
        assert_eq!(
            thread_preview("```\n```\u{a0}\ncode\n```"),
            "```` ``` code ````"
        );
    }

    #[test]
    fn thread_preview_keeps_block_delimiters_distinct_from_stray_runs() {
        assert_eq!(
            thread_preview("Use ``` here:\n~~~\ncode\n~~~"),
            "Use ``` here: ```` code ````"
        );
        assert_eq!(
            thread_preview("Use ``` here:\n```\ncode\n```"),
            "Use \\`\\`\\` here: ``` code ```"
        );
    }

    #[test]
    fn thread_preview_shows_a_complete_tilde_block_before_prose() {
        let block = "~~~\nlet x = 1;\n~~~";
        assert_eq!(thread_preview(block), "``` let x = 1; ```");
        assert_eq!(thread_preview("~~~text\n~~~\nDone."), "Done.");
        assert_eq!(
            thread_preview("~~~\na\n~~~\n~~~\nb\n~~~"),
            "``` a ``` ``` b ```"
        );
        let source = format!("{block}\n{}", "Then explain the change. ".repeat(8));
        assert!(thread_preview(&source).starts_with("``` let x = 1; ``` Then explain"));
    }

    #[test]
    fn thread_preview_does_not_mark_complete_code_as_cut() {
        let source = format!("Look:\n```{}\nlet x = 1;\n```", "x".repeat(200));
        assert_eq!(thread_preview(&source), "Look: ``` let x = 1; ```");
        assert_eq!(
            thread_preview(&format!("{source}\nDone.")),
            "Look: ``` let x = 1; ``` Done."
        );
    }

    #[test]
    fn thread_preview_ignores_escaped_backticks_in_prose() {
        let source = format!("Use \\` literally. {}", "x".repeat(200));
        assert_eq!(thread_preview(&source), super::preview(&source, 180));
    }

    #[test]
    fn thread_preview_keeps_longer_runs_inside_code() {
        let source = format!("```\nshow ```` here {}\n```", "x".repeat(200));
        assert_eq!(
            thread_preview(&source),
            format!("``` show ```` here {}… ```", "x".repeat(156))
        );
        let inline = format!("```show ```` here\n{}", "x".repeat(200));
        assert_eq!(thread_preview(&inline), super::preview(&inline, 180));
        assert_eq!(
            thread_preview(&format!("{inline}```")),
            thread_preview(&source)
        );
        let code = "x".repeat(168);
        assert_eq!(
            thread_preview(&format!("```\n{code}```` more code\n```")),
            format!("``` {code}``… ```")
        );
    }

    #[test]
    fn thread_preview_counts_characters_across_prose_and_code() {
        let source = format!("Try `é`:\n```\n{}\n```", "界".repeat(200));
        assert_eq!(
            thread_preview(&source),
            format!("Try `é`: ``` {}… ```", "界".repeat(162))
        );
    }

    #[test]
    fn thread_preview_keeps_closed_spans_before_the_cut() {
        let source = format!("Try `x` then ``` y ``` and `{}`", "z".repeat(200));
        assert_eq!(
            thread_preview(&source),
            format!("Try `x` then ``` y ``` and ` {}… `", "z".repeat(148))
        );
    }

    #[test]
    fn thread_preview_keeps_prose_when_the_delimiters_wont_fit() {
        let prose = "é".repeat(175);
        let source = format!("{prose}\n```\nexample\n```");
        assert_eq!(thread_preview(&source), format!("{prose}…"));
    }

    #[test]
    fn thread_preview_omits_labels_on_short_fences_but_keeps_inline_code() {
        for fence in ["```", "~~~"] {
            assert_eq!(
                thread_preview(&format!("Try this:\n{fence}rust\nlet x = 1;\n{fence}")),
                "Try this: ``` let x = 1; ```"
            );
        }
        let short = "Try `foo` or ``a ` b`` here.";
        assert_eq!(thread_preview(short), short);
    }

    #[test]
    fn a_thread_counts_its_messages_in_the_right_number() {
        assert_eq!(messages(1), "1 message");
        assert_eq!(messages(3), "3 messages");
    }

    #[test]
    fn comment_counts_include_local_drafts_without_claiming_they_are_saved() {
        assert_eq!(
            comment_counts(1, 1, 1),
            "1 local draft · 1 review thread · 1 conversation comment"
        );
        assert_eq!(
            comment_counts(0, 2, 3),
            "0 local drafts · 2 review threads · 3 conversation comments"
        );
    }
}
