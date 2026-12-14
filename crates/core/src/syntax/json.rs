//! Complete JSON needs only three token kinds. Check the document without
//! building a value tree, then emit byte ranges directly from its spelling.
//! Leave partial hunks and grammar-specific cases to the normal highlighter.
use super::{Span, Token};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn highlight(source: &str, cancel: &AtomicUsize) -> Option<Vec<Vec<Span>>> {
    // The bundled query splits escape sequences. Its number rule also
    // treats an explicit positive exponent differently from serde_json.
    if source.contains('\\') || source.contains('+') {
        return None;
    }
    serde_json::from_str::<serde::de::IgnoredAny>(source).ok()?;
    source
        .split('\n')
        .map(|line| {
            if cancel.load(Ordering::Relaxed) != 0 {
                return None;
            }
            let bytes = line.as_bytes();
            let mut spans = Vec::new();
            let mut i = 0;
            while i < bytes.len() {
                let start = i;
                let token = match bytes[i] {
                    b'"' => {
                        i += 1;
                        i += bytes[i..].iter().position(|&b| b == b'"')? + 1;
                        Token::String
                    }
                    b'-' | b'0'..=b'9' => {
                        i += 1;
                        while matches!(bytes.get(i), Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'-'))
                        {
                            i += 1;
                        }
                        Token::Number
                    }
                    b't' | b'n' | b'f' => {
                        i += if bytes[i] == b'f' { 5 } else { 4 };
                        Token::Constant
                    }
                    b' ' | b'\t' | b'\r' | b'[' | b']' | b'{' | b'}' | b',' | b':' => {
                        i += 1;
                        continue;
                    }
                    _ => return None,
                };
                spans.push(Span {
                    bytes: start..i,
                    token,
                });
            }
            Some(spans)
        })
        .collect()
}
