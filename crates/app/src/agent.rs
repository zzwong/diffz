//! Standalone commands. No desktop, state store or network access.
use crate::{print, read_bounded};
use anyhow::{Context, Result, bail, ensure};
use diffz_core::export::ContextExport;
use std::{ffi::OsString, fs, io::Write, path::Path};

const SKILL: &str = include_str!("../../../skills/diffz/SKILL.md");

pub fn skills(args: &[OsString]) -> Result<()> {
    if args == ["get"] {
        return print(SKILL.trim_end_matches('\n'));
    }
    let (command, folder) = match args {
        [command] => (command, ".agents"),
        [command, flag] if flag == "--claude" => (command, ".claude"),
        _ => bail!("usage: diffz skills get | install [--claude] | check [--claude]"),
    };
    ensure!(
        command == "install" || command == "check",
        "expected skills get, install or check"
    );
    let home = std::env::home_dir()
        .filter(|p| p.is_absolute())
        .context("cannot locate home directory")?;
    let dir = home.join(folder).join("skills/diffz");
    let file = dir.join("SKILL.md");
    if command == "install" {
        fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
        match fs::File::create_new(&file) {
            Ok(mut out) => {
                out.write_all(SKILL.as_bytes())?;
                return print(&format!("Installed {}", file.display()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    let bytes = read_bounded(&file, 1024 * 1024)
        .with_context(|| format!("cannot read {}", file.display()))?;
    ensure!(
        bytes == SKILL.as_bytes(),
        "{} differs from the bundled skill. Compare it with 'diffz skills get' before replacing it.",
        file.display()
    );
    print(&format!("{} matches this version of diffz", file.display()))
}

pub fn feedback(path: &Path) -> Result<()> {
    let bytes = read_bounded(path, 16 * 1024 * 1024 + 1)?;
    let export: ContextExport =
        serde_json::from_slice(&bytes).context("expected a diffz selected context export")?;
    export.validate().map_err(anyhow::Error::msg)?;
    print(&serde_json::to_string(&export)?)
}
