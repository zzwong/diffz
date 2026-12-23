//! Git input is read-only. It does not check out files, alter the index, run hooks, textconv, or diff drivers.
mod batch;
pub(crate) mod scope;
use crate::{
    Result,
    process::{ProcessRequest, Runner},
};
use diffz_core::{
    commits::{
        AGENT_TRAILERS, COMMIT_LIMIT, CommitFile, CommitInfo, CommitList, Trailer, agent_trailer,
        empty_tree, is_empty_tree,
    },
    domain::*,
    patch::*,
    provider::Cancellation,
    review_details::ReviewNotice,
    revisions::{BlobRead, DISK_CHANGED, FileRead, MAX_FILE_BYTES, lacks_side, side_path},
};
use std::{
    ffi::OsString,
    fs::OpenOptions,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};
/// The metadata line that holds an untracked binary file's digest, which follows this prefix.
const UNTRACKED_DIGEST: &str = "untracked binary content digest: ";
const NO_OBJECT: &str = "Git recorded no object for this file.";
#[derive(Debug, Clone)]
pub enum LocalMode {
    Compare { base: String, head: String },
    Staged,
    WorkingTree,
    Changes,
}
pub struct LocalGit {
    program: PathBuf,
    pinned_since: Option<std::time::Instant>,
}
impl LocalGit {
    pub fn new(program: PathBuf) -> Self {
        Self {
            program,
            pinned_since: None,
        }
    }
    pub fn program(&self) -> &Path {
        &self.program
    }
    pub fn status_porcelain(&self, root: &Path, cancel: Cancellation) -> Result<Vec<u8>> {
        self.run(
            root,
            vec!["status".into(), "--porcelain=v2".into(), "--branch".into()],
            cancel,
        )
    }
    fn request(&self, root: &Path) -> Result<ProcessRequest> {
        let mut r = ProcessRequest::new(self.program.clone()).args([
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.pager=cat",
            "-C",
        ]);
        r.args.push(root.as_os_str().into());
        r.deadline = Duration::from_secs(60);
        if let Some(start) = self.pinned_since {
            Self::restrict(&mut r);
            r.deadline = r
                .deadline
                .checked_sub(start.elapsed())
                .ok_or("Git comparison deadline exceeded")?;
        }
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_OBJECT_DIRECTORY",
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_EXTERNAL_DIFF",
            "GIT_DIFF_OPTS",
        ] {
            r.env_remove.push(key.into());
        }
        // Drop command-level config injection while retaining the user's normal global credentials.
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("GIT_CONFIG_KEY_")
                || k.to_string_lossy().starts_with("GIT_CONFIG_VALUE_")
                || k == "GIT_CONFIG_COUNT"
            {
                r.env_remove.push(k);
            }
        }
        Ok(r)
    }
    fn run(&self, root: &Path, args: Vec<OsString>, cancel: Cancellation) -> Result<Vec<u8>> {
        Self::run_request(self.request(root)?, args, cancel)
    }
    fn run_request(
        mut request: ProcessRequest,
        args: Vec<OsString>,
        cancel: Cancellation,
    ) -> Result<Vec<u8>> {
        request.args.extend(args);
        let out = Runner::run(request, cancel)?;
        if !out.status.success() {
            return Err(format!(
                "Git could not read the repository (exit {:?}); the worktree was left untouched",
                out.status.code()
            )
            .into());
        }
        Ok(out.stdout)
    }
    fn resolve(&self, root: &Path, value: &str, cancel: Cancellation) -> Result<String> {
        if value.is_empty() || value.starts_with('-') || value.contains('\0') {
            return Err("invalid revision expression".into());
        }
        let raw = self.run(
            root,
            vec![
                "rev-parse".into(),
                "--verify".into(),
                "--end-of-options".into(),
                format!("{value}^{{commit}}").into(),
            ],
            cancel,
        )?;
        object_id(&raw)
    }
    fn patch(
        &self,
        root: &Path,
        extra: Vec<OsString>,
        attr_source: Option<&str>,
        cancel: Cancellation,
    ) -> Result<PatchReport> {
        let raw = self.patch_bytes(root, extra, attr_source, cancel)?;
        Ok(parse_patch(&raw, ParseLimits::default())?)
    }
    fn patch_bytes(
        &self,
        root: &Path,
        extra: Vec<OsString>,
        attr_source: Option<&str>,
        cancel: Cancellation,
    ) -> Result<Vec<u8>> {
        let mut args: Vec<OsString> = [
            // The counted patch parser requires a prefix even on blank context rows.
            "-c",
            "diff.suppressBlankEmpty=false",
            // A stat-only change can otherwise refresh the index during git diff.
            "-c",
            "diff.autoRefreshIndex=false",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--full-index",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--find-renames",
            // Other formats omit gitlink headers or expand a different repository's files.
            "--submodule=short",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        let mut request = self.request(root)?;
        if let Some(oid) = attr_source {
            // Only ranges ignore unversioned attributes. Done and Continue must
            // reproduce the ordinary capture even though their reads are pinned.
            request.env.insert("GIT_ATTR_NOSYSTEM".into(), "1".into());
            request.args.push("-c".into());
            request.args.push(if cfg!(windows) {
                "core.attributesFile=NUL".into()
            } else {
                "core.attributesFile=/dev/null".into()
            });
            request.args.push(format!("--attr-source={oid}").into());
            args.push("--no-relative".into());
            // A worktree .gitmodules can override diff.ignoreSubmodules, but not this flag.
            args.push("--ignore-submodules=none".into());
        }
        args.extend(extra);
        Self::run_request(request, args, cancel)
    }
    /// Reproduce the ordinary comparison, including worktree attributes and ignored gitlinks.
    pub(crate) fn capture_patch(
        &self,
        root: &Path,
        base: &str,
        head: &str,
        cancel: Cancellation,
    ) -> Result<PatchReport> {
        self.patch(
            root,
            vec![base.into(), head.into(), "--".into()],
            None,
            cancel,
        )
    }
    pub fn snapshot(&self, path: &Path, mode: LocalMode, cancel: Cancellation) -> Result<Snapshot> {
        let inside = path.canonicalize()?;
        let raw_root = self.run(
            &inside,
            vec!["rev-parse".into(), "--show-toplevel".into()],
            cancel.clone(),
        )?;
        let raw_root = raw_root.strip_suffix(b"\n").unwrap_or(&raw_root);
        #[cfg(unix)]
        let root = {
            use std::os::unix::ffi::OsStringExt;
            PathBuf::from(OsString::from_vec(raw_root.to_vec())).canonicalize()?
        };
        #[cfg(not(unix))]
        let root = PathBuf::from(
            std::str::from_utf8(raw_root).map_err(|_| "repository root is not UTF-8")?,
        )
        .canonicalize()?;
        self.refuse_inside(&root)?;
        let capture = match mode {
            LocalMode::Compare { .. } => LocalCapture::Compare,
            LocalMode::Staged => LocalCapture::Staged,
            LocalMode::Changes => LocalCapture::Changes,
            LocalMode::WorkingTree => LocalCapture::WorkingTree,
        };
        let (mut snapshot, base) = self.capture(&root, mode, cancel)?;
        // Off Unix a root that is not UTF-8 cannot be saved; such a review reads as one saved
        // before the root was kept.
        if cfg!(unix) || root.to_str().is_some() {
            snapshot.local = Some(LocalRepository {
                root,
                capture,
                base,
            });
        }
        Ok(snapshot)
    }
    fn refuse_inside(&self, root: &Path) -> Result<()> {
        // The PATH lookup keeps a symlinked tool's own name, so check where it really points too.
        if self.program.starts_with(root) || self.program.canonicalize()?.starts_with(root) {
            return Err("the Git executable cannot live inside the repository under review".into());
        }
        Ok(())
    }
    /// The review at `root`, and the commit its base side came from when there is one.
    fn capture(
        &self,
        root: &Path,
        mode: LocalMode,
        cancel: Cancellation,
    ) -> Result<(Snapshot, Option<String>)> {
        let root = root.to_path_buf();
        match mode {
            LocalMode::Compare { base, head } => {
                // A root commit opens against the empty tree, which is no commit and shares no
                // history to merge.
                let base_oid = (!is_empty_tree(&base))
                    .then(|| self.resolve(&root, &base, cancel.clone()))
                    .transpose()?;
                let head_oid = self.resolve(&root, &head, cancel.clone())?;
                let common = match base_oid {
                    Some(base_oid) => object_id(&self.run(
                        &root,
                        vec![
                            "merge-base".into(),
                            base_oid.into(),
                            head_oid.clone().into(),
                        ],
                        cancel.clone(),
                    )?)?,
                    None => empty_tree(head_oid.len())
                        .filter(|tree| tree.eq_ignore_ascii_case(&base))
                        .ok_or("the empty tree given as the base uses another object format")?
                        .to_owned(),
                };
                let patch = self.capture_patch(&root, &common, &head_oid, cancel.clone())?;
                let mut s = Snapshot::with_origin(
                    format!("{} · {base}…{head}", root.display()),
                    patch,
                    None,
                    vec![],
                    format!("git:{root:?}:{common}:{head_oid}"),
                );
                s.local_head = Some(head_oid.clone());
                // The root and fixed object IDs distinguish sessions with matching patch text.
                s.title
                    .push_str(&format!(" · {} → {}", &common[..12], &head_oid[..12]));
                // The diff stands without the list, so a Git that cannot produce it only costs the list.
                match self.commits(&root, &common, &head_oid, cancel.clone()) {
                    Ok(list) => s.overview.commits = Some(list),
                    Err(e) if cancel.cancelled() => return Err(e),
                    Err(_) => s.overview.notices.push(ReviewNotice::Error(
                        "Git could not list this range's commits, so the review shows none.".into(),
                    )),
                }
                Ok((s, Some(common)))
            }
            LocalMode::Staged | LocalMode::WorkingTree | LocalMode::Changes => {
                let staged = matches!(mode, LocalMode::Staged);
                let combined = matches!(mode, LocalMode::Changes);
                let (scope, label) = if combined {
                    ("changes", "All changes")
                } else if staged {
                    ("staged", "staged")
                } else {
                    ("worktree", "working tree + untracked")
                };
                let base = || -> Result<Option<String>> {
                    if combined {
                        self.changes_base(&root, cancel.clone()).map(Some)
                    } else if staged {
                        Ok(self.resolve(&root, "HEAD", cancel.clone()).ok())
                    } else {
                        Ok(None)
                    }
                };
                let extras = |patch: &PatchReport| {
                    if staged {
                        Ok(Vec::new())
                    } else {
                        self.untracked(&root, patch, cancel.clone())
                    }
                };
                for _ in 0..3 {
                    let before = base()?;
                    let read = || {
                        let mut args = Vec::new();
                        if staged {
                            args.push("--cached".into());
                        } else if let Some(oid) = &before {
                            args.push(oid.into());
                        }
                        args.push("--".into());
                        self.patch_bytes(&root, args, None, cancel.clone())
                    };
                    let first = read()?;
                    let mut a = parse_patch(&first, ParseLimits::default())?;
                    let untracked = extras(&a)?;
                    // Equal Git bytes parse identically. On a mismatch, preserve the
                    // parsed comparison for differences such as ignored preambles.
                    let stable = {
                        let second = read()?;
                        if first == second {
                            untracked == extras(&a)?
                        } else {
                            let b = parse_patch(&second, ParseLimits::default())?;
                            let other = extras(&b)?;
                            a == b && untracked == other
                        }
                    };
                    drop(first);
                    let after = base()?;
                    if before == after && stable {
                        if combined {
                            // Git reports a staged deletion followed by a recreation as two
                            // unrelated paths. Never offer two review targets for one file.
                            for added in &untracked {
                                if a.files.iter().any(|f| {
                                    f.kind == ChangeKind::Deleted && f.old_path == added.new_path
                                }) {
                                    return Err(format!("{} was staged for deletion and recreated. Review Staged and Working tree separately.", added.display_path()).into());
                                }
                            }
                        }
                        a.files.extend(untracked);
                        let s = Snapshot::with_origin(
                            if combined {
                                format!("{label} · {}", root.display())
                            } else {
                                format!("{} · {label} (double-captured)", root.display())
                            },
                            a,
                            None,
                            vec![],
                            format!("git:{root:?}:{scope}"),
                        );
                        return Ok((s, before));
                    }
                }
                Err(
                    "the local source changed during capture; the previous session was preserved"
                        .into(),
                )
            }
        }
    }
    // Use the repository's own object format before its first commit. A failed
    // rev-parse alone is not evidence of an unborn branch.
    fn changes_base(&self, root: &Path, cancel: Cancellation) -> Result<String> {
        match self.resolve(root, "HEAD", cancel.clone()) {
            Ok(head) => Ok(head),
            Err(error) => {
                let status = self.run(
                    root,
                    ["status", "--porcelain=v2", "--branch", "-uno"]
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                    cancel.clone(),
                )?;
                if !status.starts_with(b"# branch.oid (initial)\n") {
                    return Err(error);
                }
                object_id(
                    &self.run(
                        root,
                        ["hash-object", "-t", "tree", "--stdin"]
                            .into_iter()
                            .map(Into::into)
                            .collect(),
                        cancel,
                    )?,
                )
            }
        }
    }
    /// The commits from `common` to `head`, with their agent trailers and the files each changed
    /// against its first parent, read with one `git log`.
    fn commits(
        &self,
        root: &Path,
        common: &str,
        head: &str,
        cancel: Cancellation,
    ) -> Result<CommitList> {
        let keys: String = AGENT_TRAILERS
            .iter()
            .map(|(key, _)| format!("key={key},"))
            .collect();
        // Each commit starts with a record separator, which no status letter does, so a path or a
        // subject cannot be read as the start of another commit.
        let format = format!(
            "--format=%x1e%H%x00%P%x00%s%x00%(trailers:{keys}unfold,separator=%x1f,key_value_separator=%x1d)%x00"
        );
        let range = if is_empty_tree(common) {
            head.to_owned()
        } else {
            format!("{common}..{head}")
        };
        let raw = self.run(
            root,
            [
                "-c",
                "log.showSignature=false",
                "log",
                "--no-color",
                "--no-ext-diff",
                "--encoding=UTF-8",
                "--root",
                "-z",
                "--name-status",
                "--find-renames",
                // A merge lists what it brought in against its first parent, the side "Open this
                // commit" compares it with.
                "--diff-merges=first-parent",
                &format!("--max-count={}", COMMIT_LIMIT + 1),
                &format,
                "--end-of-options",
                &range,
                "--",
            ]
            .into_iter()
            .map(Into::into)
            .collect(),
            cancel,
        )?;
        let mut commits = parse_log(&raw)?;
        let truncated = commits.len() > COMMIT_LIMIT;
        commits.truncate(COMMIT_LIMIT);
        commits.reverse();
        Ok(CommitList {
            commits,
            truncated,
            root: root.to_str().map(str::to_owned),
        })
    }
    /// The whole of `file` on `side`, read by object ID, or from disk for the head side of a
    /// working-tree review. The patch must already have been asked, through
    /// [`diffz_core::revisions::from_patch`]; files it answers are not read here.
    pub fn read(
        &self,
        repo: &LocalRepository,
        file: &FileChange,
        side: Side,
        cancel: Cancellation,
    ) -> FileRead {
        self.read_files(repo, &[(file, side)], &cancel)
            .pop()
            .unwrap_or_else(|| FileRead::Unavailable("process cancelled".into()))
    }
    /// The ID of the blob `file` holds on `side`.
    fn object_of(
        &self,
        repo: &LocalRepository,
        file: &FileChange,
        side: Side,
        cancel: Cancellation,
    ) -> Result<String> {
        let recorded = match side {
            Side::Left => file.old_oid.as_deref(),
            Side::Right => file.new_oid.as_deref(),
        }
        .and_then(|oid| object_id(oid.as_bytes()).ok())
        .filter(|oid| oid.bytes().any(|b| b != b'0'));
        match recorded {
            Some(oid) => Ok(oid),
            // Git prints no `index` line when both sides hold the same blob.
            None if file.old_oid.is_none() && file.new_oid.is_none() => {
                self.unchanged_blob(repo, file, cancel)
            }
            None => Err(NO_OBJECT.into()),
        }
    }
    /// The bytes of the blob `file` holds on `side`, found the way [`Self::read`] finds it,
    /// or from disk for the head side of a working-tree review. The bytes are never
    /// interpreted. A blob over `cap` is not read: its size comes back instead.
    pub fn read_blob(
        &self,
        repo: &LocalRepository,
        file: &FileChange,
        side: Side,
        cap: u64,
        cancel: Cancellation,
    ) -> BlobRead {
        self.blob(repo, file, side, cap, cancel)
            .unwrap_or_else(|e| BlobRead::Unavailable(e.to_string()))
    }
    fn blob(
        &self,
        repo: &LocalRepository,
        file: &FileChange,
        side: Side,
        cap: u64,
        cancel: Cancellation,
    ) -> Result<BlobRead> {
        if lacks_side(file, side) {
            return Ok(BlobRead::Missing);
        }
        if file.content == ContentKind::Submodule {
            return Ok(BlobRead::Unavailable(
                "A submodule has no file contents.".into(),
            ));
        }
        let root = &repo.root;
        self.refuse_inside(root)?;
        let on_disk = side == Side::Right && repo.capture.reads_worktree();
        // An untracked file has no object; its digest at capture stands in for one.
        if on_disk && file.kind == ChangeKind::Added && file.new_oid.is_none() {
            let digest = file
                .metadata
                .iter()
                .find_map(|line| line.strip_prefix(UNTRACKED_DIGEST))
                .ok_or(NO_OBJECT)?;
            return untracked_blob(root, side_path(file, side), digest, cap);
        }
        let oid = self.object_of(repo, file, side, cancel.clone())?;
        if on_disk {
            return worktree_blob(root, side_path(file, side), &oid, cap);
        }
        self.objects(root, vec![oid], cap, &cancel)?
            .pop()
            .ok_or_else(|| NO_OBJECT.into())
    }
    fn legacy_blob(
        &self,
        root: &Path,
        oid: String,
        cap: u64,
        cancel: Cancellation,
    ) -> Result<BlobRead> {
        let size = self.run(
            root,
            vec!["cat-file".into(), "-s".into(), oid.clone().into()],
            cancel.clone(),
        )?;
        let size: u64 = std::str::from_utf8(&size)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .ok_or("Git reported an unreadable object size.")?;
        if size > cap {
            return Ok(BlobRead::TooLarge { bytes: size });
        }
        let bytes = self.run(
            root,
            vec!["cat-file".into(), "blob".into(), oid.into()],
            cancel,
        )?;
        Ok(BlobRead::Bytes(bytes))
    }
    /// The blob of a file whose content is the same on both sides, at its base path in the
    /// commit the base side came from.
    fn unchanged_blob(
        &self,
        repo: &LocalRepository,
        file: &FileChange,
        cancel: Cancellation,
    ) -> Result<String> {
        let base = object_id(repo.base.as_deref().ok_or(NO_OBJECT)?.as_bytes())?;
        let mut spec = OsString::from(format!("{base}:"));
        spec.push(os_path(side_path(file, Side::Left))?);
        object_id(&self.run(
            &repo.root,
            vec![
                "rev-parse".into(),
                "--verify".into(),
                "--end-of-options".into(),
                spec,
            ],
            cancel,
        )?)
    }
    fn untracked(
        &self,
        root: &Path,
        patch: &PatchReport,
        cancel: Cancellation,
    ) -> Result<Vec<FileChange>> {
        let mut files = Vec::new();
        let names = self.run(
            root,
            vec![
                "ls-files".into(),
                "--others".into(),
                "--exclude-standard".into(),
                "-z".into(),
            ],
            cancel,
        )?;
        let paths: Vec<_> = names.split(|b| *b == 0).filter(|p| !p.is_empty()).collect();
        if paths.len() > 200 {
            return Err(
                "over 200 files are untracked; use staged mode or narrow the set first".into(),
            );
        }
        let mut total_bytes = 0usize;
        let mut total_rows = patch
            .files
            .iter()
            .flat_map(|f| &f.hunks)
            .map(|h| h.rows.len())
            .sum::<usize>();
        for raw in paths {
            let path = RepoPath::new(raw.to_vec())?;
            #[cfg(unix)]
            let os = {
                use std::os::unix::ffi::OsStringExt;
                OsString::from_vec(raw.to_vec())
            };
            #[cfg(not(unix))]
            let os = OsString::from(path.utf8()?);
            let full = root.join(os);
            let meta = full.symlink_metadata()?;
            if !meta.file_type().is_file() {
                return Err(format!(
                    "untracked item {} is not a regular file; stage or exclude it before snapshotting",
                    path.display()
                )
                .into());
            }
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW);
            }
            let file = options.open(&full)?;
            let mut bytes = vec![];
            file.take(32 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > 32 * 1024 * 1024 {
                return Err("an untracked file exceeds 32 MiB; it was kept out explicitly".into());
            }
            total_bytes = total_bytes
                .checked_add(bytes.len())
                .ok_or("untracked byte count overflow")?;
            if total_bytes > 32 * 1024 * 1024 {
                return Err("all untracked content is over the 32 MiB cap".into());
            }
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 != 0 {
                    "100755"
                } else {
                    "100644"
                }
            };
            #[cfg(not(unix))]
            let mode = "100644";
            let doc = if bytes.contains(&0) {
                None
            } else {
                match SourceDocument::from_utf8(bytes.clone()) {
                    Ok(d) => Some(d),
                    Err(SourceError::InvalidUtf8) => None,
                    Err(e) => return Err(e.to_string().into()),
                }
            };
            let mut f = FileChange {
                id: FileId(digest(&[b"file-v1", b"", path.bytes()])),
                old_path: None,
                new_path: Some(path),
                kind: ChangeKind::Added,
                content: if doc.is_some() {
                    ContentKind::Text
                } else {
                    ContentKind::Binary
                },
                old_mode: None,
                new_mode: Some(mode.into()),
                old_oid: None,
                new_oid: None,
                hunks: vec![],
                metadata: vec!["untracked file; the worktree was left unchanged".into()],
                image_proof: None,
            };
            if let Some(d) = doc {
                total_rows += d.lines().len();
                if total_rows > 500_000 {
                    return Err("the local patch total is above 500,000 rows".into());
                }
                if d.lines().iter().any(|l| l.content.len() > 1024 * 1024) {
                    return Err("an untracked source line is over 1 MiB".into());
                }
                if !d.lines().is_empty() {
                    let mut rows = RowBuilder::default();
                    for (i, l) in d.lines().iter().enumerate() {
                        let n = i as u32 + 1;
                        rows.push(
                            None,
                            Some(n),
                            d.line_text(n).unwrap_or_default(),
                            l.ending,
                            RowKind::Added,
                        );
                    }
                    f.hunks.push(Hunk {
                        old_start: 0,
                        old_count: 0,
                        new_start: 1,
                        new_count: d.lines().len() as u32,
                        section: String::new(),
                        rows: rows.finish(),
                    });
                }
            } else {
                // Binary rows are absent, so retain a digest for capture and snapshot identity.
                f.metadata.push(format!(
                    "{UNTRACKED_DIGEST}{}",
                    digest(&[b"untracked-binary-v1", &bytes])
                ));
            }
            files.push(f);
        }
        Ok(files)
    }
}
/// Reads `git log -z --name-status` in the format `commits` asks for, newest commit first.
fn parse_log(raw: &[u8]) -> Result<Vec<CommitInfo>> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let path = |bytes: Option<&[u8]>| -> Result<String> {
        Ok(RepoPath::new(
            bytes
                .ok_or("Git ended a commit's file list early")?
                .to_vec(),
        )?
        .display())
    };
    let mut tokens = raw.split(|b| *b == 0);
    let mut commits: Vec<CommitInfo> = vec![];
    while let Some(token) = tokens.next() {
        // Git puts a line break between a commit's header and its file list.
        let token = token.strip_prefix(b"\n").unwrap_or(token);
        if token.is_empty() {
            continue;
        }
        if let Some(sha) = token.strip_prefix(b"\x1e") {
            let sha = object_id(sha)?;
            let mut field = || tokens.next().ok_or("Git ended a commit's header early");
            let mut parents = field()?.split(|b| *b == b' ').filter(|p| !p.is_empty());
            let parent = parents.next().map(object_id).transpose()?;
            let other_parents = parents.map(object_id).collect::<Result<_>>()?;
            let subject = text(field()?);
            let trailers = field()?
                .split(|b| *b == 0x1f)
                .filter_map(|pair| {
                    let at = pair.iter().position(|b| *b == 0x1d)?;
                    let key = agent_trailer(&text(&pair[..at]))?;
                    let value = text(&pair[at + 1..]).trim().to_owned();
                    (!value.is_empty()).then(|| Trailer {
                        key: key.into(),
                        value,
                    })
                })
                .collect();
            commits.push(CommitInfo {
                sha,
                parent,
                other_parents,
                subject,
                trailers,
                files: vec![],
            });
            continue;
        }
        let commit = commits
            .last_mut()
            .ok_or("Git listed a file before its commit")?;
        // Renames and copies name the source first, then the destination.
        let previous = if matches!(token.first(), Some(b'R' | b'C')) {
            Some(path(tokens.next())?)
        } else {
            None
        };
        let path = path(tokens.next())?;
        // The patch represents a type change as two changes with distinct file IDs.
        if token == b"T" {
            commit.files.push(CommitFile {
                path: path.clone(),
                previous: None,
                added: false,
                deleted: true,
            });
        }
        commit.files.push(CommitFile {
            path,
            previous,
            added: matches!(token, b"A" | b"T"),
            deleted: token == b"D",
        });
    }
    Ok(commits)
}
/// The head side of a working-tree review, taken only when the bytes on disk hash to the object
/// ID Git recorded at capture. The hash is of the bytes read, so the check and the text agree.
fn read_worktree(root: &Path, path: &RepoPath, oid: &str) -> Result<FileRead> {
    let full = root.join(os_path(path)?);
    // A file deleted, replaced or made unreadable since capture no longer holds the captured
    // version, whatever stopped the read.
    let Ok((bytes, size)) = read_regular(&full, MAX_FILE_BYTES as u64) else {
        return Ok(FileRead::Unavailable(DISK_CHANGED.into()));
    };
    if size > MAX_FILE_BYTES as u64 || bytes.len() > MAX_FILE_BYTES {
        return Ok(FileRead::TooLarge);
    }
    if blob_id(&bytes, oid.len()) != oid {
        return Ok(FileRead::Unavailable(DISK_CHANGED.into()));
    }
    Ok(FileRead::from_bytes(bytes))
}
/// [`read_worktree`] for raw bytes, with the size of a file over `cap` reported unread.
fn worktree_blob(root: &Path, path: &RepoPath, oid: &str, cap: u64) -> Result<BlobRead> {
    checked_blob(root, path, cap, |bytes| blob_id(bytes, oid.len()) == oid)
}
/// An untracked file's bytes, taken only when they still hash to the digest recorded at capture.
fn untracked_blob(
    root: &Path,
    path: &RepoPath,
    digest_at_capture: &str,
    cap: u64,
) -> Result<BlobRead> {
    checked_blob(root, path, cap, |bytes| {
        digest(&[b"untracked-binary-v1", bytes]) == digest_at_capture
    })
}
fn checked_blob(
    root: &Path,
    path: &RepoPath,
    cap: u64,
    unchanged: impl FnOnce(&[u8]) -> bool,
) -> Result<BlobRead> {
    let full = root.join(os_path(path)?);
    let Ok((bytes, size)) = read_regular(&full, cap) else {
        return Ok(BlobRead::Unavailable(DISK_CHANGED.into()));
    };
    if size > cap || bytes.len() as u64 > cap {
        return Ok(BlobRead::TooLarge { bytes: size });
    }
    if !unchanged(&bytes) {
        return Ok(BlobRead::Unavailable(DISK_CHANGED.into()));
    }
    Ok(BlobRead::Bytes(bytes))
}
/// The regular file at `full` and its size, with no bytes read when the size is over `limit`.
/// A file that grows past `limit` after it was measured is read only up to one byte past it. A
/// symlink is not followed, and a FIFO put in the file's place does not block the open.
fn read_regular(full: &Path, limit: u64) -> std::io::Result<(Vec<u8>, u64)> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(full)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let size = file.metadata()?.len();
    let mut bytes = vec![];
    if size <= limit {
        file.take(limit + 1).read_to_end(&mut bytes)?;
    }
    Ok((bytes, size))
}
fn os_path(path: &RepoPath) -> Result<OsString> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Ok(std::ffi::OsStr::from_bytes(path.bytes()).to_os_string())
    }
    #[cfg(not(unix))]
    Ok(path.utf8()?.into())
}
/// Git's object ID for a blob holding `bytes`, in the hash its `len`-digit IDs use.
pub(crate) fn blob_id(bytes: &[u8], len: usize) -> String {
    let header = format!("blob {}\0", bytes.len());
    let hash: Vec<u8> = if len == 64 {
        use sha2::Digest as _;
        let mut h = sha2::Sha256::new();
        h.update(header.as_bytes());
        h.update(bytes);
        h.finalize().to_vec()
    } else {
        use sha1::Digest as _;
        let mut h = sha1::Sha1::new();
        h.update(header.as_bytes());
        h.update(bytes);
        h.finalize().to_vec()
    };
    hash.iter().map(|b| format!("{b:02x}")).collect()
}
fn object_id(bytes: &[u8]) -> Result<String> {
    let value = std::str::from_utf8(bytes)
        .map_err(|_| "Git object ID was not ASCII")?
        .trim();
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Git returned an object ID with an invalid form".into());
    }
    Ok(value.to_ascii_lowercase())
}
