#![cfg(unix)]
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn app(dir: &Path, bin: &Path) -> Command {
    let mut app = Command::new(fs::canonicalize(env!("CARGO_BIN_EXE_diffz")).unwrap());
    app.current_dir(dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir)
        .env("PATH", std::env::join_paths([Path::new("."), bin]).unwrap());
    app
}

fn doctor(dir: &Path, bin: &Path) -> String {
    let result = app(dir, bin).arg("--doctor").output().unwrap();
    assert!(result.status.success());
    for path in [dir, bin] {
        assert!(
            !fs::read_dir(path).unwrap().any(|f| f
                .unwrap()
                .path()
                .extension()
                .is_some_and(|e| e == "ran"))
        );
    }
    assert!(result.stderr.is_empty());
    let report = String::from_utf8(result.stdout).unwrap();
    assert!(!report.contains("diagnostic"));
    report
        .lines()
        .find_map(|line| line.strip_prefix("ffmpeg (optional): "))
        .unwrap()
        .to_owned()
}

#[test]
fn only_the_selected_absolute_executable_is_probed() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let video = || doctor(dir.path(), &bin);
    for tool in [
        "gh", "glab", "git", "entire", "curl", "cargo", "rustc", "ffmpeg",
    ] {
        let path = if tool == "ffmpeg" {
            dir.path().join(tool)
        } else {
            bin.join(tool)
        };
        fs::write(&path, "#!/bin/sh\n: > \"$0.ran\"\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let decoder = bin.join("ffmpeg");
    assert_eq!(video(), "unavailable");
    fs::write(&decoder, "#!/bin/sh\n[ \"$*\" = '-hide_banner -decoders' ] || exit 1\necho ' V....D libopenh264 OpenH264'\n").unwrap();
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(video(), "unavailable");
    let path = decoder.canonicalize().unwrap();
    let expected = if cfg!(target_os = "linux") {
        format!("{} (libopenh264)", path.display())
    } else {
        "unavailable".into()
    };
    // Privileged callers can execute mode 0601 even when the owner cannot.
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o601)).unwrap();
    let executable = Command::new("test")
        .arg("-x")
        .arg(&decoder)
        .status()
        .unwrap();
    assert_eq!(
        video(),
        if executable.success() {
            &expected
        } else {
            "unavailable"
        }
    );
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(video(), expected);
    fs::write(
        &decoder,
        "#!/bin/sh\necho ' V....D h264_v4l2m2m (codec h264)'\necho diagnostic >&2\n",
    )
    .unwrap();
    if cfg!(target_os = "linux") {
        assert_eq!(
            video(),
            format!("{} (decoder not available)", path.display())
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn doctor_bounds_and_escapes_the_tool_path() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir
        .path()
        .join("bin\n\x1b[31m")
        .join("x".repeat(230))
        .join("y".repeat(230))
        .join("z".repeat(230));
    fs::create_dir_all(&bin).unwrap();
    let decoder = bin.join("ffmpeg");
    fs::write(&decoder, "#!/bin/sh\necho ' VFS..D h264 H.264'\n").unwrap();
    fs::set_permissions(&decoder, fs::Permissions::from_mode(0o700)).unwrap();
    let line = doctor(dir.path(), &bin);
    assert!(!line.contains('\x1b'));
    assert!(line.len() <= 550 && line.ends_with("… (h264)"));
}

#[test]
fn unrelated_commands_do_not_probe() {
    let dir = tempfile::tempdir().unwrap();
    let tool = dir.path().join("ffmpeg");
    fs::write(&tool, "#!/bin/sh\n: > \"$0.ran\"\n").unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    for args in [
        &["--help"][..],
        &["--version"],
        &["--inspect", "--fixture", "F01", "--state-dir", "state"],
    ] {
        let result = app(dir.path(), dir.path()).args(args).output().unwrap();
        assert!(result.status.success());
        assert!(!dir.path().join("ffmpeg.ran").exists());
    }
    // The isolated PATH has no fc-match. Reach desktop font selection without
    // opening a window, so this startup check also runs on headless builders.
    #[cfg(all(target_os = "linux", feature = "desktop"))]
    {
        let result = app(dir.path(), dir.path())
            .args(["--foreground", "--fixture", "F01", "--state-dir", "state"])
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("cannot run fc-match"));
        assert!(!dir.path().join("ffmpeg.ran").exists());
    }
}
