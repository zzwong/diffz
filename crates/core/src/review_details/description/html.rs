//! GFM gives a byte range for raw HTML, which can contain several tags. These
//! occurrences are for removal or text links only, never for image admission.
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Image,
    Source,
    Anchor,
    EndAnchor,
    Container,
    EndContainer,
    Other,
}

pub(super) struct Tag {
    pub kind: Kind,
    pub span: Range<usize>,
    pub sources: Vec<String>,
}

pub(super) fn tags(raw: &str, offset: usize, code: &[Range<usize>]) -> Vec<Tag> {
    let mut tags = Vec::new();
    let mut end = 0;
    for (at, _) in raw.match_indices('<') {
        if at >= end
            && !inside(code, offset + at)
            && let Some(tag) = parse(&raw[at..], offset + at, true)
        {
            end = tag.span.end - offset;
            if tag.kind != Kind::Other {
                tags.push(tag);
            }
        }
    }
    tags
}

pub(super) fn inside(ranges: &[Range<usize>], at: usize) -> bool {
    let i = ranges.partition_point(|r| r.end <= at);
    ranges.get(i).is_some_and(|r| r.contains(&at))
}

// Blank lines can end a GFM HTML block before the enclosing element closes.
// Such a paragraph is not a standalone source, even when GFM puts it at root.
pub(super) fn containers(
    body: &str,
    code: &[Range<usize>],
    comments: &[Range<usize>],
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for tag in tags(body, 0, code) {
        if inside(comments, tag.span.start) {
            continue;
        }
        match tag.kind {
            Kind::Anchor | Kind::Container => {
                if depth == 0 {
                    start = tag.span.start;
                }
                depth += 1;
            }
            Kind::EndAnchor | Kind::EndContainer if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    ranges.push(start..tag.span.end);
                }
            }
            _ => (),
        }
    }
    if depth > 0 {
        ranges.push(start..body.len());
    }
    ranges
}

// A quoted '>' or '<!--' is attribute text, not the end of a tag or the start
// of hidden metadata. The shared preview doesn't need decoded destinations.
pub(in crate::review_details) fn tag_len(raw: &str) -> Option<usize> {
    Some(parse(raw, 0, false)?.span.end)
}

fn parse(raw: &str, start: usize, collect: bool) -> Option<Tag> {
    let mut rest = raw.strip_prefix('<')?;
    let closing = rest.starts_with('/');
    rest = rest.strip_prefix('/').unwrap_or(rest);
    let name = word(&mut rest);
    if !name.starts_with(|c: char| c.is_ascii_alphabetic())
        || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return None;
    }
    let kind = if name.eq_ignore_ascii_case("a") {
        if closing {
            Kind::EndAnchor
        } else {
            Kind::Anchor
        }
    } else if ["picture", "p", "div", "figure", "table", "details"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
    {
        if closing {
            Kind::EndContainer
        } else {
            Kind::Container
        }
    } else if !closing && name.eq_ignore_ascii_case("img") {
        Kind::Image
    } else if !closing && name.eq_ignore_ascii_case("source") {
        Kind::Source
    } else {
        Kind::Other
    };
    let mut sources = vec![];
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if let Some(tail) = rest.strip_prefix('>') {
            return Some(Tag {
                kind,
                span: start..start + raw.len() - tail.len(),
                sources,
            });
        }
        let key = word(&mut rest);
        if key.is_empty() || key.contains(['\'', '"', '`']) {
            return None;
        }
        rest = rest.trim_ascii_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        rest = value.trim_ascii_start();
        let value = if let Some(quote @ ('\'' | '"')) = rest.chars().next() {
            let (value, tail) = rest[1..].split_once(quote)?;
            rest = tail;
            value
        } else {
            let end = rest.find(|c: char| c.is_ascii_whitespace() || c == '>')?;
            let (value, tail) = rest.split_at(end);
            if value.contains('<') {
                return None;
            }
            rest = tail;
            value
        };
        if !collect {
            continue;
        }
        let media = matches!(kind, Kind::Image | Kind::Source);
        if (media && key.eq_ignore_ascii_case("src"))
            || (kind == Kind::Anchor && key.eq_ignore_ascii_case("href"))
        {
            sources.push(decode(value.trim_ascii()));
        } else if media && key.eq_ignore_ascii_case("srcset") {
            srcset(&decode(value), &mut sources);
        }
    }
}

fn srcset(mut set: &str, sources: &mut Vec<String>) {
    // A data URL contains a comma. Only consume a separator after the URL.
    while !set.is_empty() {
        set = set.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
        let end = set
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(set.len());
        let (url, tail) = set.split_at(end);
        sources.push(url.trim_end_matches(',').into());
        set = if url.ends_with(',') {
            tail
        } else {
            tail.split_once(',').map_or("", |(_, s)| s)
        };
    }
}

fn word<'a>(rest: &mut &'a str) -> &'a str {
    let end = rest
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>' | '<' | '='))
        .unwrap_or(rest.len());
    let (word, tail) = rest.split_at(end);
    *rest = tail;
    word
}

fn decode(mut raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    while let Some((before, tail)) = raw.split_once('&') {
        result.push_str(before);
        raw = tail;
        let Some(end) = tail.bytes().take(33).position(|b| b == b';') else {
            result.push('&');
            continue;
        };
        let name = &tail[..end];
        let decoded = if let Some(number) = name.strip_prefix('#') {
            let (digits, radix) = number
                .strip_prefix(['x', 'X'])
                .map_or((number, 10), |hex| (hex, 16));
            u32::from_str_radix(digits, radix)
                .ok()
                .map(|_| markdown::decode_numeric(digits, radix))
        } else {
            markdown::decode_named(name, true)
        };
        if let Some(value) = decoded {
            result.push_str(&value);
            raw = &tail[end + 1..];
        } else {
            result.push('&');
        }
    }
    result.push_str(raw);
    result
}
