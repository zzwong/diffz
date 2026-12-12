//! GFM gives a byte range for raw HTML, which can contain several tags. These
//! occurrences are for removal or text links only, never for image admission.
use std::ops::Range;

pub(super) struct Image {
    pub span: Range<usize>,
    pub sources: Vec<String>,
}

pub(super) fn images(raw: &str, offset: usize) -> Vec<Image> {
    let mut images = Vec::new();
    let mut rest = raw;
    while let Some((_, tag)) = rest.split_once('<') {
        rest = tag;
        if !tag.starts_with(|c: char| c.is_ascii_alphabetic()) {
            continue;
        }
        let start = offset + raw.len() - tag.len() - 1;
        let name = word(&mut rest);
        let img = name.eq_ignore_ascii_case("img");
        let mut sources = vec![];
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
            if let Some(tail) = rest.strip_prefix('>') {
                rest = tail;
                if img {
                    images.push(Image {
                        span: start..offset + raw.len() - rest.len(),
                        sources,
                    });
                }
                break;
            }
            let key = word(&mut rest);
            if key.is_empty() {
                break;
            }
            rest = rest.trim_ascii_start();
            let Some(value) = rest.strip_prefix('=') else {
                continue;
            };
            rest = value.trim_ascii_start();
            let value = if let Some(quote @ ('\'' | '"')) = rest.chars().next() {
                let Some((value, tail)) = rest[1..].split_once(quote) else {
                    break;
                };
                rest = tail;
                value
            } else {
                let end = rest
                    .find(|c: char| c.is_ascii_whitespace() || c == '>')
                    .unwrap_or(rest.len());
                let (value, tail) = rest.split_at(end);
                rest = tail;
                value
            };
            if img && key.eq_ignore_ascii_case("src") {
                sources.push(decode(value.trim_ascii()));
            } else if img && key.eq_ignore_ascii_case("srcset") {
                let set = decode(value);
                // A data URL contains a comma. Only consume a separator after the URL.
                let mut set = set.as_str();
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
        }
    }
    images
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
