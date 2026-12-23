use diffz_adapters::{
    local_git::{LocalGit, LocalMode},
    process::resolve_program,
    service::Services,
    store::Store,
};
use diffz_core::patch::ChangeKind::{Added, Deleted, Modified, Renamed};
use diffz_core::{
    commits::{COMMIT_LIMIT, CommitFile, EMPTY_TREE_SHA1, group_by_commit_at_base},
    patch::{ChangeKind, ContentKind, RowKind},
    provider::{Cancellation, OpenRequest, WorkbenchServices},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};
#[cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;
fn git(p: &std::path::Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(p)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(o.status.success(), "{:?}", o.stderr);
}
#[test]
fn local_diff_does_not_check_out_or_modify_files() {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-b", "main"]);
    git(d.path(), &["config", "user.email", "test@example.invalid"]);
    git(d.path(), &["config", "user.name", "Test"]);
    git(d.path(), &["config", "commit.gpgsign", "false"]);
    std::fs::write(d.path().join("doc.md"), "old\n").unwrap();
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-m", "base"]);
    git(d.path(), &["checkout", "-b", "change"]);
    std::fs::write(d.path().join("doc.md"), "new paragraph\n").unwrap();
    git(d.path(), &["commit", "-am", "change"]);
    let g = LocalGit::new(resolve_program("git").unwrap());
    let s = g
        .snapshot(
            d.path(),
            LocalMode::Compare {
                base: "main".into(),
                head: "HEAD".into(),
            },
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(s.patch.files.len(), 1);
    assert_eq!(
        std::fs::read(d.path().join("doc.md")).unwrap(),
        b"new paragraph\n"
    );
}
#[test]
fn unborn_staged_repository() {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-b", "main"]);
    std::fs::write(d.path().join("new.md"), "new\n").unwrap();
    git(d.path(), &["add", "."]);
    let g = LocalGit::new(resolve_program("git").unwrap());
    let s = g
        .snapshot(d.path(), LocalMode::Staged, Cancellation::default())
        .unwrap();
    assert_eq!(s.patch.files.len(), 1);
}

fn repository_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn collect(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                collect(root, &path, files);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read(path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    collect(root, root, &mut files);
    files
}

#[test]
fn entire_remotes_review_all_local_modes_without_touching_repository_state() {
    for forge in ["et", "gh"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        git(root, &["init", "-b", "main"]);
        git(root, &["config", "user.email", "test@example.invalid"]);
        git(root, &["config", "user.name", "Test"]);
        git(root, &["config", "commit.gpgsign", "false"]);
        git(root, &["config", "protocol.entire.allow", "never"]);
        git(
            root,
            &[
                "remote",
                "add",
                "origin",
                &format!("entire://aws-eu-central-1.entire.io/{forge}/example/repo"),
            ],
        );
        std::fs::write(root.join("doc.md"), "base\n").unwrap();
        git(root, &["add", "doc.md"]);
        git(root, &["commit", "-m", "base"]);
        git(root, &["checkout", "-b", "entire/native/change"]);
        std::fs::write(root.join("doc.md"), "committed\n").unwrap();
        git(root, &["commit", "-am", "change"]);
        std::fs::write(root.join("doc.md"), "staged\n").unwrap();
        git(root, &["add", "doc.md"]);
        std::fs::write(root.join("doc.md"), "unstaged\n").unwrap();
        std::fs::write(root.join("new.txt"), "untracked\n").unwrap();

        // The custom transport is explicitly disabled: local review must work even without
        // Entire installed or signed in, and must not fetch an Entire-only branch.
        let before = repository_files(root);
        let reader = LocalGit::new(resolve_program("git").unwrap());
        for (mode, expected) in [
            (
                LocalMode::Compare {
                    base: "main".into(),
                    head: "HEAD".into(),
                },
                "committed",
            ),
            (LocalMode::Staged, "staged"),
            (LocalMode::WorkingTree, "unstaged"),
            (LocalMode::Changes, "unstaged"),
        ] {
            let snapshot = reader
                .snapshot(root, mode, Cancellation::default())
                .unwrap();
            assert!(snapshot.remote.is_none());
            let file = snapshot
                .patch
                .files
                .iter()
                .find(|file| file.display_path() == "doc.md")
                .unwrap();
            assert!(
                file.hunks
                    .iter()
                    .flat_map(|h| h.rows.iter())
                    .any(|row| { row.kind == RowKind::Added && row.text() == expected })
            );
            assert_eq!(repository_files(root), before, "{forge}: {expected}");
        }
    }
}

fn assert_blank_context_survives_config(
    mode: LocalMode,
    program: PathBuf,
    enable_suppression: impl FnOnce(&Path),
) {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-b", "main"]);
    git(d.path(), &["config", "user.email", "test@example.invalid"]);
    git(d.path(), &["config", "user.name", "Test"]);
    git(d.path(), &["config", "commit.gpgsign", "false"]);
    std::fs::write(d.path().join("doc.md"), "before\n\nold\n\nafter\n").unwrap();
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-m", "base"]);
    std::fs::write(d.path().join("doc.md"), "before\n\nnew\n\nafter\n").unwrap();
    match &mode {
        LocalMode::Compare { .. } => git(d.path(), &["commit", "-am", "change"]),
        LocalMode::Staged => git(d.path(), &["add", "."]),
        LocalMode::WorkingTree | LocalMode::Changes => {}
    }

    let g = LocalGit::new(program);
    git(d.path(), &["config", "diff.suppressBlankEmpty", "false"]);
    let control = g
        .snapshot(d.path(), mode.clone(), Cancellation::default())
        .unwrap();
    assert_eq!(control.patch.files.len(), 1);
    assert_eq!(control.patch.files[0].hunks.len(), 1);
    let blank_context: Vec<_> = control.patch.files[0].hunks[0]
        .rows
        .iter()
        .filter(|row| row.kind == RowKind::Context && row.text().is_empty())
        .map(|row| (row.old_line(), row.new_line()))
        .collect();
    assert_eq!(blank_context, [(Some(2), Some(2)), (Some(4), Some(4))]);

    enable_suppression(d.path());
    // Include config, index, HEAD, refs, object files, and worktree contents.
    let before = repository_files(d.path());
    let snapshot = g.snapshot(d.path(), mode, Cancellation::default());
    assert_eq!(repository_files(d.path()), before);
    assert_eq!(
        serde_json::to_vec(&snapshot.unwrap().patch).unwrap(),
        serde_json::to_vec(&control.patch).unwrap(),
    );
}

fn assert_blank_context_with_repo_config(mode: LocalMode) {
    assert_blank_context_survives_config(mode, resolve_program("git").unwrap(), |repo| {
        git(repo, &["config", "diff.suppressBlankEmpty", "true"]);
    });
}

#[test]
fn compare_preserves_blank_context_with_suppression_enabled() {
    assert_blank_context_with_repo_config(LocalMode::Compare {
        base: "HEAD~1".into(),
        head: "HEAD".into(),
    });
}

#[test]
fn staged_preserves_blank_context_with_suppression_enabled() {
    assert_blank_context_with_repo_config(LocalMode::Staged);
}

#[test]
fn worktree_preserves_blank_context_with_suppression_enabled() {
    assert_blank_context_with_repo_config(LocalMode::WorkingTree);
}

#[test]
#[cfg(unix)]
fn global_config_preserves_blank_context_with_suppression_enabled() {
    let bin = tempfile::tempdir().unwrap();
    let config = bin.path().join("gitconfig");
    std::fs::write(&config, "[diff]\n\tsuppressBlankEmpty = true\n").unwrap();
    let program = bin.path().join("git");
    let quote = |path: &Path| format!("'{}'", path.to_str().unwrap().replace('\'', "'\\''"));
    fake_cli::write_executable(
        &program,
        &format!(
            "#!/bin/sh\nexport GIT_CONFIG_NOSYSTEM=1\nexport GIT_CONFIG_GLOBAL={}\nexec {} \"$@\"\n",
            quote(&config),
            quote(&resolve_program("git").unwrap()),
        ),
    );
    // Only the wrapper's children inherit this config; parallel tests are unaffected.
    for mode in [
        LocalMode::Compare {
            base: "HEAD~1".into(),
            head: "HEAD".into(),
        },
        LocalMode::Staged,
        LocalMode::WorkingTree,
    ] {
        assert_blank_context_survives_config(mode, program.clone(), |repo| {
            git(repo, &["config", "--unset", "diff.suppressBlankEmpty"]);
        });
    }
    assert_eq!(
        std::fs::read_to_string(config).unwrap(),
        "[diff]\n\tsuppressBlankEmpty = true\n",
    );
}

#[test]
#[cfg(unix)]
fn symlinked_git_that_points_into_the_repository_is_rejected() {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-b", "main"]);
    let inner = repo.path().join("git");
    fake_cli::write_executable(&inner, "#!/bin/sh\nexec git \"$@\"\n");
    let bin = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&inner, bin.path().join("git")).unwrap();
    let err = LocalGit::new(bin.path().canonicalize().unwrap().join("git"))
        .snapshot(repo.path(), LocalMode::Staged, Cancellation::default())
        .err()
        .unwrap();
    assert!(
        err.to_string()
            .contains("cannot live inside the repository")
    );
}

fn head_oid(repo: &Path) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap().trim().into()
}

fn assert_submodule_format_survives_config(
    mode: LocalMode,
    program: PathBuf,
    enable_format: impl FnOnce(&Path),
) {
    let d = tempfile::tempdir().unwrap();
    let submodule = d.path().join("a-submodule");
    std::fs::create_dir(&submodule).unwrap();
    for root in [d.path(), submodule.as_path()] {
        git(root, &["init", "-b", "main"]);
        git(root, &["config", "user.email", "test@example.invalid"]);
        git(root, &["config", "user.name", "Test"]);
        git(root, &["config", "commit.gpgsign", "false"]);
    }
    std::fs::write(submodule.join("data.txt"), "old\n").unwrap();
    git(&submodule, &["add", "data.txt"]);
    git(&submodule, &["commit", "-m", "submodule base"]);
    let old_oid = head_oid(&submodule);
    std::fs::write(d.path().join("z.txt"), "old\n").unwrap();
    git(d.path(), &["add", "z.txt"]);
    git(
        d.path(),
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{old_oid},a-submodule"),
        ],
    );
    git(d.path(), &["commit", "-m", "base"]);

    std::fs::write(submodule.join("data.txt"), "new\n").unwrap();
    git(&submodule, &["commit", "-am", "submodule change"]);
    let new_oid = head_oid(&submodule);
    std::fs::write(d.path().join("z.txt"), "new\n").unwrap();
    match &mode {
        LocalMode::Compare { .. } => {
            git(d.path(), &["add", "a-submodule", "z.txt"]);
            git(d.path(), &["commit", "-m", "change"]);
        }
        LocalMode::Staged => git(d.path(), &["add", "a-submodule", "z.txt"]),
        LocalMode::WorkingTree | LocalMode::Changes => {}
    }

    let g = LocalGit::new(program);
    git(d.path(), &["config", "diff.submodule", "short"]);
    let control = g
        .snapshot(d.path(), mode.clone(), Cancellation::default())
        .unwrap();
    assert_eq!(control.patch.files.len(), 2);
    let gitlink = control
        .patch
        .files
        .iter()
        .find(|file| file.path().bytes() == b"a-submodule")
        .unwrap();
    assert_eq!(gitlink.content, ContentKind::Submodule);
    assert_eq!(gitlink.old_mode.as_deref(), Some("160000"));
    assert_eq!(gitlink.new_mode.as_deref(), Some("160000"));
    assert_eq!(gitlink.old_oid.as_deref(), Some(old_oid.as_str()));
    assert_eq!(gitlink.new_oid.as_deref(), Some(new_oid.as_str()));
    assert!(
        control
            .patch
            .files
            .iter()
            .any(|file| file.path().bytes() == b"z.txt")
    );

    enable_format(d.path());
    // Include the submodule and superproject config, index, refs, objects, and worktree.
    let before = repository_files(d.path());
    let snapshot = g.snapshot(d.path(), mode, Cancellation::default());
    assert_eq!(repository_files(d.path()), before);
    assert_eq!(
        serde_json::to_vec(&snapshot.unwrap().patch).unwrap(),
        serde_json::to_vec(&control.patch).unwrap(),
    );
}

#[test]
fn configured_submodule_formats_preserve_gitlink_changes() {
    for format in ["log", "diff"] {
        for mode in [
            LocalMode::Compare {
                base: "HEAD~1".into(),
                head: "HEAD".into(),
            },
            LocalMode::Staged,
            LocalMode::WorkingTree,
        ] {
            assert_submodule_format_survives_config(
                mode,
                resolve_program("git").unwrap(),
                |repo| git(repo, &["config", "diff.submodule", format]),
            );
        }
    }
}

#[test]
#[cfg(unix)]
fn global_submodule_formats_preserve_gitlink_changes() {
    for format in ["log", "diff"] {
        let bin = tempfile::tempdir().unwrap();
        let config = bin.path().join("gitconfig");
        let settings = format!("[diff]\n\tsubmodule = {format}\n");
        std::fs::write(&config, &settings).unwrap();
        let program = bin.path().join("git");
        let quote = |path: &Path| format!("'{}'", path.to_str().unwrap().replace('\'', "'\\''"));
        fake_cli::write_executable(
            &program,
            &format!(
                "#!/bin/sh\nexport GIT_CONFIG_NOSYSTEM=1\nexport GIT_CONFIG_GLOBAL={}\nexec {} \"$@\"\n",
                quote(&config),
                quote(&resolve_program("git").unwrap()),
            ),
        );
        for mode in [
            LocalMode::Compare {
                base: "HEAD~1".into(),
                head: "HEAD".into(),
            },
            LocalMode::Staged,
            LocalMode::WorkingTree,
        ] {
            assert_submodule_format_survives_config(mode, program.clone(), |repo| {
                git(repo, &["config", "--unset", "diff.submodule"]);
            });
        }
        assert_eq!(std::fs::read_to_string(config).unwrap(), settings);
    }
}

fn repository() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-b", "main"]);
    git(d.path(), &["config", "user.email", "test@example.invalid"]);
    git(d.path(), &["config", "user.name", "Test"]);
    git(d.path(), &["config", "commit.gpgsign", "false"]);
    d
}

fn commit_file(root: &Path, path: &str, text: &str, message: &[&str]) {
    std::fs::write(root.join(path), text).unwrap();
    git(root, &["add", path]);
    let mut args = vec!["commit"];
    for paragraph in message {
        args.extend(["-m", paragraph]);
    }
    git(root, &args);
}

fn compare(root: &Path, base: &str, head: &str) -> diffz_core::domain::Snapshot {
    LocalGit::new(resolve_program("git").unwrap())
        .snapshot(
            root,
            LocalMode::Compare {
                base: base.into(),
                head: head.into(),
            },
            Cancellation::default(),
        )
        .unwrap()
}

#[test]
fn commits_show_chips_only_for_recognized_agent_trailers() {
    let d = repository();
    let root = d.path();
    commit_file(root, "base.txt", "base\n", &["base"]);
    git(root, &["checkout", "-b", "change"]);
    // Checkpoint IDs have had more than one shape, so the value is kept as written.
    commit_file(
        root,
        "entire.txt",
        "one\n",
        &[
            "Entire work",
            "Body text.",
            "Entire-Checkpoint: 2026-12/a1b2:c3",
        ],
    );
    commit_file(
        root,
        "amp.txt",
        "two\n",
        &["Amp work", "amp-thread-id: T-0f9e"],
    );
    commit_file(
        root,
        "unknown.txt",
        "three\n",
        &[
            "Unknown trailer",
            "Reviewed-by: Someone <someone@example.invalid>",
        ],
    );
    commit_file(root, "plain.txt", "four\n", &["No trailer"]);

    let s = compare(root, "main", "HEAD");
    let list = s.overview.commits.as_ref().unwrap();
    assert!(!list.truncated);
    assert_eq!(list.root.as_deref(), root.canonicalize().unwrap().to_str());
    let seen: Vec<(&str, Vec<&str>)> = list
        .commits
        .iter()
        .map(|c| (c.subject.as_str(), c.chips()))
        .collect();
    assert_eq!(
        seen,
        [
            ("Entire work", vec!["Entire checkpoint"]),
            ("Amp work", vec!["Amp thread"]),
            ("Unknown trailer", vec![]),
            ("No trailer", vec![]),
        ]
    );
    let entire = &list.commits[0];
    assert_eq!(entire.trailers.len(), 1);
    assert_eq!(entire.trailers[0].key, "Entire-Checkpoint");
    assert_eq!(entire.trailers[0].value, "2026-12/a1b2:c3");
    assert_eq!(list.commits[1].trailers[0].key, "Amp-Thread-ID");
    assert!(list.commits[2].trailers.is_empty());
    assert_eq!(entire.files.len(), 1);
    assert_eq!(entire.files[0].path, "entire.txt");
    for (i, c) in list.commits.iter().enumerate() {
        assert_eq!(c.sha.len(), 40);
        let parent = if i == 0 {
            head_oid_of(root, "main")
        } else {
            list.commits[i - 1].sha.clone()
        };
        assert_eq!(c.parent.as_deref(), Some(parent.as_str()));
    }

    // Staged and working-tree reviews have no commit range.
    std::fs::write(root.join("plain.txt"), "staged\n").unwrap();
    git(root, &["add", "plain.txt"]);
    let reader = LocalGit::new(resolve_program("git").unwrap());
    for mode in [LocalMode::Staged, LocalMode::WorkingTree] {
        let s = reader
            .snapshot(root, mode, Cancellation::default())
            .unwrap();
        assert!(s.overview.commits.is_none());
    }
}

fn head_oid_of(repo: &Path, rev: &str) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", rev])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap().trim().into()
}

#[test]
fn one_commit_opens_against_its_first_parent_or_the_empty_tree() {
    let d = repository();
    let root = d.path();
    commit_file(root, "first.txt", "first\n", &["root"]);
    commit_file(root, "second.txt", "second\n", &["second"]);
    let whole = compare(root, EMPTY_TREE_SHA1, "HEAD");
    let commits = &whole.overview.commits.as_ref().unwrap().commits;
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].parent, None);
    assert_eq!(commits[0].base(), Some(EMPTY_TREE_SHA1));

    let first = compare(root, commits[0].base().unwrap(), &commits[0].sha);
    assert_eq!(first.patch.files.len(), 1);
    assert_eq!(first.patch.files[0].display_path(), "first.txt");
    assert_eq!(first.patch.files[0].kind, ChangeKind::Added);
    assert_eq!(
        first.overview.commits.as_ref().unwrap().commits,
        [commits[0].clone()]
    );

    let second = compare(root, commits[1].base().unwrap(), &commits[1].sha);
    assert_eq!(second.patch.files.len(), 1);
    assert_eq!(second.patch.files[0].display_path(), "second.txt");
    // A commit opened alone is the same review as the compare from its parent.
    assert_eq!(second.id, compare(root, "HEAD~1", "HEAD").id);
}

#[test]
fn ranges_over_the_limit_list_the_newest_commits() {
    let d = repository();
    let root = d.path();
    let mut stream = String::new();
    for n in 1..=COMMIT_LIMIT + 2 {
        let message = format!("c{n}");
        stream.push_str(&format!(
            "commit refs/heads/main\ncommitter Test <test@example.invalid> {n} +0000\ndata {}\n{message}\n",
            message.len()
        ));
    }
    fast_import(root, &stream);

    let s = compare(root, "main~501", "main");
    let list = s.overview.commits.as_ref().unwrap();
    assert!(list.truncated);
    assert_eq!(list.commits.len(), COMMIT_LIMIT);
    assert_eq!(list.commits.first().unwrap().subject, "c3");
    assert_eq!(list.commits.last().unwrap().subject, "c502");

    let s = compare(root, "main~500", "main");
    let list = s.overview.commits.as_ref().unwrap();
    assert!(!list.truncated);
    assert_eq!(list.commits.len(), COMMIT_LIMIT);
}

fn fast_import(root: &Path, stream: &str) {
    let mut import = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["fast-import", "--quiet"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    import
        .stdin
        .take()
        .unwrap()
        .write_all(stream.as_bytes())
        .unwrap();
    assert!(import.wait().unwrap().success());
}

#[test]
fn renamed_file_is_listed_under_the_commit_that_renamed_it() {
    let d = repository();
    let root = d.path();
    commit_file(root, "base.txt", "base\n", &["base"]);
    let text = "a file long enough\nfor Git to\nfind its rename\n";
    commit_file(root, "old.txt", text, &["add"]);
    git(root, &["mv", "old.txt", "new.txt"]);
    git(root, &["commit", "-m", "rename"]);
    let s = compare(root, "HEAD~2", "HEAD");
    let commits = &s.overview.commits.as_ref().unwrap().commits;
    assert_eq!(
        commits[1].files,
        [CommitFile {
            path: "new.txt".into(),
            previous: Some("old.txt".into()),
            added: false,
            deleted: false,
        }]
    );
    assert!(commits[0].files[0].added);
    assert_eq!(s.patch.files.len(), 1);
    assert_groups(
        &s,
        &[
            ("add", &[("new.txt", Added)]),
            ("rename", &[("new.txt", Added)]),
        ],
    );
}

#[test]
fn reused_paths_do_not_inherit_deleted_files_commits() {
    let d = repository();
    let root = d.path();
    commit_file(root, "green.txt", "green guide\n", &["base"]);
    git(root, &["tag", "base"]);
    commit_file(root, "first.txt", "draft one\n", &["first draft"]);
    commit_file(root, "second.txt", "draft two\n", &["second draft"]);
    git(root, &["tag", "drafts"]);
    git(root, &["mv", "first.txt", "blue.txt"]);
    git(root, &["mv", "second.txt", "red.txt"]);
    git(root, &["commit", "-m", "move drafts"]);
    git(root, &["rm", "blue.txt", "red.txt"]);
    git(root, &["commit", "-m", "drop drafts"]);
    commit_file(root, "blue.txt", "sea\n", &["new blue"]);
    commit_file(root, "green.txt", "green guide\nwoods\n", &["edit green"]);
    git(root, &["mv", "green.txt", "red.txt"]);
    git(root, &["commit", "-m", "new red"]);
    commit_file(root, "red.txt", "green guide\nwoods\noak\n", &["edit red"]);

    let blue = ("blue.txt", Added);
    let red = ("red.txt", Renamed);
    let drafts = [("first.txt", Deleted), ("second.txt", Deleted)];
    assert_with_empty_merge(
        root,
        "base",
        &[
            ("new blue", &[blue]),
            ("edit green", &[red]),
            ("new red", &[red]),
            ("edit red", &[red]),
        ],
    );
    // Starting after both additions makes the original names deletions in the range patch.
    assert_with_empty_merge(
        root,
        "drafts",
        &[
            ("move drafts", &drafts),
            ("drop drafts", &drafts),
            ("new blue", &[blue]),
            ("edit green", &[red]),
            ("new red", &[red]),
            ("edit red", &[red]),
        ],
    );
}

fn commit_tree(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .arg("commit-tree")
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    String::from_utf8(output.stdout).unwrap().trim().into()
}

type ExpectedGroup<'a> = (&'a str, &'a [(&'a str, ChangeKind)]);

fn assert_with_empty_merge(root: &Path, base: &str, expected: &[ExpectedGroup<'_>]) {
    let linear = compare(root, base, "HEAD");
    assert_groups(&linear, expected);
    let side = commit_tree(
        root,
        &[&format!("{base}^{{tree}}"), "-p", base, "-m", "empty"],
    );
    let join = commit_tree(
        root,
        &["HEAD^{tree}", "-p", "HEAD", "-p", &side, "-m", "join"],
    );
    let merged = compare(root, base, &join);
    // Git can list the empty sibling anywhere among the other commits.
    let commits = &merged.overview.commits.as_ref().unwrap().commits;
    let original = &linear.overview.commits.as_ref().unwrap().commits;
    assert_eq!(commits.len(), original.len() + 2);
    assert!(commits.last().unwrap().files.is_empty());
    assert_eq!(commits.last().unwrap().other_parents, [side]);
    assert_groups(&merged, expected);
}

fn assert_groups(s: &diffz_core::domain::Snapshot, expected: &[ExpectedGroup<'_>]) {
    let commits = &s.overview.commits.as_ref().unwrap().commits;
    let files: Vec<_> = s
        .patch
        .files
        .iter()
        .map(|f| (f.id.clone(), f.display_path(), f.kind))
        .collect();
    let groups =
        group_by_commit_at_base(commits, &files, s.local.as_ref().unwrap().base.as_deref());
    assert_eq!(groups.len(), expected.len(), "{groups:?}");
    for ((index, rows), (subject, changes)) in groups.iter().zip(expected) {
        assert_eq!(commits[index.unwrap()].subject, *subject);
        assert_eq!(rows.len(), changes.len(), "{subject}");
        for ((id, path), (name, kind)) in rows.iter().zip(*changes) {
            let file = s.file(id).unwrap();
            assert_eq!((path.as_str(), file.kind), (*name, *kind), "{subject}");
            assert_eq!(file.display_path(), *name);
        }
    }
}

#[cfg(unix)]
#[test]
fn symlink_and_deleted_file_at_the_same_path_have_separate_groups() {
    let d = repository();
    let root = d.path();
    commit_file(root, "notes", "original\n", &["base"]);
    commit_file(root, "notes", "edited\n", &["edit"]);
    git(root, &["rm", "notes"]);
    git(root, &["commit", "-m", "remove"]);
    std::os::unix::fs::symlink("new-target", root.join("notes")).unwrap();
    git(root, &["add", "notes"]);
    git(root, &["commit", "-m", "link"]);
    let s = compare(root, "HEAD~3", "HEAD");
    assert_eq!(s.patch.files.len(), 2);
    assert_ne!(s.patch.files[0].id, s.patch.files[1].id);
    let original = ("notes", Deleted);
    let link = ("notes", Added);
    assert_groups(
        &s,
        &[
            ("edit", &[original]),
            ("remove", &[original]),
            ("link", &[link]),
        ],
    );
    // The same tree reached in one step gives a T in the log, but two patch IDs.
    let direct = commit_tree(root, &["HEAD^{tree}", "-p", "HEAD~2", "-m", "replace"]);
    assert_groups(
        &compare(root, "HEAD~3", &direct),
        &[("edit", &[original]), ("replace", &[original, link])],
    );
}

#[test]
fn chained_and_simultaneous_moves_keep_their_own_edits() {
    let d = repository();
    let root = d.path();
    commit_file(root, "old", "one long original paragraph\n", &["start"]);
    commit_file(root, "early", "two\n", &["base"]);
    git(root, &["tag", "base"]);
    std::fs::write(root.join("old"), "one long original paragraph\nthree\n").unwrap();
    std::fs::write(root.join("early"), "two\nfour\n").unwrap();
    git(root, &["commit", "-am", "edit both"]);
    git(root, &["mv", "old", "new"]);
    git(root, &["mv", "early", "mid"]);
    git(root, &["commit", "-m", "move both"]);
    commit_file(root, "early", "replacement\n", &["reuse"]);
    commit_file(root, "mid", "two\nfour\nfive\n", &["edit mid"]);
    git(root, &["mv", "mid", "late"]);
    git(root, &["commit", "-m", "move again"]);
    std::fs::write(
        root.join("new"),
        "one long original paragraph\nthree\nsix\n",
    )
    .unwrap();
    std::fs::write(root.join("late"), "two\nfour\nfive\nseven\n").unwrap();
    git(root, &["commit", "-am", "edit both again"]);
    let late = ("late", Added);
    let both = [late, ("new", Renamed)];
    assert_with_empty_merge(
        root,
        "base",
        &[
            ("edit both", &both),
            ("move both", &both),
            ("reuse", &[("early", Modified)]),
            ("edit mid", &[late]),
            ("move again", &[late]),
            ("edit both again", &both),
        ],
    );
}

#[test]
fn net_deletion_ignores_a_temporary_replacement() {
    let d = repository();
    let root = d.path();
    commit_file(root, "notes", "original\n", &["base"]);
    commit_file(root, "notes", "edited\n", &["edit"]);
    git(root, &["rm", "notes"]);
    git(root, &["commit", "-m", "remove"]);
    commit_file(root, "notes", "temporary\n", &["reuse"]);
    git(root, &["rm", "notes"]);
    git(root, &["commit", "-m", "remove again"]);
    assert_with_empty_merge(
        root,
        "HEAD~4",
        &[
            ("edit", &[("notes", Deleted)]),
            ("remove", &[("notes", Deleted)]),
        ],
    );
}

#[test]
fn merge_keeps_the_surviving_side_files_not_their_predecessors() {
    let d = repository();
    let root = d.path();
    commit_file(root, "notes", "original\n", &["base"]);
    git(root, &["checkout", "-b", "side"]);
    commit_file(root, "notes", "edited\n", &["edit"]);
    git(root, &["rm", "notes"]);
    git(root, &["commit", "-m", "remove"]);
    commit_file(root, "notes", "replacement\n", &["replace"]);
    commit_file(root, "draft", "a new file\n", &["add"]);
    git(root, &["mv", "draft", "guide"]);
    git(root, &["commit", "-m", "rename"]);
    let head = commit_tree(
        root,
        &["side^{tree}", "-p", "main", "-p", "side", "-m", "join"],
    );
    // The merge summarizes the replacement as M and the new, renamed file as A.
    assert_groups(
        &compare(root, "main", &head),
        &[
            ("replace", &[("notes", Modified)]),
            ("add", &[("guide", Added)]),
            ("rename", &[("guide", Added)]),
            ("join", &[("guide", Added), ("notes", Modified)]),
        ],
    );
}

#[test]
fn merge_keeps_side_history_when_the_base_advances_past_the_fork() {
    let d = repository();
    let root = d.path();
    commit_file(root, "green.txt", "green guide\n", &["fork"]);
    git(root, &["tag", "fork"]);
    git(root, &["commit", "--allow-empty", "-m", "advance"]);
    git(root, &["checkout", "-b", "side", "fork"]);
    commit_file(root, "green.txt", "green guide\noak\n", &["edit green"]);
    git(root, &["mv", "green.txt", "red.txt"]);
    git(root, &["commit", "-m", "new red"]);
    commit_file(root, "red.txt", "green guide\noak\nash\n", &["edit red"]);

    // The advance leaves the tree unchanged, so each clean merge takes the side tree.
    let join = || {
        commit_tree(
            root,
            &["side^{tree}", "-p", "main", "-p", "side", "-m", "join"],
        )
    };
    let renamed = join();
    git(root, &["rm", "red.txt"]);
    git(root, &["commit", "-m", "remove red"]);
    let deleted = join();
    // Git sees R100 at the merge, but the branch proves this is a new file.
    commit_file(root, "red.txt", "green guide\n", &["replace"]);
    let replaced = join();
    for base in ["fork", "main"] {
        let red = [("red.txt", Renamed)];
        assert_groups(
            &compare(root, base, &renamed),
            &[
                ("edit green", &red),
                ("new red", &red),
                ("edit red", &red),
                ("join", &red),
            ],
        );
        let green = [("green.txt", Deleted)];
        assert_groups(
            &compare(root, base, &deleted),
            &[
                ("edit green", &green),
                ("new red", &green),
                ("edit red", &green),
                ("remove red", &green),
                ("join", &green),
            ],
        );
        assert_groups(
            &compare(root, base, &replaced),
            &[("replace", &red), ("join", &red)],
        );
    }
}

#[test]
fn deletions_after_a_base_merge_keep_both_commit_groups() {
    let d = repository();
    let root = d.path();
    git(root, &["config", "user.name", "Demo"]);
    git(root, &["config", "user.email", "demo@example.com"]);
    commit_file(root, "g", "Original guide\n", &["fork"]);
    let fork = head_oid(root);
    git(root, &["checkout", "-b", "feature"]);
    commit_file(root, "f1.txt", "Feature notes\n", &["feature work"]);
    let first = head_oid(root);
    git(root, &["checkout", "main"]);
    git(root, &["mv", "g", "h"]);
    commit_file(root, "n.txt", "New from main\n", &["advance main"]);
    let base = head_oid(root);
    git(root, &["checkout", "feature"]);
    git(root, &["merge", "--no-ff", "main", "-m", "merge main"]);
    git(root, &["rm", "h", "n.txt"]);
    git(root, &["commit", "-m", "remove both"]);

    let s = compare(root, "main", "feature");
    assert_eq!(s.local.as_ref().unwrap().base.as_ref(), Some(&base));
    let list = s.overview.commits.as_ref().unwrap();
    assert!(!list.truncated);
    let [work, merge, remove] = list.commits.as_slice() else {
        panic!("unexpected range: {list:?}");
    };
    assert_eq!(work.parent, Some(fork));
    assert_eq!(work.sha, first);
    assert_eq!(merge.parent, Some(first));
    assert_eq!(merge.other_parents, [base]);
    assert_eq!(remove.parent.as_ref(), Some(&merge.sha));
    assert_eq!(remove.sha, head_oid(root));
    assert_eq!(merge.files.len(), 2);
    assert_eq!(merge.files[0].previous.as_deref(), Some("g"));
    assert_eq!(merge.files[0].path, "h");
    assert_eq!(merge.files[1].path, "n.txt");
    assert!(merge.files[1].added);
    assert_eq!(remove.files.len(), 2);
    assert!(remove.files.iter().all(|f| f.deleted));
    assert_eq!(remove.files[0].path, "h");
    assert_eq!(remove.files[1].path, "n.txt");

    assert_eq!(s.patch.files.len(), 3);
    let deleted = [("h", Deleted), ("n.txt", Deleted)];
    assert_groups(
        &s,
        &[
            ("feature work", &[("f1.txt", Added)]),
            ("merge main", &deleted),
            ("remove both", &deleted),
        ],
    );
}

fn assert_deleted_groups(
    s: &diffz_core::domain::Snapshot,
    names: &[&str],
    expected: &[Option<&str>],
) {
    let commits = &s.overview.commits.as_ref().unwrap().commits;
    let files: Vec<_> = s
        .patch
        .files
        .iter()
        .filter(|f| f.kind == Deleted)
        .map(|f| (f.id.clone(), f.display_path(), f.kind))
        .collect();
    let rows: Vec<_> = files
        .iter()
        .map(|(id, path, _)| (id.clone(), path.clone()))
        .collect();
    assert_eq!(
        rows.iter().map(|(_, p)| p.as_str()).collect::<Vec<_>>(),
        names
    );
    let groups =
        group_by_commit_at_base(commits, &files, s.local.as_ref().unwrap().base.as_deref());
    let mut subjects = Vec::new();
    for (index, members) in groups {
        let subject = index.map(|i| commits[i].subject.as_str());
        assert_eq!(members, rows, "{subject:?}");
        subjects.push(subject);
    }
    // Git can list sibling imports in either order.
    subjects.sort_unstable();
    assert_eq!(subjects, expected);
}

#[test]
fn parallel_imports_of_the_same_base_keep_both_deletions() {
    let d = repository();
    let root = d.path();
    commit_file(root, "g", "guide\n", &["fork"]);
    git(root, &["tag", "fork"]);
    git(root, &["mv", "g", "h"]);
    commit_file(root, "n", "notes\n", &["advance main"]);
    let base = head_oid(root);
    for (branch, subject) in [("right", "right import"), ("left", "left import")] {
        git(root, &["checkout", "-b", branch, "fork"]);
        commit_file(root, branch, branch, &[branch]);
        git(root, &["merge", "--no-ff", "main", "-m", subject]);
    }
    git(root, &["merge", "--no-ff", "right", "-m", "join"]);
    git(root, &["rm", "h", "n"]);
    git(root, &["commit", "-m", "delete both"]);
    let s = compare(root, "main", "left");
    assert_eq!(s.local.as_ref().unwrap().base.as_ref(), Some(&base));
    let list = s.overview.commits.as_ref().unwrap();
    assert!(!list.truncated);
    assert_eq!(
        list.commits
            .iter()
            .filter(|c| c.other_parents == [base.as_str()])
            .count(),
        2
    );
    assert_deleted_groups(
        &s,
        &["h", "n"],
        &[
            Some("delete both"),
            Some("left import"),
            Some("right import"),
        ],
    );
}

#[test]
fn sibling_edits_of_the_base_keep_the_import_and_deletion() {
    let d = repository();
    let root = d.path();
    commit_file(root, "g", "guide\n", &["fork"]);
    git(root, &["branch", "feature"]);
    git(root, &["mv", "g", "h"]);
    commit_file(root, "n", "notes\n", &["advance"]);
    let base = head_oid(root);
    git(root, &["checkout", "feature"]);
    commit_file(root, "f", "work\n", &["work"]);
    git(root, &["merge", "--no-ff", "main", "-m", "import"]);
    git(root, &["branch", "join-first"]);
    let delete = || {
        git(root, &["rm", "h", "n"]);
        git(root, &["commit", "-m", "delete"]);
    };
    delete();
    let deleted = head_oid(root);
    let before = compare(root, "main", "feature");
    assert_eq!(before.local.as_ref().unwrap().base.as_ref(), Some(&base));
    assert_deleted_groups(&before, &["h", "n"], &[Some("delete"), Some("import")]);

    git(root, &["checkout", "-b", "topic", "main"]);
    for name in ["h", "n"] {
        std::fs::write(root.join(name), "temporary\n").unwrap();
    }
    git(root, &["commit", "-am", "edit"]);
    git(root, &["restore", "--source=main", "h", "n"]);
    git(root, &["commit", "-am", "restore"]);
    for branch in ["feature", "join-first"] {
        git(root, &["checkout", branch]);
        git(root, &["merge", "--no-ff", "topic", "-m", "join"]);
        if branch == "join-first" {
            delete();
        }
        git(root, &["diff", "--exit-code", &deleted, "HEAD"]);
        let s = compare(root, "main", branch);
        assert_eq!(s.local.as_ref().unwrap().base.as_ref(), Some(&base));
        let list = s.overview.commits.as_ref().unwrap();
        assert!(!list.truncated);
        let join = list.commits.iter().find(|c| c.subject == "join").unwrap();
        assert!(join.files.is_empty());
        assert_deleted_groups(
            &s,
            &["h", "n"],
            &[
                Some("delete"),
                Some("edit"),
                Some("import"),
                Some("restore"),
            ],
        );
    }
}

#[test]
fn parallel_imports_of_different_base_files_do_not_share_a_deletion() {
    let d = repository();
    let root = d.path();
    commit_file(root, "g", "guide\n", &["fork"]);
    git(root, &["tag", "fork"]);
    commit_file(root, "n", "first\n", &["first"]);
    git(root, &["tag", "old"]);
    git(root, &["rm", "n"]);
    git(root, &["commit", "-m", "remove first"]);
    commit_file(root, "n", "second\n", &["second"]);
    for (branch, source) in [("right", "old"), ("left", "main")] {
        git(root, &["checkout", "-b", branch, "fork"]);
        commit_file(root, branch, branch, &[branch]);
        git(
            root,
            &[
                "merge",
                "--no-ff",
                source,
                "-m",
                &format!("import {source}"),
            ],
        );
        git(root, &["rm", "n"]);
        git(root, &["commit", "-m", &format!("drop {source}")]);
    }
    git(root, &["merge", "--no-ff", "right", "-m", "join"]);
    let s = compare(root, "main", "left");
    assert_deleted_groups(&s, &["n"], &[Some("drop main"), Some("import main")]);
}

#[test]
fn an_omitted_side_addition_only_counts_when_it_is_the_comparison_base() {
    let d = repository();
    let root = d.path();
    commit_file(root, "n", "original\n", &["original"]);
    git(root, &["checkout", "-b", "feature"]);
    git(root, &["rm", "n"]);
    git(root, &["commit", "-m", "remove original"]);
    git(root, &["checkout", "-b", "side"]);
    commit_file(root, "n", "unrelated\n", &["replacement"]);
    let side = head_oid(root);
    git(root, &["checkout", "feature"]);
    commit_file(root, "f", "work\n", &["work"]);
    git(root, &["merge", "--no-ff", "side", "-m", "import"]);
    git(root, &["rm", "n"]);
    git(root, &["commit", "-m", "drop"]);
    let mut stream = String::new();
    for i in 0..COMMIT_LIMIT - 2 {
        stream.push_str(
            "commit refs/heads/padded\ncommitter Demo <demo@example.com> 1 +0000\ndata 3\npad\n",
        );
        if i == 0 {
            stream.push_str("from refs/heads/feature\n");
        }
    }
    fast_import(root, &stream);

    // The same 500 listed commits can describe either file. Only the side
    // comparison starts at the replacement, even if the list is cut short.
    for (head, truncated) in [("padded~1", false), ("padded", true)] {
        let s = compare(root, "side", head);
        assert_eq!(s.local.as_ref().unwrap().base.as_ref(), Some(&side));
        let list = s.overview.commits.as_ref().unwrap();
        assert_eq!(list.commits.len(), COMMIT_LIMIT);
        assert_eq!(list.truncated, truncated);
        assert_deleted_groups(&s, &["n"], &[Some("drop"), Some("import")]);
    }
    let s = compare(root, "main", "padded~1");
    assert_eq!(
        s.local.as_ref().unwrap().base,
        Some(head_oid_of(root, "main"))
    );
    let list = s.overview.commits.as_ref().unwrap();
    assert!(list.truncated);
    assert_eq!(list.commits.len(), COMMIT_LIMIT);
    assert_eq!(list.commits[0].subject, "work");
    assert_eq!(list.commits[1].other_parents, [side]);
    assert_deleted_groups(&s, &["n"], &[None]);
}

#[test]
fn merge_deletion_keeps_the_branch_edit_and_deletion() {
    let d = repository();
    let root = d.path();
    commit_file(root, "notes", "original\n", &["base"]);
    git(root, &["checkout", "-b", "side"]);
    commit_file(root, "notes", "edited\n", &["edit"]);
    git(root, &["rm", "notes"]);
    git(root, &["commit", "-m", "remove"]);
    // The merge has the branch tree, so its first-parent diff repeats the deletion.
    let head = commit_tree(
        root,
        &["side^{tree}", "-p", "main", "-p", "side", "-m", "join"],
    );
    let s = compare(root, "main", &head);
    let commits = &s.overview.commits.as_ref().unwrap().commits;
    assert_eq!(commits[2].other_parents, [commits[1].sha.as_str()]);
    assert_eq!(commits[2].parent, commits[0].parent);
    assert!(commits[1].files[0].deleted && commits[2].files[0].deleted);
    assert_groups(
        &s,
        &[
            ("edit", &[("notes", Deleted)]),
            ("remove", &[("notes", Deleted)]),
            ("join", &[("notes", Deleted)]),
        ],
    );
}

#[test]
fn review_saved_before_the_commit_list_keeps_its_id() {
    let d = repository();
    let root = d.path();
    commit_file(root, "base.txt", "base\n", &["base"]);
    commit_file(
        root,
        "change.txt",
        "change\n",
        &["change", "Entire-Checkpoint: x"],
    );
    let request = OpenRequest::LocalGit {
        root: root.to_path_buf(),
        base: "HEAD~1".into(),
        head: "HEAD".into(),
    };
    let current = compare(root, "HEAD~1", "HEAD");
    assert!(current.overview.commits.is_some());
    // The saved form from before the list existed has no `commits` key.
    let mut saved = serde_json::to_value(&current).unwrap();
    assert!(
        saved["overview"]
            .as_object_mut()
            .unwrap()
            .remove("commits")
            .is_some()
    );
    let legacy: diffz_core::domain::Snapshot = serde_json::from_value(saved).unwrap();
    assert!(legacy.verify_identity());
    assert_eq!(legacy.id, current.id);
    assert!(legacy.overview.commits.is_none());

    let state = tempfile::tempdir().unwrap();
    Store::open(state.path())
        .unwrap()
        .put_snapshot(&legacy)
        .unwrap();
    let services = Services::new(state.path(), false).unwrap();
    let resumed = services
        .open(
            OpenRequest::Resume(legacy.id.clone()),
            Cancellation::default(),
        )
        .unwrap();
    assert_eq!(resumed.snapshot.id, legacy.id);
    assert!(resumed.snapshot.verify_identity());
    let reopened = services.open(request, Cancellation::default()).unwrap();
    assert_eq!(reopened.snapshot.id, legacy.id);
    assert_eq!(reopened.snapshot.overview.commits, current.overview.commits);
}

#[cfg(unix)]
#[test]
fn staged_double_capture_compares_parsed_changes_when_git_bytes_differ() {
    let repo = repository();
    let bin = tempfile::tempdir().unwrap();
    let program = bin.path().join("git");
    for change in [false, true] {
        let count = bin.path().join("reads");
        std::fs::write(&count, "").unwrap();
        // A varying preamble is ignored by the parser. A varying row must
        // exhaust all three retries even when HEAD stays the same.
        fake_cli::write_executable(
            &program,
            &format!(
                r#"#!/bin/sh
set -eu
for arg in "$@"; do
    if [ "$arg" = diff ]; then
        reads="$(dirname "$0")/reads"
        echo x >> "$reads"
        n=$(wc -l < "$reads")
        printf 'preamble %s\ndiff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-old\n+%s\n' "$n" "{row}"
        exit 0
    fi
done
exec git "$@"
"#,
                row = if change { "$n" } else { "stable" },
            ),
        );
        let result = LocalGit::new(program.clone()).snapshot(
            repo.path(),
            LocalMode::Staged,
            Cancellation::default(),
        );
        if change {
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("changed during capture")
            );
        } else {
            let s = result.unwrap();
            assert_eq!(s.patch.files[0].hunks[0].rows.at(1).text(), "stable");
        }
        assert_eq!(
            std::fs::read_to_string(count).unwrap().lines().count(),
            if change { 6 } else { 2 }
        );
    }
}

#[test]
fn all_changes_capture_the_net_worktree_without_writing() {
    use diffz_core::{
        domain::{LocalCapture, Side},
        revisions::BlobRead,
    };
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    for name in ["mixed", "gone", "restored", "unstaged"] {
        std::fs::write(root.join(name), "base\n").unwrap();
    }
    std::fs::write(root.join(".gitignore"), "ignored\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "base"]);
    for name in ["mixed", "new", "restored"] {
        std::fs::write(root.join(name), "index\n").unwrap();
    }
    git(root, &["rm", "gone"]);
    git(root, &["add", "."]);
    std::fs::write(root.join("restored"), "base\n").unwrap();
    for name in ["mixed", "unstaged", "fresh", "ignored"] {
        std::fs::write(root.join(name), "disk\n").unwrap();
    }
    std::fs::write(root.join("image"), b"\0abc").unwrap();
    let before = repository_files(root);
    let reader = LocalGit::new(resolve_program("git").unwrap());
    let s = reader
        .snapshot(root, LocalMode::Changes, Cancellation::default())
        .unwrap();
    assert!(s.verify_identity());
    let local = s.local.as_ref().unwrap();
    assert_eq!(local.capture, LocalCapture::Changes);
    assert!(local.base.is_some());
    let mut paths: Vec<_> = s.patch.files.iter().map(|f| f.display_path()).collect();
    paths.sort();
    assert_eq!(
        paths,
        ["fresh", "gone", "image", "mixed", "new", "unstaged"]
    );
    let file = |name| {
        s.patch
            .files
            .iter()
            .find(|f| f.display_path() == name)
            .unwrap()
    };
    assert_eq!(file("gone").kind, Deleted);
    assert_eq!(file("new").kind, Added);
    assert_eq!(file("fresh").kind, Added);
    assert_eq!(file("mixed").line(Side::Left, 1).unwrap().text(), "base");
    assert_eq!(file("mixed").line(Side::Right, 1).unwrap().text(), "disk");
    assert_eq!(file("image").content, ContentKind::Binary);
    assert_eq!(
        reader.read_blob(
            local,
            file("image"),
            Side::Right,
            100,
            Cancellation::default()
        ),
        BlobRead::Bytes(b"\0abc".to_vec())
    );
    assert!(repository_files(root) == before);

    std::fs::write(root.join("gone"), "replacement\n").unwrap();
    let error = reader
        .snapshot(root, LocalMode::Changes, Cancellation::default())
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("staged for deletion and recreated")
    );
}

#[test]
fn all_changes_before_the_first_commit_use_the_empty_tree() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    git(root, &["init", "-b", "main"]);
    std::fs::write(root.join("mixed"), "index\n").unwrap();
    git(root, &["add", "."]);
    std::fs::write(root.join("mixed"), "disk\n").unwrap();
    std::fs::write(root.join("fresh"), "disk\n").unwrap();
    let before = repository_files(root);
    let reader = LocalGit::new(resolve_program("git").unwrap());
    let s = reader
        .snapshot(root, LocalMode::Changes, Cancellation::default())
        .unwrap();
    assert_eq!(s.patch.files.len(), 2);
    for f in &s.patch.files {
        assert_eq!(f.kind, Added);
        assert_eq!(
            f.line(diffz_core::domain::Side::Right, 1).unwrap().text(),
            "disk"
        );
    }
    assert_eq!(repository_files(root), before);
}
