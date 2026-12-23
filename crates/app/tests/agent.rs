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
