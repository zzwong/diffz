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
    Artifacts,
    Sessions,
}

impl ContextKind {
    #[cfg(test)]
    pub(crate) const ALL: [ContextKind; 8] = WITH_BOTH;

    /// A stable identifier for element ids and tests; it never changes with the label.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            ContextKind::Description => "description",
            ContextKind::Comments => "comments",
            ContextKind::Checks => "checks",
            ContextKind::Annotations => "annotations",
            ContextKind::Evidence => "evidence",
            ContextKind::Lenses => "lenses",
            ContextKind::Artifacts => "artifacts",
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
            ContextKind::Artifacts => "Artifacts",
            ContextKind::Sessions => "Sessions",
        }
    }
}

const COMMON: [ContextKind; 6] = [
    ContextKind::Description,
    ContextKind::Comments,
    ContextKind::Checks,
    ContextKind::Annotations,
    ContextKind::Lenses,
    ContextKind::Evidence,
];

const WITH_ARTIFACTS: [ContextKind; 7] = [
    ContextKind::Description,
    ContextKind::Comments,
    ContextKind::Checks,
    ContextKind::Annotations,
    ContextKind::Lenses,
    ContextKind::Evidence,
    ContextKind::Artifacts,
];

const WITH_SESSIONS: [ContextKind; 7] = [
    ContextKind::Description,
    ContextKind::Comments,
    ContextKind::Checks,
    ContextKind::Annotations,
    ContextKind::Lenses,
    ContextKind::Evidence,
    ContextKind::Sessions,
];

const WITH_BOTH: [ContextKind; 8] = [
    ContextKind::Description,
    ContextKind::Comments,
    ContextKind::Checks,
    ContextKind::Annotations,
    ContextKind::Lenses,
    ContextKind::Evidence,
    ContextKind::Artifacts,
    ContextKind::Sessions,
];

/// The kinds a review has. Artifacts shows only for GitHub pull requests and Sessions only
/// for reviews that carry them, so other providers keep the common kinds in the same places.
pub(crate) fn kinds_for(artifacts: bool, sessions: bool) -> &'static [ContextKind] {
    match (artifacts, sessions) {
        (false, false) => &COMMON,
        (true, false) => &WITH_ARTIFACTS,
        (false, true) => &WITH_SESSIONS,
        (true, true) => &WITH_BOTH,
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
    fn sessions_and_artifacts_show_only_when_available() {
        let common = kinds_for(false, false);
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
        let with_artifacts = kinds_for(true, false);
        assert_eq!(with_artifacts.len(), 7);
        assert_eq!(with_artifacts[6], ContextKind::Artifacts);
        assert_eq!(&with_artifacts[..6], common);

        let with_sessions = kinds_for(false, true);
        assert_eq!(with_sessions.len(), 7);
        assert_eq!(with_sessions[6], ContextKind::Sessions);
        assert_eq!(
            &with_sessions[..6],
            common,
            "the common kinds keep their places"
        );

        let all = kinds_for(true, true);
        assert_eq!(all.len(), 8);
        assert_eq!(all[6], ContextKind::Artifacts);
        assert_eq!(all[7], ContextKind::Sessions);
    }

    #[test]
    fn left_and_right_wrap_over_the_available_kinds() {
        for (artifacts, sessions) in [(false, false), (true, false), (false, true), (true, true)] {
            let kinds = kinds_for(artifacts, sessions);
            let (first, last) = (kinds[0], kinds[kinds.len() - 1]);
            assert_eq!(step(last, kinds, true), first);
            assert_eq!(step(first, kinds, false), last);
            assert_eq!(step(kinds[1], kinds, true), kinds[2]);
            assert_eq!(step(kinds[2], kinds, false), kinds[1]);
        }
    }

    #[test]
    fn a_stored_choice_the_review_lacks_falls_back_to_description() {
        let common = kinds_for(false, false);
        assert_eq!(
            resolve(ContextKind::Sessions, common),
            ContextKind::Description
        );
        assert_eq!(
            resolve(ContextKind::Artifacts, common),
            ContextKind::Description
        );
        assert_eq!(resolve(ContextKind::Checks, common), ContextKind::Checks);
        assert_eq!(
            resolve(ContextKind::Artifacts, kinds_for(true, false)),
            ContextKind::Artifacts
        );
        assert_eq!(
            resolve(ContextKind::Sessions, kinds_for(false, true)),
            ContextKind::Sessions
        );
    }

    #[test]
    fn stepping_from_a_kind_the_review_lacks_starts_at_the_first() {
        let common = kinds_for(false, false);
        assert_eq!(step(ContextKind::Sessions, common, true), common[1]);
        assert_eq!(step(ContextKind::Artifacts, common, true), common[1]);
    }

    #[test]
    fn every_kind_has_its_own_id_and_name() {
        let all = kinds_for(true, true);
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a.id(), b.id());
                assert_ne!(a.label(), b.label());
            }
        }
    }
}
