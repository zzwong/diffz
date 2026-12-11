//! Matching typed text against names, for the command palette.
//!
//! The query's letters must appear in order. A letter at the start of a word and a run of
//! consecutive letters score higher, so "nt" finds "New Tab" before "Rename Tab". The match
//! reports which parts of the name it used, so the list can draw them bold.
use std::ops::Range;

/// A match: its score, higher is better, and the byte ranges of the candidate that matched.
/// Adjacent letters share one range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub score: i32,
    pub ranges: Vec<Range<usize>>,
}

/// Each character folds to one character on both sides, so positions found in the folded text
/// are positions in the original.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Prefers word starts, which can jump past the only place the rest of the query fits.
fn walk(
    lower: &[char],
    query: &[char],
    start: usize,
    starts_word: &impl Fn(usize) -> bool,
) -> Option<Vec<usize>> {
    let mut positions = vec![start];
    let mut next = start + 1;
    for &q in &query[1..] {
        let rest = next..lower.len();
        // The next word start holding the letter, unless the letter sits right here: a run is
        // worth more than reaching a word start.
        let at = rest
            .clone()
            .find(|&j| lower[j] == q && starts_word(j))
            .filter(|&j| !(lower.get(next) == Some(&q) && j > next));
        let j = at.or_else(|| rest.clone().find(|&j| lower[j] == q))?;
        positions.push(j);
        next = j + 1;
    }
    Some(positions)
}

/// The earliest letters in order. It finds a match whenever one exists from `start`.
fn leftmost(lower: &[char], query: &[char], start: usize) -> Option<Vec<usize>> {
    let mut positions = vec![start];
    let mut next = start + 1;
    for &q in &query[1..] {
        let j = (next..lower.len()).find(|&j| lower[j] == q)?;
        positions.push(j);
        next = j + 1;
    }
    Some(positions)
}

pub fn score(query: &str, candidate: &str) -> Option<Match> {
    let query: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(fold)
        .collect();
    let Some(&first) = query.first() else {
        return Some(Match {
            score: 0,
            ranges: Vec::new(),
        });
    };
    let chars: Vec<(usize, char)> = candidate.char_indices().collect();
    let lower: Vec<char> = chars.iter().map(|&(_, c)| fold(c)).collect();
    let starts_word = |i: usize| {
        i == 0 || {
            let (prev, here) = (chars[i - 1].1, chars[i].1);
            !prev.is_alphanumeric() || (prev.is_lowercase() && here.is_uppercase())
        }
    };

    // Try every place the first letter occurs and keep the best walk. Names are short.
    let mut best: Option<(i32, Vec<usize>)> = None;
    for start in (0..lower.len()).filter(|&i| lower[i] == first) {
        let Some(positions) =
            walk(&lower, &query, start, &starts_word).or_else(|| leftmost(&lower, &query, start))
        else {
            continue;
        };
        let mut score = 0;
        for (k, &p) in positions.iter().enumerate() {
            score += 10;
            if starts_word(p) {
                score += 12;
            }
            if k > 0 && p == positions[k - 1] + 1 {
                score += 14;
            }
        }
        // Earlier and tighter matches beat later, scattered ones.
        score -= positions[0] as i32;
        score -= (positions[positions.len() - 1] - positions[0]) as i32 / 2;
        if best.as_ref().is_none_or(|(top, _)| score > *top) {
            best = Some((score, positions));
        }
    }
    let (score, positions) = best?;
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for p in positions {
        let (start, c) = chars[p];
        let end = start + c.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    Some(Match { score, ranges })
}

/// The candidates that match, best first as `(index, match)`. Equal scores keep the order the
/// candidates came in, so an empty query returns them all unchanged.
pub fn rank<'a>(query: &str, candidates: impl IntoIterator<Item = &'a str>) -> Vec<(usize, Match)> {
    let mut hits: Vec<(usize, Match)> = candidates
        .into_iter()
        .enumerate()
        .filter_map(|(i, c)| score(query, c).map(|m| (i, m)))
        .collect();
    hits.sort_by(|a, b| b.1.score.cmp(&a.1.score).then(a.0.cmp(&b.0)));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(query: &str, text: &str) -> Vec<String> {
        score(query, text)
            .unwrap_or_else(|| panic!("{query:?} should match {text:?}"))
            .ranges
            .into_iter()
            .map(|r| text[r].to_string())
            .collect()
    }

    #[test]
    fn a_prefix_lights_the_first_letters() {
        let m = score("spl", "Split view").unwrap();
        assert_eq!(m.ranges, vec![0..3]);
    }

    #[test]
    fn a_mid_word_match_lights_the_run_inside_the_word() {
        let m = score("lit", "Split view").unwrap();
        assert_eq!(m.ranges, vec![2..5]);
        assert_eq!(lit("ew", "Split view"), vec!["ew"]);
    }

    #[test]
    fn scattered_letters_light_each_group_on_its_own() {
        assert_eq!(lit("tsv", "Toggle split view"), vec!["T", "s", "v"]);
        let m = score("tsv", "Toggle split view").unwrap();
        assert_eq!(m.ranges, vec![0..1, 7..8, 13..14]);
    }

    #[test]
    fn adjacent_letters_share_one_range() {
        assert_eq!(lit("sv", "Toggle split view"), vec!["s", "v"]);
        assert_eq!(lit("split", "Toggle split view"), vec!["split"]);
    }

    #[test]
    fn a_query_with_no_match_gives_nothing() {
        assert_eq!(score("zq", "Toggle split view"), None);
        assert_eq!(score("wv", "Split view"), None);
        assert_eq!(score("viewy", "Split view"), None);
    }

    #[test]
    fn the_letters_must_come_in_order() {
        assert!(score("tab", "New Tab").is_some());
        assert!(score("bat", "New Tab").is_none());
    }

    #[test]
    fn letters_in_order_match_even_when_a_word_start_would_overshoot() {
        assert_eq!(lit("dff", "Toggle rich diff for prose"), vec!["d", "ff"]);
        assert!(score("lcc", "Export selected context").is_some());
        assert!(score("frr", "Check for new revision").is_some());
    }

    #[test]
    fn case_and_spaces_in_the_query_do_not_matter() {
        assert_eq!(lit("SPLIT V", "Split view"), vec!["Split", "v"]);
    }

    #[test]
    fn an_empty_query_matches_everything_and_lights_nothing() {
        let m = score("", "anything").unwrap();
        assert!(m.ranges.is_empty());
        let ranked = rank("  ", ["b", "a"]);
        assert_eq!(ranked.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1]);
    }

    #[test]
    fn ranges_are_byte_offsets_on_character_boundaries() {
        let text = "Écran à côté";
        let m = score("ac", text).unwrap();
        for r in &m.ranges {
            assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
        }
        assert_eq!(lit("éc", text), vec!["Éc"]);
    }

    #[test]
    fn word_starts_and_runs_rank_first() {
        let ranked = rank("nt", ["Rename Tab", "New Tab", "Print"]);
        assert_eq!(ranked[0].0, 1);
        let ranked = rank("spl", ["Send Pane Left", "Split Right"]);
        assert_eq!(ranked[0].0, 1);
    }

    #[test]
    fn a_whole_word_beats_the_same_letters_spread_out() {
        let labels = [
            "Toggle light/dark theme",
            "Choose theme…",
            "Open the entire home",
        ];
        let ranked = rank("theme", labels);
        assert_eq!(ranked.len(), 3);
        assert!(ranked[..2].iter().all(|(i, _)| *i < 2));
    }

    #[test]
    fn equal_scores_keep_the_order_they_came_in() {
        let ranked = rank("a", ["a", "a", "a"]);
        assert_eq!(
            ranked.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
            [0, 1, 2]
        );
    }
}
