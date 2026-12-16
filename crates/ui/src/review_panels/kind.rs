//! The kinds of context the right-hand panel can show.

/// What the context panel is showing. The order is the order of the menu and of Left and
/// Right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum ContextKind {
    #[default]
    Description,
    Comments,
    Checks,
    Annotations,
    Evidence,
    Lenses,
    Sessions,
}

impl ContextKind {
    #[cfg(test)]
    pub(crate) const ALL: [ContextKind; 7] = WITH_SESSIONS;

    /// A stable identifier for element ids and tests; it never changes with the label.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            ContextKind::Description => "description",
            ContextKind::Comments => "comments",
            ContextKind::Checks => "checks",
            ContextKind::Annotations => "annotations",
            ContextKind::Evidence => "evidence",
            ContextKind::Lenses => "lenses",
            ContextKind::Sessions => "sessions",
        }
    }

    /// The name the header shows and assistive technology reads.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            ContextKind::Description => "Description",
            ContextKind::Comments => "Comments",
            ContextKind::Checks => "Checks",
            ContextKind::Annotations => "Annotations",
            ContextKind::Evidence => "Evidence",
            ContextKind::Lenses => "Lenses",
            ContextKind::Sessions => "Sessions",
        }
    }
}

const WITH_SESSIONS: [ContextKind; 7] = [
    ContextKind::Description,
    ContextKind::Comments,
    ContextKind::Checks,
    ContextKind::Annotations,
    ContextKind::Lenses,
    ContextKind::Evidence,
    ContextKind::Sessions,
];

/// The kinds a review has. Sessions comes last and only for reviews that carry them, so
/// other providers keep the same kinds in the same places.
pub(crate) fn kinds_for(sessions: bool) -> &'static [ContextKind] {
    if sessions {
        &WITH_SESSIONS
    } else {
        &WITH_SESSIONS[..6]
    }
}

/// `stored` when the review has it, else Description, so a choice made in a review with
/// sessions does not leave another review with a blank panel.
pub(crate) fn resolve(stored: ContextKind, available: &[ContextKind]) -> ContextKind {
    if available.contains(&stored) {
        stored
    } else {
        ContextKind::Description
    }
}

/// The kind one step left or right of `current`, wrapping over `available`.
pub(crate) fn step(current: ContextKind, available: &[ContextKind], forward: bool) -> ContextKind {
    let count = available.len();
    let at = available.iter().position(|k| *k == current).unwrap_or(0);
    let next = if forward {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    };
    available[next]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_show_only_for_reviews_with_sessions() {
        let common = kinds_for(false);
        assert_eq!(
            common.iter().map(|k| k.label()).collect::<Vec<_>>(),
            [
                "Description",
                "Comments",
                "Checks",
                "Annotations",
                "Lenses",
                "Evidence"
            ]
        );
        let all = kinds_for(true);
        assert_eq!(all.len(), 7);
        assert_eq!(all[6], ContextKind::Sessions);
        assert_eq!(&all[..6], common, "the common kinds keep their places");
    }

    #[test]
    fn left_and_right_wrap_over_the_available_kinds() {
        for sessions in [false, true] {
            let kinds = kinds_for(sessions);
            let (first, last) = (kinds[0], kinds[kinds.len() - 1]);
            assert_eq!(step(last, kinds, true), first);
            assert_eq!(step(first, kinds, false), last);
            assert_eq!(step(kinds[1], kinds, true), kinds[2]);
            assert_eq!(step(kinds[2], kinds, false), kinds[1]);
        }
    }

    #[test]
    fn a_stored_choice_the_review_lacks_falls_back_to_description() {
        let four = kinds_for(false);
        assert_eq!(
            resolve(ContextKind::Sessions, four),
            ContextKind::Description
        );
        assert_eq!(resolve(ContextKind::Checks, four), ContextKind::Checks);
        assert_eq!(
            resolve(ContextKind::Sessions, kinds_for(true)),
            ContextKind::Sessions
        );
    }

    #[test]
    fn stepping_from_a_kind_the_review_lacks_starts_at_the_first() {
        let four = kinds_for(false);
        assert_eq!(step(ContextKind::Sessions, four, true), four[1]);
    }

    #[test]
    fn every_kind_has_its_own_id_and_name() {
        let all = kinds_for(true);
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.id(), b.id());
                assert_ne!(a.label(), b.label());
            }
        }
    }
}
