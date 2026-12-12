use super::html;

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

// Keep the physical offset for Markdown context. GFM can consume a leading
// BOM or split userinfo, so neither the first node nor its URL sets the range.
pub(super) fn address(line: &str) -> Option<(usize, String)> {
    let start = line.find("://")?.checked_sub("https".len())?;
    let (before, rest) = line.split_at_checked(start)?;
    // An escaped opening angle is text, unlike an author's <https://…> link.
    let prefix = html::decode(before);
    let escaped_angle = before.ends_with(';') && prefix.trim_start_matches(padding) == "<";
    if !escaped_angle && !prefix.chars().all(padding) {
        return None;
    }
    // A physical space separates prose. A reference to a space in a query
    // belongs to the address, even when more padding follows the query.
    let (url, after) = rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len()));
    if !html::decode(after).chars().all(padding) {
        return None;
    }
    let mut address = html::decode(url);
    address.truncate(address.trim_end_matches(padding).len());
    Some((start, address))
}
