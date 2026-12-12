//! Filter new GitHub descriptions before they enter the snapshot or Home excerpt.
//! Scan the original text, including pasted links, reference definitions, examples
//! and hidden comments: rendering rules don't protect persisted bytes.

pub(super) fn sensitive_url(raw: &str) -> bool {
    let Some((base, query)) = raw.split_once('?') else {
        return false;
    };
    let lower = base.to_ascii_lowercase();
    if lower.contains("//private-user-images.githubusercontent.com/") {
        return true;
    }
    url::form_urlencoded::parse(query.as_bytes()).any(|(name, _)| {
        let key = name
            .trim_start_matches("amp;")
            .trim_matches('\\')
            .to_ascii_lowercase();
        matches!(
            key.as_str(),
            "sig"
                | "signature"
                | "jwt"
                | "token"
                | "access_token"
                | "auth"
                | "auth_key"
                | "auth_token"
                | "access-token"
                | "signed"
                | "signaturev4"
                | "policy"
                | "key-pair-id"
                | "awsaccesskeyid"
                | "googleaccessid"
                | "x-signature"
        ) || key.starts_with("x-amz-")
            || key.starts_with("x-goog-")
    })
}

fn end_of_address(raw: &str) -> usize {
    let mut depth = 0;
    for (i, c) in raw.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' | '<' | '>' | '"' | '\'' | '`' | ']' | '|' => return i,
            _ if c.is_whitespace() => return i,
            _ => (),
        }
    }
    raw.len()
}

// Inline data can contain spaces, literal markup and line breaks. In a delimited
// destination consume the payload, not just its first whitespace-separated word.
fn data_end(prefix: &str, raw: &str) -> usize {
    let close = match prefix.chars().next_back() {
        Some(q @ ('\'' | '"')) => q,
        Some('<') => '>',
        Some('(') => ')',
        _ => return end_of_address(raw),
    };
    raw.find(close).unwrap_or_else(|| end_of_address(raw))
}

pub(crate) fn for_storage(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let lower = body.to_ascii_lowercase();
    let mut kept = 0;
    let mut at = 0;
    while at < body.len() {
        let rest = &lower[at..];
        let data = rest.strip_prefix("data:").is_some_and(|s| {
            s.starts_with("image/")
                || body[..at].ends_with("](")
                || s.starts_with("application/octet-stream")
                || s.starts_with(";base64,")
                || s.starts_with(',')
        });
        let url =
            rest.starts_with("https://") || rest.starts_with("http://") || rest.starts_with("//");
        if !data && !url {
            at += rest.chars().next().unwrap().len_utf8();
            continue;
        }
        let mut end = at
            + if data {
                data_end(&body[..at], rest)
            } else {
                end_of_address(rest)
            };
        let token = &rest[..end - at];
        if data || sensitive_url(token) || token.contains("data:image/") {
            let prefix = &body[kept..at];
            if let Some(before) = prefix.strip_suffix("](")
                && let Some((before, alt)) = before.rsplit_once("![")
                && !alt.contains(['[', ']', '\n'])
                && body[end..].starts_with(')')
            {
                out.push_str(before);
                end += 1;
            } else {
                out.push_str(prefix);
            }
            out.push_str("[Image unavailable]");
            kept = end;
        }
        at = end;
    }
    out.push_str(&body[kept..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_markdown_and_prose_are_byte_identical() {
        let raw = "Héllo\r\n\r\nData: text. [Query](https://example.org/?q=token)\r\n\r\n![A](https://example.org/a.png?size=2&raw=true)\r\n\r\n<img width='3' height='4' src='https://example.org/a'>\r\n\r\n`code`<!-- hidden -->";
        assert_eq!(for_storage(raw), raw);
        let prose = "The metadata:key,value pair follows the data:field,value pair.";
        assert_eq!(for_storage(prose), prose);
    }
    #[test]
    fn briefing_filters_the_full_destination_before_truncating() {
        let txt = format!(
            "First ![a](https://example.org/{}?sig=DEMO) Last",
            "a".repeat(2000)
        );
        let pr = serde_json::json!({"number":7,"title":"Preview","body": txt});
        let briefing = crate::home::parse_github_pr_briefing(&pr, None, "acme/demo").unwrap();
        assert_eq!(briefing.body_excerpt, "First [Image unavailable] Last");
    }

    #[test]
    fn sensitive_destinations_are_removed_even_outside_supported_blocks() {
        for token in [
            "![a](https://example.org/a?X-Amz-Signature=DEMO)",
            "<img src='https://example.org/x?size=2&amp;sig=DEMO'>",
            "`https://example.org/x?%74oken=DEMO`",
            "[ref]: https://private-user-images.githubusercontent.com/a?jwt=DEMO",
            "<!-- ![a](data:image/jpeg;base64,DEMO) -->",
            "<img src=\"DATA:image/svg+xml,<svg>DEMO</svg>\">",
            "<img src='data:image/png;base64,AAAA\nDEMO'>",
            "| ![a](data:;base64,DEMO) |",
            "![a](data:image/svg+xml,<svg>DEMO</svg>)",
            "![a](data:image/png;base64,AAA\nDEMO)",
            "![a](data:application/octet-stream,DEMO)",
            "<img src='https://example.org/a?auth_token=DEMO'>",
            "![a](https://example.org/a?X-Amz-Credential=DEMO&X-Amz-Signature=x)",
        ] {
            let raw = format!("First {token} Last");
            let safe = for_storage(&raw);
            assert!(safe.starts_with("First ") && safe.ends_with(" Last"));
            assert!(safe.contains("[Image unavailable]"));
            assert!(!safe.contains("DEMO"));
        }
    }
}
