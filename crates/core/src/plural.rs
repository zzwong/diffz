//! Counts in sentences: "1 match", "2 matches".

/// `n` with the noun in the form that agrees with it. A verb that follows can ride in the
/// same phrases: `count(n, "flag points", "flags point")`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::count;

    #[test]
    fn one_takes_the_singular() {
        assert_eq!(count(1, "match", "matches"), "1 match");
    }

    #[test]
    fn zero_and_many_take_the_plural() {
        assert_eq!(count(0, "draft", "drafts"), "0 drafts");
        assert_eq!(count(2, "draft", "drafts"), "2 drafts");
        assert_eq!(count(1021, "line", "lines"), "1021 lines");
    }
}
