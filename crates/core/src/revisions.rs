//! Whole files at the two sides of a review, for lenses that parse files rather than hunks.
//!
//! Contents are read once per open review on a background task and kept in memory only. A
//! lens's file half reads them through [`RevisionFiles`] and does no I/O of its own.
use crate::{
    domain::{FileId, RepoPath, Side, Snapshot},
    patch::{ChangeKind, ContentKind, FileChange, RowKind},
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
#[derive(Clone, PartialEq, Eq)]
pub enum BlobRead {
    Bytes(Vec<u8>),
    /// Over the cap the caller gave, with a known file size.
    TooLarge {
        bytes: u64,
    },
    /// The file does not exist on this side: an added file has no base, a deleted file no head.
    Missing,
    Unavailable(String),
    Cancelled,
}

impl std::fmt::Debug for BlobRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bytes(bytes) => write!(f, "Bytes({} bytes)", bytes.len()),
            Self::TooLarge { bytes } => f.debug_struct("TooLarge").field("bytes", bytes).finish(),
            Self::Missing => f.write_str("Missing"),
            Self::Unavailable(reason) => f.debug_tuple("Unavailable").field(reason).finish(),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// Only a PR freezes both the base used for its diff and the head under a PR identity.
/// Keep this cheap: the reader checks it on each frame. The adapter verifies the snapshot.
pub fn github_image<'a>(
    snapshot: &Snapshot,
    file: &'a FileChange,
) -> Option<&'a crate::patch::ImageProof> {
    let target = snapshot.remote.as_ref()?;
    let proof = file.image_proof.as_ref()?;
    let commit = |id: &str| {
        matches!(id.len(), 40 | 64)
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && id.bytes().any(|b| b != b'0')
    };
    (snapshot.local.is_none()
        && target.provider.is_github()
        && target.pr != 0
        && target.repository.id != 0
        && !target.account.is_empty()
        && target.compare.is_none()
        && target.entire.is_none()
        && commit(&target.comparison_base)
        && commit(&target.head)
        && proof.matches(&snapshot.id, &file.id)
        // A truncation still has an earlier version. An empty addition or
        // deletion has nothing to preview on either side.
        && !(file.kind == ChangeKind::Added && file.is_empty_on(Side::Right))
        && !(file.kind == ChangeKind::Deleted && file.is_empty_on(Side::Left))
        && github_image_entry(file))
    .then_some(proof)
}

/// Check before attaching listing evidence and again when reopening a snapshot.
pub fn github_image_entry(file: &FileChange) -> bool {
    file.content != ContentKind::Submodule
        && file.hunks.is_empty()
        && !file
            .metadata
            .iter()
            .any(|l| l.ends_with(crate::patch::OMITTED_TEXT))
        && [file.old_mode.as_deref(), file.new_mode.as_deref()]
            .into_iter()
            .flatten()
            .all(|m| matches!(m, "100644" | "100755"))
        && file
            .path()
            .utf8()
            .ok()
            .and_then(crate::media::format_from_path)
            .is_some()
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
    if file.image_proof.is_some()
        && file.content == ContentKind::Text
        && !(whole && file.is_empty_on(side))
    {
        // A header-only candidate is neither a complete empty file nor a proven text path.
        return Some(FileRead::Unavailable(
            "The patch has no text for this image candidate.".into(),
        ));
    }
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
        [] if file.is_empty_on(side) => return Some(FileRead::Text("".into())),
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
    for row in hunk.rows.iter() {
        text.push_str(row.text());
        text.push_str(std::str::from_utf8(row.ending.bytes()).unwrap_or_default());
    }
    if text.len() > MAX_FILE_BYTES {
        return Some(FileRead::TooLarge);
    }
    Some(FileRead::Text(text.into()))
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
    /// Reuse files only within the same installed snapshot. Apply the cap
    /// before subtracting cached entries to avoid widening a partial claim.
    pub fn missing(&self, snapshot: &Snapshot, requests: &[Request]) -> Vec<Request> {
        requests
            .iter()
            .filter_map(|request| {
                let files: Vec<_> = request
                    .files
                    .iter()
                    .take(MAX_FILES_PER_LENS)
                    .filter(|id| {
                        snapshot.file(id).is_some_and(|file| {
                            [Side::Left, Side::Right]
                                .into_iter()
                                .any(|side| self.file(side, side_path(file, side)).is_none())
                        })
                    })
                    .cloned()
                    .collect();
                (!files.is_empty()).then(|| Request {
                    lens: request.lens.clone(),
                    files,
                })
            })
            .collect()
    }
    pub fn combine(&mut self, loaded: Self, requests: &[Request]) {
        self.base.extend(loaded.base);
        self.head.extend(loaded.head);
        self.limited = requests
            .iter()
            .filter(|r| r.files.len() > MAX_FILES_PER_LENS)
            .map(|r| (r.lens.clone(), r.files.len()))
            .collect();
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
    load_batch(
        snapshot,
        requests,
        |pending| {
            pending
                .iter()
                .take_while(|_| !cancel.cancelled())
                .map(|&(file, side)| read(file, side))
                .collect()
        },
        cancel,
    )
}

/// Collect only sides the patch cannot supply. The reader returns one result per
/// side in request order, checking cancellation between reads.
pub fn load_batch(
    snapshot: &Snapshot,
    requests: &[Request],
    read: impl FnOnce(&[(&FileChange, Side)]) -> Vec<FileRead>,
    cancel: &Cancellation,
) -> Option<Revisions> {
    let mut out = Revisions::default();
    let mut pending = Vec::new();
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
                let found = from_patch(file, side).unwrap_or_else(|| {
                    pending.push((file, side));
                    // Reserve the path so overlapping claims read it only once.
                    FileRead::Absent
                });
                out.side_mut(side).insert(path.clone(), found);
            }
        }
    }
    if !pending.is_empty() && !cancel.cancelled() {
        let results = read(&pending);
        if results.len() != pending.len() {
            return None;
        }
        for ((file, side), found) in pending.into_iter().zip(results) {
            out.side_mut(side)
                .insert(side_path(file, side).clone(), found);
        }
    }
    (!cancel.cancelled()).then_some(out)
}
