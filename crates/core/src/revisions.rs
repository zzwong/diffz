//! Whole files at the two sides of a review, for lenses that parse files rather than hunks.
//!
//! Contents are read once per open review on a background task and kept in memory only. A
//! lens's file half reads them through [`RevisionFiles`] and does no I/O of its own.
use crate::{
    domain::{FileId, RepoPath, Side, Snapshot},
    patch::{ChangeKind, ContentKind, FileChange, OMITTED_TEXT, RowKind},
    provider::Cancellation,
};
use std::{collections::HashMap, sync::Arc};

/// Larger files are not read. Context expansion keeps the same cap.
pub const MAX_FILE_BYTES: usize = 2 * 1024 * 1024;
/// A lens reads at most this many of the files it claims.
pub const MAX_FILES_PER_LENS: usize = 20;
/// Patch-file and fixture reviews have nothing to read a modified file from.
pub const NEEDS_CONTENTS: &str = "Needs file contents, which this review does not have.";
/// A local review saved before the repository root was kept with it.
pub const REOPEN: &str = "Reopen the repository to read file contents.";
/// A working-tree file whose bytes now differ from what was captured.
pub const DISK_CHANGED: &str = "The file on disk does not match the captured version.";

/// One file on one side of a review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRead {
    Text(Arc<str>),
    /// The file does not exist on this side: an added file has no base, a deleted file no head.
    Absent,
    Unavailable(String),
    /// Over [`MAX_FILE_BYTES`].
    TooLarge,
}
impl FileRead {
    /// Text within the cap. Binary and non-UTF-8 content is unavailable, since a lens could
    /// only misread it.
    pub fn from_bytes(bytes: Vec<u8>) -> Self {
        if bytes.len() > MAX_FILE_BYTES {
            return Self::TooLarge;
        }
        if bytes.contains(&0) {
            return Self::Unavailable("The file is binary.".into());
        }
        match String::from_utf8(bytes) {
            Ok(text) => Self::Text(text.into()),
            Err(_) => Self::Unavailable("The file is not UTF-8 text.".into()),
        }
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }
}

/// The raw bytes of one file on one side of a review, for content that is not text. Nothing
/// here interprets them; the caller checks the format and size before it uses them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobRead {
    Bytes(Vec<u8>),
    /// Over the cap the caller gave. The size is reported and nothing was read.
    TooLarge {
        bytes: u64,
    },
    /// The file does not exist on this side: an added file has no base, a deleted file no head.
    Missing,
    Unavailable(String),
}

/// Whether `file` has no content on `side`: an added file has no base and a deleted file has
/// no head.
pub fn lacks_side(file: &FileChange, side: Side) -> bool {
    matches!(
        (file.kind, side),
        (ChangeKind::Added, Side::Left) | (ChangeKind::Deleted, Side::Right)
    )
}

/// The path `file` has on `side`: the old path on the base side and the new path on the head
/// side, which differ for a renamed file. An added or deleted file has one path, used for both.
pub fn side_path(file: &FileChange, side: Side) -> &RepoPath {
    let path = match side {
        Side::Left => file.old_path.as_ref(),
        Side::Right => file.new_path.as_ref(),
    };
    path.unwrap_or_else(|| file.path())
}

/// What the patch alone says about `file` on `side`, so no read is needed: absent on the side
/// an added or deleted file lacks, unavailable for binary and submodule content, and the whole
/// text of the side an added or deleted file has when its one hunk holds every line. That
/// covers untracked files, which have no object ID, and patch-file reviews, which have no
/// repository. An added or deleted file with no hunks is empty, unless the patch says its text
/// was left out or records an object ID other than the empty blob's. `None` means the file has
/// to be read.
pub fn from_patch(file: &FileChange, side: Side) -> Option<FileRead> {
    let whole = match (file.kind, side) {
        (ChangeKind::Added, Side::Left) | (ChangeKind::Deleted, Side::Right) => {
            return Some(FileRead::Absent);
        }
        (ChangeKind::Added, Side::Right) | (ChangeKind::Deleted, Side::Left) => true,
        _ => false,
    };
    match file.content {
        ContentKind::Binary => return Some(FileRead::Unavailable("The file is binary.".into())),
        ContentKind::Submodule => {
            return Some(FileRead::Unavailable(
                "A submodule has no file contents.".into(),
            ));
        }
        ContentKind::Text => {}
    }
    if !whole {
        return None;
    }
    let hunk = match file.hunks.as_slice() {
        [] if is_empty(file, side) => return Some(FileRead::Text("".into())),
        [hunk] => hunk,
        _ => return None,
    };
    let (start, count, kind) = match side {
        Side::Left => (hunk.old_start, hunk.old_count, RowKind::Removed),
        Side::Right => (hunk.new_start, hunk.new_count, RowKind::Added),
    };
    if start != 1
        || hunk.rows.len() != count as usize
        || hunk.rows.iter().any(|row| row.kind != kind)
    {
        return None;
    }
    let mut text = String::new();
    for row in &hunk.rows {
        text.push_str(&row.text);
        text.push_str(std::str::from_utf8(row.ending.bytes()).unwrap_or_default());
    }
    if text.len() > MAX_FILE_BYTES {
        return Some(FileRead::TooLarge);
    }
    Some(FileRead::Text(text.into()))
}

/// Git's object IDs for an empty blob, in SHA-1 and SHA-256.
const EMPTY_BLOBS: [&str; 2] = [
    "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391",
    "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813",
];
/// Whether a text file with no hunks is empty on `side`. Git writes no hunk for an empty file,
/// but hosted patches also drop the hunks of a file whose text the provider left out, and mark
/// it with [`OMITTED_TEXT`]. An object ID other than the empty blob's also means there is text.
fn is_empty(file: &FileChange, side: Side) -> bool {
    if file
        .metadata
        .iter()
        .any(|line| line.ends_with(OMITTED_TEXT))
    {
        return false;
    }
    let oid = match side {
        Side::Left => file.old_oid.as_deref(),
        Side::Right => file.new_oid.as_deref(),
    };
    oid.is_none_or(|oid| {
        let oid = oid.to_ascii_lowercase();
        // Git abbreviates object IDs to at least 4 digits.
        oid.len() >= 4 && EMPTY_BLOBS.iter().any(|empty| empty.starts_with(&oid))
    })
}

/// Read-only access to the files a lens claimed, one map per side, keyed by the path the file
/// has on that side.
pub trait RevisionFiles {
    /// `None` when the file was not requested.
    fn file(&self, side: Side, path: &RepoPath) -> Option<&FileRead>;
}

/// The files a lens's file half claims from a review. The claim sees each changed file once.
pub trait FileClaim: Send + Sync {
    /// The lens this claim belongs to.
    fn id(&self) -> &str;
    fn reads(&self, file: &FileChange) -> bool;
}

/// The changed files one lens asked for, in patch order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub lens: String,
    pub files: Vec<FileId>,
}
impl Request {
    pub fn new(claim: &dyn FileClaim, snapshot: &Snapshot) -> Self {
        Self {
            lens: claim.id().into(),
            files: snapshot
                .patch
                .files
                .iter()
                .filter(|f| claim.reads(f))
                .map(|f| f.id.clone())
                .collect(),
        }
    }
}

/// Both sides of every requested file, for the review they were read from.
#[derive(Debug, Clone, Default)]
pub struct Revisions {
    base: HashMap<RepoPath, FileRead>,
    head: HashMap<RepoPath, FileRead>,
    /// Lenses that claimed more than [`MAX_FILES_PER_LENS`] files, with how many they claimed.
    limited: Vec<(String, usize)>,
}
impl RevisionFiles for Revisions {
    fn file(&self, side: Side, path: &RepoPath) -> Option<&FileRead> {
        self.side(side).get(path)
    }
}
impl Revisions {
    fn side(&self, side: Side) -> &HashMap<RepoPath, FileRead> {
        match side {
            Side::Left => &self.base,
            Side::Right => &self.head,
        }
    }
    fn side_mut(&mut self, side: Side) -> &mut HashMap<RepoPath, FileRead> {
        match side {
            Side::Left => &mut self.base,
            Side::Right => &mut self.head,
        }
    }
    /// The limit text for `lens`'s row when it claimed more files than were read.
    pub fn limit(&self, lens: &str) -> Option<String> {
        self.limited
            .iter()
            .find(|(id, _)| id == lens)
            .map(|(_, claimed)| {
                format!("Reads the first {MAX_FILES_PER_LENS} of the {claimed} files it covers.")
            })
    }
    /// Why `request`'s lens cannot list anything, for its row: the first of its files that
    /// could not be read on a side where it exists.
    pub fn problem(&self, snapshot: &Snapshot, request: &Request) -> Option<String> {
        request
            .files
            .iter()
            .filter_map(|id| snapshot.file(id))
            .flat_map(|file| [Side::Left, Side::Right].map(|side| (file, side)))
            .find_map(
                |(file, side)| match self.file(side, side_path(file, side))? {
                    FileRead::Unavailable(reason) => Some(reason.clone()),
                    FileRead::TooLarge => Some(format!(
                        "{} is over the {} MiB cap.",
                        side_path(file, side).display(),
                        MAX_FILE_BYTES / (1024 * 1024)
                    )),
                    FileRead::Text(_) | FileRead::Absent => None,
                },
            )
    }
}

/// Reads both sides of the files in `requests`, at most [`MAX_FILES_PER_LENS`] for each lens.
/// The patch answers where it can; `read` is called for the rest. Cancellation is checked
/// before every read, and a cancelled load returns `None`, so nothing of it is kept.
pub fn load(
    snapshot: &Snapshot,
    requests: &[Request],
    mut read: impl FnMut(&FileChange, Side) -> FileRead,
    cancel: &Cancellation,
) -> Option<Revisions> {
    let mut out = Revisions::default();
    for request in requests {
        if request.files.len() > MAX_FILES_PER_LENS {
            out.limited
                .push((request.lens.clone(), request.files.len()));
        }
        let files = request
            .files
            .iter()
            .take(MAX_FILES_PER_LENS)
            .filter_map(|id| snapshot.file(id));
        for file in files {
            for side in [Side::Left, Side::Right] {
                let path = side_path(file, side);
                if out.side(side).contains_key(path) {
                    continue;
                }
                if cancel.cancelled() {
                    return None;
                }
                let found = from_patch(file, side).unwrap_or_else(|| read(file, side));
                out.side_mut(side).insert(path.clone(), found);
            }
        }
    }
    (!cancel.cancelled()).then_some(out)
}
