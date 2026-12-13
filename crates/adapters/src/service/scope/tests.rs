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
if test "$1" = --version && test -f "$0.version"; then exec cat "$0.version"; fi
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
    for v in ["git version 2.39.5 (Apple Git-154)", "git version 2.43.0"] {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("git.version");
        fs::write(&version, v).unwrap();
        let (services, shot) = capture(dir.path());
        let cancel = Cancellation::default();
        let error = services.scope_options(&shot, cancel.clone()).unwrap_err();
        assert_eq!(error, GitVersion);
        assert!(error.to_string().contains("Git 2.44"));
        assert_eq!(
            services.local_review(&shot, LocalAction::Done { expected: None }, cancel.clone()),
            Err(error)
        );
        assert!(
            services
                .compare_scope(&shot, ReviewScope::Everything, cancel.clone())
                .unwrap()
                .is_none()
        );
        for current in ["git version 2.44.0", "git version 2.56.1"] {
            fs::write(&version, current).unwrap();
            assert_eq!(
                services.scope_options(&shot, cancel.clone()).unwrap().since,
                Err(NoCompletion)
            );
        }
    }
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
