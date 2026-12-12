#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn optional_decoder_is_discovered_without_running_any_tool() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let app = fs::canonicalize(env!("CARGO_BIN_EXE_diffz")).unwrap();
    let doctor = || {
        let result = Command::new(&app)
            .arg("--doctor")
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("XDG_CONFIG_HOME", dir.path())
            .env(
                "PATH",
                std::env::join_paths([std::path::Path::new("."), bin.as_path()]).unwrap(),
            )
            .output()
            .unwrap();
        assert!(result.status.success());
        assert!(!dir.path().join("ran").exists());
        String::from_utf8(result.stdout).unwrap()
    };
    for tool in [
        "gh", "glab", "git", "entire", "curl", "cargo", "rustc", "ffmpeg",
    ] {
        let path = if tool == "ffmpeg" {
            dir.path().join(tool)
        } else {
            bin.join(tool)
        };
        fs::write(&path, "#!/bin/sh\n: > \"$HOME/ran\"\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let decoder = bin.join("ffmpeg");
    assert!(doctor().contains("ffmpeg (optional): unavailable\n"));
    fs::copy(dir.path().join("ffmpeg"), &decoder).unwrap();
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(doctor().contains("ffmpeg (optional): unavailable\n"));
    let expected = if cfg!(target_os = "linux") {
        "found"
    } else {
        "unavailable"
    };
    // Privileged callers can execute mode 0601 even when the owner cannot.
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o601)).unwrap();
    let executable = Command::new("test")
        .arg("-x")
        .arg(&decoder)
        .status()
        .unwrap();
    let other_only = if executable.success() {
        expected
    } else {
        "unavailable"
    };
    assert!(doctor().contains(&format!("ffmpeg (optional): {other_only}\n")));
    fs::set_permissions(decoder, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(doctor().contains(&format!("ffmpeg (optional): {expected}\n")));
}
