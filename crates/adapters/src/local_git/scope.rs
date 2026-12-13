//! Pinned reads use local objects without replace refs, grafts or lazy fetching.
use super::*;
use diffz_core::scope::{Oid, ScopeCommit, ScopeResult, Unavailable::*};

pub(crate) struct LocalPins<'a> {
    pub snapshot: &'a SnapshotId,
    pub root: &'a Path,
    pub base: Oid,
    pub head: Oid,
}

impl LocalGit {
    pub(crate) fn pinned(&self) -> Self {
        Self {
            program: self.program.clone(),
            pinned_since: Some(std::time::Instant::now()),
        }
    }

    pub(super) fn restrict(request: &mut ProcessRequest) {
        request
            .args
            .extend(["--no-replace-objects", "--no-lazy-fetch"].map(OsString::from));
        for key in [
            "GIT_COMMON_DIR",
            "GIT_SHALLOW_FILE",
            "GIT_CONFIG_PARAMETERS",
            "GIT_NAMESPACE",
        ] {
            request.env_remove.push(key.into());
        }
        request.env.insert("GIT_ALLOW_PROTOCOL".into(), "".into());
        request.env.insert(
            "GIT_GRAFT_FILE".into(),
            (if cfg!(windows) { "NUL" } else { "/dev/null" }).into(),
        );
    }

    // Git parses global options before --version without opening a repository.
    // Probe the flags themselves so vendor backports work too.
    fn check_options(&self, cancel: &Cancellation) -> ScopeResult<()> {
        let mut request = ProcessRequest::new(self.program.clone()).args([
            "--no-lazy-fetch",
            "--attr-source=HEAD",
            "--version",
        ]);
        request.deadline = Duration::from_secs(5);
        request.stdout_limit = 1024;
        let output = Runner::run(request, cancel.clone()).map_err(|_| Read)?;
        if !output.status.success() {
            return Err(GitVersion);
        }
        Ok(())
    }

    pub(crate) fn pins<'a>(
        &self,
        snapshot: &'a Snapshot,
        cancel: &Cancellation,
    ) -> ScopeResult<LocalPins<'a>> {
        let repo = snapshot.local.as_ref().ok_or(Unsupported)?;
        if repo.capture != LocalCapture::Compare || snapshot.remote.is_some() {
            return Err(Unsupported);
        }
        let root = &repo.root;
        let base = Oid::parse(repo.base.as_deref().ok_or(Changed)?)?;
        // Older captures kept the pins only in the identity-bound origin. Match the
        // entire prefix: the root itself may contain colons, escapes or raw bytes.
        let suffix = snapshot
            .origin
            .strip_prefix(&format!("git:{root:?}:{}:", base.as_str()))
            .ok_or(Changed)?;
        let head = Oid::parse(suffix)?;
        if head.as_str() != suffix
            || snapshot.local_head.as_deref().is_some_and(|h| h != suffix)
            || root.canonicalize().map_err(|_| Changed)?.as_os_str() != root.as_os_str()
        {
            return Err(Changed);
        }
        self.refuse_inside(root).map_err(|_| Changed)?;
        self.check_options(cancel)?;
        let raw = self
            .run(
                root,
                vec!["rev-parse".into(), "--show-toplevel".into()],
                cancel.clone(),
            )
            .map_err(|_| Read)?;
        if raw.strip_suffix(b"\n") != Some(root.as_os_str().as_encoded_bytes()) {
            return Err(Changed);
        }
        let format = self
            .run(
                root,
                [
                    "rev-parse",
                    "--is-shallow-repository",
                    "--show-object-format",
                ]
                .map(Into::into)
                .into(),
                cancel.clone(),
            )
            .map_err(|_| Read)?;
        if !matches!(
            (format.as_slice(), suffix.len()),
            (b"false\nsha1\n", 40) | (b"false\nsha256\n", 64)
        ) {
            return Err(Changed);
        }
        let pins = LocalPins {
            snapshot: &snapshot.id,
            root,
            base,
            head,
        };
        self.prove(&pins, &pins.base, &pins.head, cancel)?;
        Ok(pins)
    }

    /// Use the merge base only as a predicate, never as a replacement endpoint.
    pub(crate) fn prove(
        &self,
        pins: &LocalPins<'_>,
        from: &Oid,
        to: &Oid,
        cancel: &Cancellation,
    ) -> ScopeResult<()> {
        for oid in [to, from] {
            if oid.as_str().len() != pins.head.as_str().len() {
                return Err(Changed);
            }
            if is_empty_tree(oid.as_str()) && oid == &pins.base && oid != &pins.head {
                continue;
            }
            if self
                .resolve(pins.root, oid.as_str(), cancel.clone())
                .as_deref()
                .ok()
                != Some(oid.as_str())
            {
                return Err(Changed);
            }
        }
        if from == to || is_empty_tree(from.as_str()) {
            return Ok(());
        }
        if is_empty_tree(to.as_str()) {
            return Err(NotAncestor);
        }
        let base = self
            .run(
                pins.root,
                vec![
                    "merge-base".into(),
                    from.as_str().into(),
                    to.as_str().into(),
                ],
                cancel.clone(),
            )
            .map_err(|_| NotAncestor)?;
        if object_id(&base).map_err(|_| Changed)? != from.as_str() {
            return Err(NotAncestor);
        }
        Ok(())
    }

    pub(crate) fn scope_commits(
        &self,
        pins: &LocalPins<'_>,
        snapshot: &Snapshot,
        cancel: &Cancellation,
    ) -> ScopeResult<Vec<ScopeCommit>> {
        let saved = snapshot
            .overview
            .commits
            .as_ref()
            .filter(|l| !l.truncated && l.commits.len() <= COMMIT_LIMIT)
            .ok_or(Incomplete)?;
        // Overview is outside snapshot identity. Check it against the objects, not row order.
        let list = self
            .commits(
                pins.root,
                pins.base.as_str(),
                pins.head.as_str(),
                cancel.clone(),
            )
            .map_err(|_| Incomplete)?;
        if list.truncated || list.commits.len() != saved.commits.len() {
            return Err(Incomplete);
        }
        list.commits
            .into_iter()
            .zip(&saved.commits)
            .map(|(c, s)| {
                if c.sha != s.sha || c.parent != s.parent || c.other_parents != s.other_parents {
                    return Err(Incomplete);
                }
                Ok(ScopeCommit {
                    oid: Oid::parse(&c.sha)?,
                    subject: c.subject,
                    parents: c
                        .parent
                        .iter()
                        .chain(&c.other_parents)
                        .map(|p| Oid::parse(p))
                        .collect::<ScopeResult<_>>()?,
                })
            })
            .collect()
    }

    pub(crate) fn check_gitlinks(
        &self,
        pins: &LocalPins<'_>,
        snapshot: &Snapshot,
        prior: Option<&Oid>,
        cancel: &Cancellation,
    ) -> ScopeResult<()> {
        // A range would also change the attribute source. Only expose ignored
        // submodules so a visible binary change still matches the saved patch.
        let with_links = |from: &Oid, renames: bool| {
            let mut args = vec!["--ignore-submodules=none".into()];
            if !renames {
                args.push("--no-renames".into());
            }
            args.extend([from.as_str().into(), pins.head.as_str().into(), "--".into()]);
            self.patch(pins.root, args, None, cancel.clone())
                .map_err(|_| Unverified)
        };
        if !snapshot.matches_patch(&with_links(&pins.base, true)?) {
            return Err(HiddenSubmodule);
        }
        // A link can return to its original value or disappear since the prior
        // completion, leaving no trace in the full base-to-head comparison.
        if let Some(from) = prior.filter(|oid| *oid != &pins.base && *oid != &pins.head) {
            // The two comparisons share a destination, not necessarily an old
            // pointer. A pure rename omits both modes and IDs, so expand moves.
            fn links(patch: &PatchReport) -> impl Iterator<Item = (&RepoPath, Option<&str>)> {
                patch
                    .files
                    .iter()
                    .filter(|f| f.content == ContentKind::Submodule)
                    .map(|f| (f.path(), f.new_oid.as_deref()))
            }
            let expanded;
            let full = if snapshot
                .patch
                .files
                .iter()
                .any(|f| f.kind == ChangeKind::Renamed)
            {
                expanded = with_links(&pins.base, false)?;
                &expanded
            } else {
                &snapshot.patch
            };
            let shown: std::collections::HashSet<_> = links(full).collect();
            if links(&with_links(from, false)?).any(|link| !shown.contains(&link)) {
                return Err(HiddenSubmodule);
            }
        }
        Ok(())
    }

    pub(crate) fn scope_patch(
        &self,
        pins: &LocalPins<'_>,
        from: &Oid,
        to: &Oid,
        cancel: &Cancellation,
    ) -> ScopeResult<PatchReport> {
        self.prove(pins, from, to, cancel)?;
        let tree = |oid: &Oid| {
            let raw = self
                .run(
                    pins.root,
                    vec![
                        "rev-parse".into(),
                        "--verify".into(),
                        "--end-of-options".into(),
                        format!("{}^{{tree}}", oid.as_str()).into(),
                    ],
                    cancel.clone(),
                )
                .map_err(|_| Changed)?;
            object_id(&raw).map_err(|_| Changed)
        };
        let equal = tree(from)? == tree(to)?;
        let patch = self
            .patch(
                pins.root,
                vec![from.as_str().into(), to.as_str().into(), "--".into()],
                Some(to.as_str()),
                cancel.clone(),
            )
            .map_err(|_| Unverified)?;
        if patch.files.is_empty() != equal {
            return Err(Unverified);
        }
        Ok(patch)
    }
}
