use super::*;
use crate::fake_cli::write_executable;
use std::{fs, process::Command};

// Keep the version override and Git's trace private to this service, not the test process.
fn capture(root: &Path) -> (Services, Snapshot) {
    let setup = root.join("setup");
    write_executable(&setup, include_str!("../../../tests/support/fake_scope.py"));
    assert!(
        Command::new(setup)
            .args(["setup", "sha1"])
            .status()
            .unwrap()
            .success()
    );
    let git = root.join("git");
    write_executable(
        &git,
        r#"#!/bin/sh
if test -f "$0.version"; then
    version=$(cat "$0.version")
    echo "$*" >> "$0.calls"
    for arg do
        case "$version:$arg" in
            2.39.*:--attr-source=*) exit 129 ;;
            2.39.*Apple*:--no-lazy-fetch|2.43.0:--no-lazy-fetch|2.44.0:--no-lazy-fetch) exit 129 ;;
            2.45.0.blocked:--version|2.45.0.denied:rev-parse) exit 128 ;;
            *:cat-file)
                case "$version" in
                    failed) read -r oid; echo "$oid missing"; exit 1 ;;
                    noisy) read -r oid; echo "$oid missing"; echo error >&2; exit 0 ;;
                    wrong) read -r oid; echo "$oid blob"; exit 0 ;;
                    partial) echo missing; exit 0 ;;
                    mismatch) read -r oid; printf '%040d missing\n' 0; exit 0 ;;
                esac ;;
            traversal:--is-ancestor) echo error >&2; exit 1 ;;
            *:--version) echo "git version $version"; exit 0 ;;
        esac
    done
fi
export GIT_TRACE2_EVENT="$0.trace"
exec git "$@"
"#,
    );
    let mut services = Services::new(&root.join("state"), false).unwrap();
    services.git = Some(LocalGit::new(git));
    let request = OpenRequest::LocalGit {
        root: root.join("repo"),
        base: "A".into(),
        head: "B".into(),
    };
    let shot = services
        .open(request, Cancellation::default())
        .unwrap()
        .snapshot;
    (services, shot)
}

#[test]
fn local_scope_checks_the_configured_git_without_limiting_capture() {
    let dir = tempfile::tempdir().unwrap();
    let version = dir.path().join("git.version");
    let calls = dir.path().join("git.calls");
    let (s, first) = capture(dir.path());
    let cancel = Cancellation::default;
    let done = LocalAction::Done { expected: None };
    s.local_review(&first, done.clone(), cancel()).unwrap();
    let tip = s.scope_options(&first, cancel()).unwrap().since.unwrap();

    fs::write(&version, "2.44.0").unwrap();
    let request = OpenRequest::LocalGit {
        root: dir.path().join("repo"),
        base: "A".into(),
        head: "C".into(),
    };
    let shot = s.open(request, cancel()).unwrap().snapshot;
    let act = |action| s.local_review(&shot, action, cancel());
    let compare = |scope| s.compare_scope(&shot, scope, cancel());
    let range = ReviewScope::Range {
        from: tip.head.clone(),
        to: Oid::parse(shot.local_head.as_deref().unwrap()).unwrap(),
    };
    for v in [
        "2.44.0",
        "2.43.0",
        "2.39.5 (Apple Git-154)",
        "2.39.5.partial",
    ] {
        fs::write(&version, v).unwrap();
        fs::write(&calls, "").unwrap();
        let error = s.scope_options(&shot, cancel()).unwrap_err();
        assert_eq!(error, GitVersion, "{v}");
        assert!(error.to_string().contains("Git 2.45"));
        assert_eq!(act(done.clone()), Err(error));
        assert_eq!(act(LocalAction::Continue(tip.clone())), Err(error));
        assert_eq!(compare(range.clone()).unwrap_err(), error);
        assert_eq!(compare(ReviewScope::Since(tip.clone())).unwrap_err(), error);
        assert!(compare(ReviewScope::Everything).unwrap().is_none());
        assert_eq!(
            fs::read_to_string(&calls).unwrap(),
            "--no-lazy-fetch --attr-source=HEAD --version\n".repeat(5)
        );
    }
    fs::write(&version, "2.43.0.backport").unwrap();
    assert_eq!(
        s.scope_options(&shot, cancel()).unwrap().since,
        Err(NoCompletion)
    );
    act(LocalAction::Continue(tip.clone())).unwrap();
    assert!(compare(range).unwrap().is_some());
    assert!(compare(ReviewScope::Since(tip.clone())).unwrap().is_some());
    act(LocalAction::Done {
        expected: Some(tip),
    })
    .unwrap();
}

#[test]
fn a_new_chain_or_advanced_tip_after_git_checks_invalidates_an_unlinked_write() {
    let dir = tempfile::tempdir().unwrap();
    let (s, first) = capture(dir.path());
    let cancel = Cancellation::default();
    let open = |head: &str| {
        s.open(
            OpenRequest::LocalGit {
                root: dir.path().join("repo"),
                base: "A".into(),
                head: head.into(),
            },
            cancel.clone(),
        )
        .unwrap()
        .snapshot
    };
    let next = open("D");
    let git = s.git.as_ref().unwrap().pinned();
    let pins = git.pins(&next, &cancel).unwrap();
    let done = LocalAction::Done { expected: None };
    let commit = |seen: &[Completion], deadline| {
        s.store
            .local_action(&pins, &done, seen, deadline, &cancel)
            .unwrap()
    };
    let empty = s.store.unlinked_tips(&pins).unwrap();
    s.local_review(&first, done.clone(), cancel.clone())
        .unwrap();
    assert!(!commit(&empty, git.deadline()));
    let before = s.store.unlinked_tips(&pins).unwrap();
    let middle = open("C");
    s.local_review(
        &middle,
        LocalAction::Continue(before[0].clone()),
        cancel.clone(),
    )
    .unwrap();
    s.local_review(
        &middle,
        LocalAction::Done {
            expected: Some(before[0].clone()),
        },
        cancel.clone(),
    )
    .unwrap();
    assert!(!commit(&before, git.deadline()));
    let latest = s.store.unlinked_tips(&pins).unwrap();
    assert!(!commit(&latest, std::time::Instant::now()));
    assert_eq!(s.store.unlinked_tips(&pins).unwrap(), latest);
    assert!(commit(&latest, git.deadline()));
}

#[test]
fn rejected_reads_and_cancellation_are_not_version_errors() {
    let dir = tempfile::tempdir().unwrap();
    let (s, shot) = capture(dir.path());
    let cancel = Cancellation::default();
    for version in ["2.45.0.blocked", "2.45.0.denied"] {
        fs::write(dir.path().join("git.version"), version).unwrap();
        let error = s.scope_options(&shot, cancel.clone()).unwrap_err();
        assert_eq!(error, Read, "{version}");
    }
    cancel.cancel();
    assert_eq!(s.scope_options(&shot, cancel).unwrap_err(), Cancelled);
}

#[test]
fn only_a_clean_missing_tip_response_allows_a_separate_completion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (s, first) = capture(root);
    let cancel = Cancellation::default;
    let done = || LocalAction::Done { expected: None };
    s.local_review(&first, done(), cancel()).unwrap();
    let next = s
        .open(
            OpenRequest::LocalGit {
                root: root.join("repo"),
                base: "A".into(),
                head: "X".into(),
            },
            cancel(),
        )
        .unwrap()
        .snapshot;
    for (fault, error) in [
        ("failed", Read),
        ("noisy", Read),
        ("wrong", Unverified),
        ("partial", Unverified),
        ("mismatch", Unverified),
        ("traversal", Unverified),
    ] {
        fs::write(root.join("git.version"), fault).unwrap();
        assert_eq!(
            s.local_review(&next, done(), cancel()),
            Err(error),
            "{fault}"
        );
        assert_eq!(
            s.scope_options(&next, cancel()).unwrap().since,
            Err(NoCompletion)
        );
    }
    fs::remove_file(root.join("git.version")).unwrap();
    let oid = first.local_head.as_deref().unwrap();
    fs::remove_file(root.join(format!("repo/.git/objects/{}/{}", &oid[..2], &oid[2..]))).unwrap();
    for (key, value) in [
        ("remote.origin.url", "../absent"),
        ("remote.origin.promisor", "true"),
    ] {
        assert!(
            Command::new("git")
                .current_dir(root.join("repo"))
                .args(["config", key, value])
                .status()
                .unwrap()
                .success()
        );
    }
    let trace = root.join("git.trace");
    fs::remove_file(&trace).unwrap();
    s.local_review(&next, done(), cancel()).unwrap();
    let events = fs::read_to_string(trace).unwrap();
    assert!(events.contains("\"cat-file\""));
    assert!(!events.contains("\"fetch\""));
}

#[test]
fn missing_promised_blob_does_not_start_a_fetch_or_record_completion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (services, shot) = capture(root);
    let repo = root.join("repo");
    let oid = shot.patch.files[0].new_oid.as_deref().unwrap();
    fs::remove_file(repo.join(format!(".git/objects/{}/{}", &oid[..2], &oid[2..]))).unwrap();
    for (key, value) in [
        ("remote.origin.url", "../absent"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialCloneFilter", "blob:none"),
    ] {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args(["config", key, value])
                .status()
                .unwrap()
                .success()
        );
    }
    let cancel = Cancellation::default();
    let trace = root.join("git.trace");
    fs::remove_file(&trace).unwrap();
    assert_eq!(
        services.local_review(&shot, LocalAction::Done { expected: None }, cancel.clone()),
        Err(Unverified)
    );
    assert_eq!(
        services.scope_options(&shot, cancel).unwrap().since,
        Err(NoCompletion)
    );
    let events = fs::read_to_string(trace).unwrap();
    assert!(events.contains("\"diff\""));
    assert!(!events.contains("\"fetch\""));
}
