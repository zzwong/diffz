// Unicode Default_Ignorable_Code_Point includes the BOM, joiners, direction
// controls and variation selectors. Only ignore them at an upload boundary.
fn padding(c: char) -> bool {
    c.is_whitespace()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' |
            '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' |
            '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' |
            '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}' |
            '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
        )
}

// GFM leaves longer references and signed numbers as literal text. Its
// numeric decoder expects the caller to validate the digits first.
fn reference(raw: &str) -> Option<(String, &str)> {
    let rest = raw.strip_prefix('&')?;
    let end = rest.bytes().take(32).position(|b| b == b';')?;
    let name = &rest[..end];
    let value = if let Some(number) = name.strip_prefix('#') {
        let (digits, radix, limit) = number
            .strip_prefix(['x', 'X'])
            .map_or((number, 10, 7), |hex| (hex, 16, 6));
        if digits.is_empty() || digits.len() > limit || !digits.chars().all(|c| c.is_digit(radix)) {
            return None;
        }
        markdown::decode_numeric(digits, radix)
    } else {
        markdown::decode_named(name, true)?
    };
    Some((value, &rest[end + 1..]))
}

// Keep the original offsets even when GFM consumes a BOM or decodes
// several source bytes into the first letter or colon of the scheme.
pub(super) fn address(line: &str) -> Option<(usize, String, std::ops::Range<usize>)> {
    let mut rest = line;
    let mut angle = false;
    let mut start = None;
    let mut colon = None;
    let mut address = String::new();
    let mut separated = false;
    while let Some(c) = rest.chars().next() {
        let at = line.len() - rest.len();
        let decoded = reference(rest);
        let (atom, tail) = match &decoded {
            Some((value, tail)) => (value.as_str(), *tail),
            None => rest.split_at(c.len_utf8()),
        };
        rest = tail;
        if start.is_none() {
            if atom.chars().all(padding) {
                continue;
            }
            // A literal '<' belongs to an author's angle autolink.
            if !angle && decoded.is_some() && atom == "<" {
                angle = true;
                continue;
            }
            if !atom.eq_ignore_ascii_case("h") {
                return None;
            }
            start = Some(at);
        }
        // Only physical whitespace separates prose from the address. A
        // reference to a space in a query still belongs to that query.
        separated |= c.is_whitespace();
        if !separated {
            if atom == ":" && colon.is_none() {
                colon = Some(at..line.len() - rest.len());
            }
            address.push_str(atom);
        } else if !atom.chars().all(padding) {
            return None;
        }
    }
    address.truncate(address.trim_end_matches(padding).len());
    Some((start?, address, colon?))
}
