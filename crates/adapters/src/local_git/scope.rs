//! Pinned reads use local objects without replace refs, grafts or lazy fetching.
use super::*;
use diffz_core::scope::{Completion, HiddenPointer, Oid, ScopeCommit, ScopeResult, Unavailable::*};
use std::collections::HashMap;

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

    // Trace output can make a clean negative answer indistinguishable from a read error.
    fn strip_tracing(request: &mut ProcessRequest) {
        for (key, _) in std::env::vars_os() {
            if key
                .to_ascii_uppercase()
                .as_encoded_bytes()
                .starts_with(b"GIT_TRACE")
            {
                request.env_remove.push(key);
            }
        }
    }

    pub(super) fn restrict(request: &mut ProcessRequest) {
        Self::strip_tracing(request);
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
        Self::strip_tracing(&mut request);
        request.deadline = Duration::from_secs(5);
        request.stdout_limit = 1024;
        let output = Runner::run(request, cancel.clone()).map_err(|_| Read)?;
        // Git reports an unknown option as a usage error. A wrapper can
        // refuse the probe without telling us which options Git supports.
        match output.status.code() {
            Some(0) => Ok(()),
            Some(129) => Err(GitVersion),
            _ => Err(Read),
        }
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
            match self.resolve(pins.root, oid.as_str(), cancel.clone()) {
                Ok(id) if id == oid.as_str() => {}
                // Refreshing the installed pins cannot repair an unreadable earlier commit.
                Err(_) if oid != &pins.base && oid != &pins.head => return Err(Read),
                _ => return Err(Changed),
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

    pub(crate) fn deadline(&self) -> std::time::Instant {
        self.pinned_since.expect("pinned comparison") + Duration::from_secs(60)
    }

    // rev-parse cannot distinguish a pruned commit from a failed read. Only
    // accept Git's exact batch response for this full, repository-width ID.
    pub(crate) fn require_completion(
        &self,
        pins: &LocalPins<'_>,
        tip: &Oid,
        cancel: &Cancellation,
    ) -> ScopeResult<()> {
        let oid = tip.as_str();
        if oid.len() != pins.head.as_str().len() {
            return Err(Unverified);
        }
        let mut request = self.request(pins.root).map_err(|_| Read)?;
        request.args.extend(
            [
                "-c",
                "advice.graftFileDeprecated=false",
                "cat-file",
                "--batch-check=%(objectname) %(objecttype)",
            ]
            .map(OsString::from),
        );
        request.stdin = format!("{oid}\n").into_bytes();
        request.stdout_limit = oid.len() + " missing\n".len();
        let output = Runner::run(request, cancel.clone()).map_err(|_| Read)?;
        if !output.status.success() {
            return Err(Read);
        }
        match output.stdout.strip_prefix(oid.as_bytes()) {
            Some(b" commit\n") => Ok(()),
            // Git can report a corrupt object as missing after a diagnostic.
            Some(b" missing\n") if output.stderr.is_empty() => Err(MissingCompletion),
            Some(b" missing\n") => Err(Read),
            _ => Err(Unverified),
        }
    }

    // Only a clean negative answer means sibling. A failed traversal must
    // not turn an unlinked completion into a fresh start.
    fn ancestor(
        &self,
        pins: &LocalPins<'_>,
        tip: &Oid,
        cancel: &Cancellation,
    ) -> ScopeResult<bool> {
        self.prove(pins, &pins.base, tip, cancel)?;
        let mut request = self.request(pins.root).map_err(|_| Read)?;
        request.args.extend(
            [
                // GIT_GRAFT_FILE points at the null device, not a graft file.
                "-c",
                "advice.graftFileDeprecated=false",
                "merge-base",
                "--is-ancestor",
                tip.as_str(),
                pins.head.as_str(),
            ]
            .map(OsString::from),
        );
        let output = Runner::run(request, cancel.clone()).map_err(|_| Read)?;
        if !output.stdout.is_empty() {
            return Err(Unverified);
        }
        match output.status.code() {
            Some(0) => Ok(true),
            Some(1) if output.stderr.is_empty() => Ok(false),
            _ => Err(Unverified),
        }
    }

    pub(crate) fn missing_gitlinks(
        &self,
        pins: &LocalPins<'_>,
        snapshot: &Snapshot,
        linked: Option<&Completion>,
        unlinked: &[Completion],
        cancel: &Cancellation,
    ) -> ScopeResult<(Vec<HiddenPointer>, Vec<i64>)> {
        // Inspect tree entries, not a second text patch: expanding an unchanged
        // rename can make unrelated blob contents exceed the patch parser's limits.
        let mut missing = Vec::new();
        let mut remaining = ParseLimits::default().max_bytes;
        let mut check = |prior: Option<&Completion>| {
            let from = prior.map_or(&pins.base, |p| &p.head);
            let mut request = self.request(pins.root).map_err(|_| Read)?;
            request.stdout_limit = remaining;
            let raw = Self::run_request(
                request,
                [
                    "diff",
                    "--raw",
                    "-z",
                    "--no-abbrev",
                    "--no-renames",
                    "--no-relative",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--submodule=short",
                    "--ignore-submodules=none",
                    from.as_str(),
                    pins.head.as_str(),
                    "--",
                ]
                .map(Into::into)
                .into(),
                cancel.clone(),
            )
            .map_err(|_| Unverified)?;
            remaining = remaining.checked_sub(raw.len()).ok_or(Limit)?;
            collect_missing(
                &raw,
                pins.head.as_str().len(),
                &snapshot.patch,
                prior,
                &mut missing,
            )
        };
        check(None)?;
        // A change since a previous completion may cancel out against the base.
        let mut missing_tips = Vec::new();
        for tip in linked.into_iter().chain(unlinked) {
            if tip.head == pins.base || tip.head == pins.head {
                continue;
            }
            if linked.is_none() {
                match self.require_completion(pins, &tip.head, cancel) {
                    Err(MissingCompletion) => {
                        // Keep the tip in the transaction and invalidate an acknowledgment
                        // if the object disappears or comes back between checks.
                        missing_tips.push(tip.sequence);
                        continue;
                    }
                    result => result?,
                }
                if !self.ancestor(pins, &tip.head, cancel)? {
                    continue;
                }
            }
            check(Some(tip))?;
        }
        Ok((missing, missing_tips))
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
        // --attr-source pins .gitattributes but not the higher-priority local
        // overrides. Ask Git for the shared path, including in linked worktrees.
        let path = self
            .run(
                pins.root,
                [
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-path",
                    "info/attributes",
                ]
                .map(Into::into)
                .into(),
                cancel.clone(),
            )
            .map_err(|_| Unverified)?;
        let path = path.strip_suffix(b"\n").ok_or(Unverified)?;
        #[cfg(unix)]
        let path = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(path);
        #[cfg(not(unix))]
        let path = std::str::from_utf8(path).map_err(|_| Unverified)?;
        let no_override = || {
            Path::new(path).is_absolute()
                && matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        };
        if !no_override() {
            return Err(Unverified);
        }
        let patch = self
            .patch(
                pins.root,
                vec![from.as_str().into(), to.as_str().into(), "--".into()],
                Some(to.as_str()),
                cancel.clone(),
            )
            .map_err(|_| Unverified)?;
        if !no_override() || patch.files.is_empty() != equal {
            return Err(Unverified);
        }
        Ok(patch)
    }
}

struct GitlinkChange<'a> {
    before: Option<&'a str>,
    after: Option<&'a str>,
}

// Without rename detection each raw record has one path, even for a type change.
// Keep the path as bytes: quoting or lossily decoding it can join different files.
fn raw_gitlinks(raw: &[u8], width: usize) -> ScopeResult<HashMap<&[u8], GitlinkChange<'_>>> {
    let mut links = HashMap::new();
    let mut fields = raw.split_inclusive(|b| *b == 0);
    while let Some(header) = fields.next() {
        let header = std::str::from_utf8(header).map_err(|_| Unverified)?;
        let mut parts = header.strip_prefix(':').ok_or(Unverified)?.split(' ');
        let old = parts.next().ok_or(Unverified)?;
        let new = parts.next().ok_or(Unverified)?;
        let old_id = parts.next().ok_or(Unverified)?;
        let new_id = parts.next().ok_or(Unverified)?;
        let status = match (old, new) {
            ("000000", "000000") => return Err(Unverified),
            ("000000", _) => "A\0",
            (_, "000000") => "D\0",
            _ if old.starts_with("100") && new.starts_with("100") || old == new => "M\0",
            _ => "T\0",
        };
        if parts.next() != Some(status) || parts.next().is_some() {
            return Err(Unverified);
        }
        for (mode, id) in [(old, old_id), (new, new_id)] {
            if !matches!(mode, "000000" | "100644" | "100755" | "120000" | "160000")
                || id.len() != width
                || !id.bytes().all(|b| b.is_ascii_hexdigit())
                || (mode == "000000") != id.bytes().all(|b| b == b'0')
            {
                return Err(Unverified);
            }
        }
        let path = fields
            .next()
            .and_then(|p| p.strip_suffix(&[0]))
            .filter(|p| !p.is_empty())
            .ok_or(Unverified)?;
        if old == "160000" || new == "160000" {
            // A single displayed move can account for at most two raw paths.
            if links.len() >= 2 * ParseLimits::default().max_files {
                return Err(Limit);
            }
            let change = GitlinkChange {
                before: (old == "160000").then_some(old_id),
                after: (new == "160000").then_some(new_id),
            };
            if links.insert(path, change).is_some() {
                return Err(Unverified);
            }
        }
    }
    Ok(links)
}

fn collect_missing(
    raw: &[u8],
    width: usize,
    patch: &PatchReport,
    prior: Option<&Completion>,
    missing: &mut Vec<HiddenPointer>,
) -> ScopeResult<()> {
    let mut pending = raw_gitlinks(raw, width)?;
    for file in &patch.files {
        let path = file.path().bytes();
        if file.content == ContentKind::Submodule {
            // The two comparisons share a destination, not necessarily the old
            // pointer: A to C shows C even if the previous review saw A to B.
            let before = file
                .old_oid
                .as_deref()
                .filter(|_| file.old_mode.as_deref() == Some("160000"));
            let after = file
                .new_oid
                .as_deref()
                .filter(|_| file.new_mode.as_deref() == Some("160000"));
            if let Some(change) = pending.get(path)
                && change.after == after
                && (prior.is_some() || change.before == before)
            {
                pending.remove(path);
            }
        } else if file.kind == ChangeKind::Renamed
            && let Some(old) = &file.old_path
        {
            // A rename has no pointer row. It proves only an unchanged move,
            // never an update at a destination that already held another link.
            if let Some(src) = pending.get(old.bytes())
                && let Some(dst) = pending.get(path)
                && src.after.is_none()
                && dst.before.is_none()
                && src.before == dst.after
            {
                pending.remove(old.bytes());
                pending.remove(path);
            }
        }
    }
    if pending.len() + missing.len() > 2 * ParseLimits::default().max_files {
        return Err(Limit);
    }
    let start = missing.len();
    for (path, change) in pending {
        missing.push(HiddenPointer {
            prior: prior.cloned(),
            path: path.to_vec(),
            before: change.before.map(Oid::parse).transpose()?,
            after: change.after.map(Oid::parse).transpose()?,
        });
    }
    // Hash iteration order cannot be part of the user's confirmation.
    missing[start..].sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_gitlinks_keep_path_bytes_and_only_the_link_side_of_a_type_change() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let mut raw = format!(":160000 100644 {a} {b} T\0").into_bytes();
        raw.extend_from_slice(b"x\t\n\xff\0");
        raw.extend_from_slice(format!(":100644 160000 {a} {b} T\0x\t\n\u{fffd}\0").as_bytes());
        let links = raw_gitlinks(&raw, 40).unwrap();
        let removed = &links[b"x\t\n\xff".as_slice()];
        let added = &links["x\t\n\u{fffd}".as_bytes()];
        assert_eq!((removed.before, removed.after), (Some(a.as_str()), None));
        assert_eq!((added.before, added.after), (None, Some(b.as_str())));
    }

    #[test]
    fn raw_gitlinks_require_complete_unambiguous_records() {
        let id = "a".repeat(40);
        let zero = "0".repeat(40);
        let row = format!(":000000 160000 {zero} {id} A\0sub\0");
        for raw in [
            row.trim_end_matches('\0').to_owned(),
            row.replace(&id, &id[..7]),
            row.replace(&id, &zero),
            row.replace(" A", " M"),
            row.repeat(2),
        ] {
            assert!(matches!(raw_gitlinks(raw.as_bytes(), 40), Err(Unverified)));
        }
    }
}
