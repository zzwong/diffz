use diffz_core::{
    domain::{Draft, DraftId, Side, Snapshot, SourcePoint, SourceSelection},
    export::ContextExport,
    patch::{ParseLimits, parse_patch},
};
use std::{fs, path::Path, process::Command};

fn app(home: &Path) -> Command {
    let mut command = Command::new(fs::canonicalize(env!("CARGO_BIN_EXE_diffz")).unwrap());
    command
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", home);
    command
}

#[test]
fn install_is_explicit_and_preserves_edits() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| app(home.path()).arg("skills").args(args).output().unwrap();
    let bundled = run(&["get"]);
    assert!(bundled.status.success());
    assert!(bundled.stdout.starts_with(b"---\nname: diffz\n"));
    assert!(!run(&["install", "--unknown"]).status.success());
    for (folder, flag) in [(".agents", None), (".claude", Some("--claude"))] {
        let file = home.path().join(folder).join("skills/diffz/SKILL.md");
        let call = |action| {
            app(home.path())
                .args(["skills", action])
                .args(flag)
                .output()
                .unwrap()
        };
        assert!(!call("check").status.success());
        assert!(!file.exists());
        assert!(call("install").status.success());
        assert_eq!(fs::read(&file).unwrap(), bundled.stdout);
        assert!(call("install").status.success());
        assert!(call("check").status.success());
        fs::write(&file, b"my edits").unwrap();
        assert!(!call("check").status.success());
        assert!(!call("install").status.success());
        assert_eq!(fs::read(file).unwrap(), b"my edits");
    }
    assert!(!home.path().join("diffz").exists());
}

#[test]
fn feedback_reads_only_the_selected_export() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("selected notes.json");
    let read = || {
        app(home.path())
            .arg("feedback")
            .arg(&file)
            .output()
            .unwrap()
    };
    let patch = parse_patch(
        b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1,2 @@\n-old\n+new\n+other\n",
        ParseLimits::default(),
    )
    .unwrap();
    let mut snap = Snapshot::new("demo".into(), patch, None, vec![]);
    snap.local_head = Some("a".repeat(40));
    let point = |byte_column| SourcePoint {
        snapshot: snap.id.clone(),
        file: snap.patch.files[0].id.clone(),
        line: 1,
        side: Side::Right,
        byte_column,
    };
    let selection = SourceSelection {
        start: point(0),
        end: point(3),
    };
    let note = |line, side, body: &str| Draft {
        id: DraftId(body.into()),
        snapshot: snap.id.clone(),
        file: point(0).file,
        side,
        start_line: line,
        line,
        file_level: false,
        body: body.into(),
        version: 1,
        saved_version: 1,
        published: false,
    };
    let export = ContextExport::from_drafts(
        &snap,
        selection,
        &[
            note(1, Side::Right, "check this"),
            note(2, Side::Right, "unrelated"),
            note(1, Side::Left, "old side"),
        ],
    )
    .unwrap();
    diffz_adapters::export::write_private_json(&file, &export).unwrap();
    let out = read();
    assert!(out.status.success());
    let got: ContextExport = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(got.notes, ["check this"]);
    assert_eq!(got.reviewed_head, snap.local_head);
    assert_eq!(got.text, "new");
    assert_eq!(got.source_path, "a");
    assert!(!home.path().join("diffz").exists());
    let mut invalid = serde_json::to_value(export).unwrap();
    for (key, value) in [
        ("/schema_version", serde_json::json!(2)),
        ("/source_path", serde_json::json!("other")),
        ("/selection/end/side", serde_json::json!("Left")),
    ] {
        let prev = invalid.pointer_mut(key).unwrap().take();
        *invalid.pointer_mut(key).unwrap() = value;
        fs::write(&file, invalid.to_string()).unwrap();
        let result = read();
        assert!(!result.status.success() && result.stdout.is_empty());
        *invalid.pointer_mut(key).unwrap() = prev;
    }
    fs::write(&file, "{").unwrap();
    assert!(!read().status.success());
    fs::File::create(&file)
        .unwrap()
        .set_len(16 * 1024 * 1024 + 2)
        .unwrap();
    assert!(!read().status.success());
}

#[test]
fn findings_require_an_explicit_local_comparison_and_leave_inspection_usable() {
    use serde_json::{Value, json};
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("relay");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(&repo)
            .args([
                "-c",
                "user.name=Reviewer",
                "-c",
                "user.email=review@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
    };
    git(&["init", "-b", "main"]);
    fs::write(repo.join("policy"), "old\n").unwrap();
    git(&["add", "policy"]);
    git(&["commit", "-m", "base"]);
    git(&["checkout", "-b", "change"]);
    fs::write(repo.join("policy"), "new\n").unwrap();
    git(&["commit", "-am", "head"]);
    let run = |args: &[&str]| app(home.path()).args(args).output().unwrap();
    let inspect = || {
        let out = run(&["--git", "relay", "--inspect"]);
        assert!(out.status.success(), "{:?}", out.stderr);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let snapshot = inspect();
    let report = home.path().join("review.json");
    let mut input = json!({
        "version":1, "repository":snapshot["local"]["root"],
        "base":snapshot["local"]["base"],"head":snapshot["local_head"],
        "tool":"Example","complete":false,"coverage":"Only policy",
        "findings":[{"title":"Policy changed","explanation":"Check the new policy.",
            "path":"policy","start":1,"side":"Right","selected_text":"new"}]
    });
    let check = || run(&["--git", "relay", "--inspect", "--findings", "review.json"]);
    fs::write(&report, input.to_string()).unwrap();
    let output = check();
    assert!(output.status.success());
    let checked: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(checked["findings"][0]["target"]["path"], "policy");
    assert_eq!(checked["complete"], false);
    for args in [
        &["--git", "relay", "--findings", "review.json"][..],
        &[
            "--inspect",
            "--changes",
            "relay",
            "--findings",
            "review.json",
        ],
        &[
            "--inspect",
            "--git",
            "relay",
            "--findings",
            "review.json",
            "--findings",
            "other.json",
        ],
    ] {
        assert!(!run(args).status.success());
    }
    input["findings"][0]["path"] = json!("../file");
    for bytes in [
        input.to_string().into_bytes(),
        vec![b' '; diffz_core::findings::MAX_BYTES + 1],
        b"{".to_vec(),
    ] {
        fs::write(&report, bytes).unwrap();
        let out = check();
        assert!(!out.status.success() && out.stdout.is_empty());
    }
    assert_eq!(inspect()["id"], snapshot["id"]);
}
