//! User-selected reports describe a frozen local comparison. No report field is
//! a request to open a file, resolve a revision or invoke a tool.
use crate::{
    domain::{LocalCapture, RepoPath, Side, Snapshot},
    patch::{SideRows, valid_comment_range},
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MAX_BYTES: usize = 1024 * 1024;
const MAX_FINDINGS: usize = 256;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub version: u8,
    pub tool: String,
    pub repository: String,
    pub base: String,
    pub head: String,
    pub complete: bool,
    pub coverage: String,
    #[serde(deserialize_with = "records")]
    pub findings: Vec<Finding>,
    /// Even an empty report can refer to the wrong revision.
    #[serde(skip_deserializing)]
    pub mismatch: Option<&'static str>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub title: String,
    pub explanation: String,
    pub head: Option<String>,
    pub path: Option<String>,
    pub side: Option<Side>,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub selected_text: Option<String>,
    #[serde(skip_deserializing)]
    pub target: Option<Target>,
    #[serde(skip_deserializing)]
    pub reason: Option<&'static str>,
}

// Serde also accepts a struct encoded as a positional array. Require
// named JSON fields and stop building records at the first excess entry.
fn records<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<Finding>, D::Error> {
    use serde::de::{Error, SeqAccess, Visitor};
    struct Records;
    impl<'de> Visitor<'de> for Records {
        type Value = Vec<Finding>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an array of finding objects")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut entries = Vec::new();
            while let Some(raw) = seq.next_element::<&serde_json::value::RawValue>()? {
                if !raw.get().starts_with('{') || entries.len() >= MAX_FINDINGS {
                    return Err(A::Error::custom("expected at most 256 finding objects"));
                }
                entries.push(serde_json::from_str(raw.get()).map_err(A::Error::custom)?);
            }
            Ok(entries)
        }
    }
    input.deserialize_seq(Records)
}

/// Use the reader's listed path even for the old side of a rename.
#[derive(Debug, Serialize)]
pub struct Target {
    pub path: String,
    pub side: Side,
    pub start: u32,
    pub end: u32,
}

fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn label(s: &str, max: usize) -> bool {
    !s.trim().is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

fn paragraph(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 8192
        && !s
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
}

impl Finding {
    fn validate(&self) -> Result<(), &'static str> {
        if !label(&self.title, 256)
            || !paragraph(&self.explanation)
            || self
                .selected_text
                .as_ref()
                .is_some_and(|s| s.len() > 65_536)
            || self.head.as_ref().is_some_and(|s| !oid(s))
            || self.start == Some(0)
            || self.end == Some(0)
            || matches!((self.start, self.end), (Some(a),Some(b)) if !valid_comment_range(a,b))
        {
            return Err("Invalid finding fields or line range.");
        }
        if let Some(path) = &self.path
            && (!label(path, 4096)
                || path.contains(['\\', ':'])
                || RepoPath::new(path.as_bytes().to_vec()).is_err())
        {
            return Err("Expected a relative repository path in the findings report.");
        }
        Ok(())
    }

    fn place(
        &self,
        snapshot: &Snapshot,
        head: &str,
        indexes: &mut HashMap<(usize, usize, Side), Option<SideRows>>,
    ) -> Result<Target, &'static str> {
        if self
            .head
            .as_ref()
            .is_some_and(|h| !h.eq_ignore_ascii_case(head))
        {
            return Err("Finding refers to a different head.");
        }
        let (Some(path), Some(side), Some(start)) = (&self.path, self.side, self.start) else {
            return Err("Missing path, side or line number.");
        };
        let end = self.end.unwrap_or(start);
        let mut candidates = snapshot.patch.files.iter().enumerate().filter(|(_, f)| {
            let name = match side {
                Side::Left => &f.old_path,
                Side::Right => &f.new_path,
            };
            name.as_ref().is_some_and(|p| p.bytes() == path.as_bytes())
        });
        let (index, file) = candidates
            .next()
            .ok_or("File is outside this side of the diff.")?;
        if candidates.next().is_some()
            || snapshot
                .patch
                .files
                .iter()
                .enumerate()
                .any(|(i, f)| i != index && f.path() == file.path())
        {
            return Err("Path is ambiguous in this diff.");
        }
        let outside = "The diff does not include the full range.";
        let h = file.range_hunk(side, start, end).ok_or(outside)?;
        let hunk = &file.hunks[h];
        let rows = indexes
            .entry((index, h, side))
            .or_insert_with(|| SideRows::index(hunk, side))
            .as_ref()
            .ok_or(outside)?;
        // SideRows proves every coordinate. Compare borrowed slices, without
        // copying potentially large lines or trimming meaningful whitespace.
        if let Some(selected) = &self.selected_text {
            let mut lines = selected.split('\n');
            let mismatch = "Selected text differs from the diff.";
            for n in start..=end {
                let row = hunk.rows.at(rows.offset(n).ok_or(outside)?);
                if lines.next() != Some(row.text()) {
                    return Err(mismatch);
                }
            }
            if lines.next().is_some() {
                return Err(mismatch);
            }
        }
        Ok(Target {
            path: file.display_path(),
            side,
            start,
            end,
        })
    }
}

pub fn check(snapshot: &Snapshot, bytes: &[u8]) -> Result<Report, &'static str> {
    let Some(local) = snapshot
        .local
        .as_ref()
        .filter(|l| l.capture == LocalCapture::Compare && snapshot.remote.is_none())
    else {
        return Err("Open a local Git comparison to check a findings report.");
    };
    if bytes.len() > MAX_BYTES {
        return Err("Findings report exceeds 1 MiB.");
    }
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err("Expected a JSON object for the findings report.");
    }
    // The schema has no recursive fields and denies unknown keys at both
    // levels. Decode directly so duplicated keys cannot overwrite evidence.
    let mut report: Report = serde_json::from_slice(bytes)
        .map_err(|_| "Expected version 1 JSON with at most 256 findings.")?;
    if report.version != 1
        || !label(&report.tool, 128)
        || !paragraph(&report.coverage)
        || !label(&report.repository, 4096)
        || !std::path::Path::new(&report.repository).is_absolute()
        || std::path::Path::new(&report.repository)
            .components()
            .any(|p| p == std::path::Component::ParentDir)
        || !oid(&report.base)
        || !oid(&report.head)
        || report.base.len() != report.head.len()
    {
        return Err("Invalid report version, tool, coverage or comparison.");
    }
    report.mismatch = if local.root.to_str() != Some(&report.repository) {
        Some("Report refers to a different repository.")
    } else if !local
        .base
        .as_ref()
        .is_some_and(|s| s.eq_ignore_ascii_case(&report.base))
    {
        Some("Report refers to a different merge base.")
    } else if !snapshot
        .local_head
        .as_ref()
        .is_some_and(|s| s.eq_ignore_ascii_case(&report.head))
    {
        Some("Report refers to a different head.")
    } else {
        None
    };
    let mut indexes = HashMap::new();
    for finding in &mut report.findings {
        finding.validate()?;
        if let Some(reason) = report.mismatch {
            finding.reason = Some(reason);
        } else {
            match finding.place(snapshot, &report.head, &mut indexes) {
                Ok(target) => finding.target = Some(target),
                Err(reason) => finding.reason = Some(reason),
            }
        }
    }
    Ok(report)
}
