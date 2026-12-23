//! Deliberate export of provider-independent data. Paths remain data, never extraction targets.
use crate::domain::*;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextExport {
    pub schema_version: u32,
    pub snapshot: SnapshotId,
    pub title: String,
    pub source_path: String,
    pub source_path_bytes: Vec<u8>,
    pub origin: String,
    pub repository: Option<RepositoryKey>,
    pub reviewed_head: Option<String>,
    pub selection: SourceSelection,
    pub text: String,
    pub notes: Vec<String>,
    pub provenance: String,
}
impl ContextExport {
    fn check_size(text: &str, notes: &[String]) -> Result<(), String> {
        if text.len() > 1024 * 1024 || notes.iter().map(String::len).sum::<usize>() > 1024 * 1024 {
            return Err("selected context is larger than 1 MiB".into());
        }
        Ok(())
    }

    /// Check an export for internal consistency, without trusting its origin.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err("unsupported context export version".into());
        }
        let (a, b) = (&self.selection.start, &self.selection.end);
        if a.snapshot != self.snapshot
            || b.snapshot != self.snapshot
            || a.file != b.file
            || a.side != b.side
            || a.line == 0
            || b.line == 0
        {
            return Err("inconsistent selection in context export".into());
        }
        if RepoPath::new(self.source_path_bytes.clone())?.display() != self.source_path {
            return Err("inconsistent source path in context export".into());
        }
        Self::check_size(&self.text, &self.notes)
    }

    /// Only drafts intersecting the previewed range can accompany the selection.
    pub fn from_drafts(
        snapshot: &Snapshot,
        selection: SourceSelection,
        drafts: &[Draft],
    ) -> Result<Self, String> {
        let (a, b) = (&selection.start, &selection.end);
        let notes = drafts
            .iter()
            .filter(|d| {
                d.snapshot == snapshot.id
                    && d.file == a.file
                    && d.side == a.side
                    && d.line >= a.line.min(b.line)
                    && d.start_line <= a.line.max(b.line)
            })
            .map(|d| d.body.clone())
            .collect();
        Self::selected(snapshot, selection, notes)
    }

    pub fn selected(
        snapshot: &Snapshot,
        selection: SourceSelection,
        notes: Vec<String>,
    ) -> Result<Self, String> {
        let text = snapshot.copy_selection(&selection)?;
        Self::check_size(&text, &notes)?;
        let file = snapshot
            .file(&selection.start.file)
            .ok_or("selected source file is missing")?;
        let path = match selection.start.side {
            Side::Left => file.old_path.as_ref(),
            Side::Right => file.new_path.as_ref(),
        }
        .ok_or("selected source side has no file path")?;
        Ok(Self {
            schema_version: 1,
            snapshot: snapshot.id.clone(),
            title: snapshot.title.clone(),
            source_path: path.display(),
            source_path_bytes: path.bytes().to_vec(),
            origin: snapshot.origin.clone(),
            repository: snapshot.remote.as_ref().map(|r| r.repository.clone()),
            reviewed_head: snapshot
                .remote
                .as_ref()
                .map(|r| r.head.clone())
                .or_else(|| snapshot.local_head.clone()),
            selection,
            text,
            notes,
            provenance:
                "User-selected source from diffz; no model or remote transmission performed".into(),
        })
    }
}
