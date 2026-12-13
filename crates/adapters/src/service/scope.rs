use super::*;
use crate::{
    github::scope::{GithubKey, GithubScope},
    local_git::scope::LocalPins,
};
use diffz_core::scope::{Unavailable::*, *};

/// The only sources for which we can recover both immutable endpoints.
enum Source<'a> {
    Github(GithubScope<'a>, GithubKey),
    Local(LocalGit, LocalPins<'a>),
}
impl Source<'_> {
    fn options(
        &self,
        store: &Store,
        snapshot: &Snapshot,
        cancel: &Cancellation,
    ) -> ScopeResult<ScopeOptions> {
        match self {
            Self::Github(gh, key) => {
                let head = Oid::parse(&gh.target.head)?;
                let base = Oid::parse(&gh.target.comparison_base)?;
                let since = store
                    .github_completion(key)
                    .map_err(|_| Storage)?
                    .ok_or(NoCompletion)
                    .and_then(|c| {
                        let pair = gh.prove(&c.head, &head)?;
                        Ok((c, pair))
                    });
                let (commits, overlap) =
                    gh.history(since.as_ref().ok().map(|(c, pair)| (&c.head, pair)));
                let since = since.and_then(|(c, _)| overlap.map(|()| c));
                gh.verify()?;
                Ok(ScopeOptions {
                    head,
                    base,
                    since,
                    commits,
                    local: None,
                })
            }
            Self::Local(git, pins) => {
                let local = store.local_options(pins).map_err(|_| Storage)?;
                let since = local.linked.clone().ok_or(NoCompletion).and_then(|c| {
                    git.require_completion(pins, &c.head, cancel)?;
                    git.prove(pins, &c.head, &pins.head, cancel)?;
                    Ok(c)
                });
                Ok(ScopeOptions {
                    head: pins.head.clone(),
                    base: pins.base.clone(),
                    since,
                    commits: git.scope_commits(pins, snapshot, cancel),
                    local: Some(local),
                })
            }
        }
    }
    fn latest(&self, store: &Store) -> ScopeResult<Completion> {
        match self {
            Self::Github(_, key) => store.github_completion(key).map_err(|_| Storage)?,
            Self::Local(_, pins) => store.local_options(pins).map_err(|_| Storage)?.linked,
        }
        .ok_or(NoCompletion)
    }
    fn compare(
        &self,
        store: &Store,
        snapshot: &Snapshot,
        scope: ReviewScope,
        cancel: &Cancellation,
    ) -> ScopeResult<ScopedComparison> {
        let (from, to, completion, graph) = match scope {
            ReviewScope::Everything => unreachable!(),
            ReviewScope::Since(c) => {
                if c != self.latest(store)? {
                    return Err(Stale);
                }
                let to = match self {
                    Self::Github(gh, _) => Oid::parse(&gh.target.head)?,
                    Self::Local(git, pins) => {
                        git.require_completion(pins, &c.head, cancel)?;
                        pins.head.clone()
                    }
                };
                (c.head.clone(), to, Some(c), None)
            }
            ReviewScope::Range { from, to } => {
                let check = |base: &Oid, rows: &[ScopeCommit]| {
                    let member = |oid: &Oid| oid == base || rows.iter().any(|c| c.oid == *oid);
                    (member(&from) && member(&to)).then_some(()).ok_or(Changed)
                };
                let graph = match self {
                    Self::Github(gh, _) => {
                        let graph = gh.commits()?;
                        check(&Oid::parse(&gh.target.comparison_base)?, &graph.commits)?;
                        Some(graph)
                    }
                    Self::Local(git, pins) => {
                        check(&pins.base, &git.scope_commits(pins, snapshot, cancel)?)?;
                        None
                    }
                };
                (from, to, None, graph)
            }
        };
        let patch = match self {
            Self::Github(gh, _) => gh.patch(&from, &to, graph)?,
            Self::Local(git, pins) => git.scope_patch(pins, &from, &to, cancel)?,
        };
        if let Some(c) = &completion
            && *c != self.latest(store)?
        {
            return Err(Stale);
        }
        Ok(ScopedComparison {
            source: snapshot.id.clone(),
            from,
            to,
            completion,
            patch: Arc::new(patch),
        })
    }
}

impl Services {
    fn with_scope<T>(
        &self,
        snapshot: &Snapshot,
        cancel: &Cancellation,
        read: impl FnOnce(Source<'_>) -> ScopeResult<T>,
    ) -> ScopeResult<T> {
        let _permit = self
            .permit(cancel)
            .map_err(|_| if cancel.cancelled() { Cancelled } else { Read })?;
        if cancel.cancelled() {
            return Err(Cancelled);
        }
        if !snapshot.verify_identity() {
            return Err(Changed);
        }
        let result = (|| {
            if let Some(target) = &snapshot.remote {
                let key = GithubKey::new(target)?;
                if snapshot.local.is_some() {
                    return Err(Changed);
                }
                let reader = self
                    .provider_for(&target.provider)
                    .map_err(|_| Unsupported)?
                    .github_scope_reader()
                    .ok_or(Read)?;
                let gh = GithubScope {
                    reader,
                    target,
                    cancel,
                    started: std::time::Instant::now(),
                };
                gh.verify()?;
                read(Source::Github(gh, key))
            } else {
                if !snapshot
                    .local
                    .as_ref()
                    .is_some_and(|r| r.capture == LocalCapture::Compare)
                {
                    return Err(Unsupported);
                }
                let git = self.git.as_ref().ok_or(Read)?.pinned();
                let pins = git.pins(snapshot, cancel)?;
                read(Source::Local(git, pins))
            }
        })();
        if cancel.cancelled() {
            Err(Cancelled)
        } else {
            result
        }
    }
    pub(super) fn options(
        &self,
        snapshot: &Snapshot,
        cancel: &Cancellation,
    ) -> ScopeResult<ScopeOptions> {
        self.with_scope(snapshot, cancel, |source| {
            source.options(&self.store, snapshot, cancel)
        })
    }
    pub(super) fn compare(
        &self,
        snapshot: &Snapshot,
        scope: ReviewScope,
        cancel: &Cancellation,
    ) -> ScopeResult<Option<ScopedComparison>> {
        if scope == ReviewScope::Everything {
            return Ok(None);
        }
        self.with_scope(snapshot, cancel, |source| {
            source
                .compare(&self.store, snapshot, scope, cancel)
                .map(Some)
        })
    }
    pub(super) fn local_action(
        &self,
        snapshot: &Snapshot,
        action: LocalAction,
        cancel: &Cancellation,
    ) -> ScopeResult<LocalOutcome> {
        if snapshot.remote.is_some() {
            return Err(Unsupported);
        }
        self.with_scope(snapshot, cancel, |source| {
            let Source::Local(git, pins) = source else {
                return Err(Unsupported);
            };
            let (action, approval) = match action {
                LocalAction::Acknowledge(evidence) => (
                    LocalAction::Done {
                        expected: evidence.expected.clone(),
                    },
                    Some(evidence),
                ),
                other => (other, None),
            };
            let mut tips = Vec::new();
            match &action {
                LocalAction::Done { expected: None } => tips = self.store.unlinked_tips(&pins)?,
                LocalAction::Continue(prior) => {
                    if !self
                        .store
                        .local_options(&pins)
                        .map_err(|_| Storage)?
                        .choices
                        .contains(prior)
                    {
                        return Err(Stale);
                    }
                    git.require_completion(&pins, &prior.head, cancel)?;
                    git.prove(&pins, &prior.head, &pins.head, cancel)?;
                }
                LocalAction::Done {
                    expected: Some(prior),
                } => {
                    if self
                        .store
                        .local_options(&pins)
                        .map_err(|_| Storage)?
                        .linked
                        .as_ref()
                        != Some(prior)
                    {
                        return Err(Stale);
                    }
                    git.require_completion(&pins, &prior.head, cancel)?;
                    git.prove(&pins, &prior.head, &pins.head, cancel)?;
                }
                LocalAction::Acknowledge(_) => unreachable!(),
            }
            // An ordinary capture may have followed replace refs. Only the original
            // objects can establish history, with the same display options as before.
            let patch = git
                .capture_patch(
                    pins.root,
                    pins.base.as_str(),
                    pins.head.as_str(),
                    cancel.clone(),
                )
                .map_err(|_| Unverified)?;
            if !snapshot.matches_patch(&patch) {
                return Err(ComparisonMismatch);
            }
            drop(patch);
            if let LocalAction::Done { expected } = &action {
                let (changes, missing_tips) =
                    git.missing_gitlinks(&pins, snapshot, expected.as_ref(), &tips, cancel)?;
                if !changes.is_empty() || approval.is_some() {
                    let evidence = LocalDisclosure {
                        source: snapshot.id.clone(),
                        root: pins.root.into(),
                        base: pins.base.clone(),
                        head: pins.head.clone(),
                        expected: expected.clone(),
                        tips: tips.clone(),
                        missing_tips,
                        changes,
                    };
                    if std::time::Instant::now() >= git.deadline() {
                        return Err(Limit);
                    }
                    match approval {
                        None => return Ok(LocalOutcome::Refused(Arc::new(evidence))),
                        Some(seen) if evidence.changes.is_empty() || *seen != evidence => {
                            return Err(Stale);
                        }
                        Some(_) => {}
                    }
                }
            }
            if self
                .store
                .local_action(&pins, &action, &tips, git.deadline(), cancel)
                .map_err(|_| Storage)?
            {
                Ok(LocalOutcome::Saved)
            } else {
                Err(Stale)
            }
        })
    }
}

#[cfg(all(test, unix))]
mod tests;
