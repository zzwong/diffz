//! Source identity stays fixed and carries no UI, filesystem, network, clock, or credential state.
use crate::patch::PatchReport;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use thiserror::Error;

macro_rules! identity {
    ($name:ident) => {
        #[derive(
            Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub String);
    };
}
identity!(SnapshotId);
identity!(FileId);
identity!(DraftId);
identity!(OperationId);

pub fn digest(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        digest_part(&mut h, p);
    }
    finish_digest(h)
}

fn digest_part(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u64).to_le_bytes());
    h.update(bytes);
}

mod identity;
use identity::digest_json_part;
pub(crate) use identity::serialize_rows;

fn finish_digest(h: Sha256) -> String {
    let mut hex = String::with_capacity(64);
    for byte in h.finalize() {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        hex.push(DIGITS[(byte >> 4) as usize] as char);
        hex.push(DIGITS[(byte & 15) as usize] as char);
    }
    hex
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    Left,
    Right,
}
impl Side {
    /// The form the hosting APIs and the saved outbox take. It never changes.
    pub fn api(self) -> &'static str {
        match self {
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
        }
    }
    /// The word an interface label uses.
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }
    /// Where a comment or selection sits, as an interface says it: "Right · line 12" or
    /// "Right · lines 12–14".
    pub fn span(self, start: u32, end: u32) -> String {
        if start == end {
            format!("{} · line {start}", self.label())
        } else {
            format!("{} · lines {start}–{end}", self.label())
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineEnding {
    Lf,
    CrLf,
    None,
}
impl LineEnding {
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Self::Lf => b"\n",
            Self::CrLf => b"\r\n",
            Self::None => b"",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::None => "No newline at end of file",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLine {
    pub content: Range<usize>,
    pub ending: LineEnding,
}
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum SourceError {
    #[error("source bytes are not UTF-8; binary/raw content remains undecoded")]
    InvalidUtf8,
    #[error("source is over 32 MiB; every byte remains accounted for")]
    TooLarge,
    #[error("logical line count exceeds 1,000,000")]
    TooManyLines,
    #[error("coordinate lies outside the source or splits a UTF-8 code point")]
    InvalidCoordinate,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "Vec<u8>", into = "Vec<u8>")]
pub struct SourceDocument {
    raw: String,
    lines: Vec<SourceLine>,
}
impl TryFrom<Vec<u8>> for SourceDocument {
    type Error = SourceError;
    fn try_from(v: Vec<u8>) -> Result<Self, Self::Error> {
        Self::from_utf8(v)
    }
}
impl From<SourceDocument> for Vec<u8> {
    fn from(d: SourceDocument) -> Self {
        d.raw.into_bytes()
    }
}
impl SourceDocument {
    pub fn from_utf8(bytes: Vec<u8>) -> Result<Self, SourceError> {
        if bytes.len() > 32 * 1024 * 1024 {
            return Err(SourceError::TooLarge);
        }
        let raw = String::from_utf8(bytes).map_err(|_| SourceError::InvalidUtf8)?;
        let mut lines = Vec::new();
        let mut start = 0;
        for (i, b) in raw.bytes().enumerate() {
            if b == b'\n' {
                let cr = i > start && raw.as_bytes()[i - 1] == b'\r';
                lines.push(SourceLine {
                    content: start..if cr { i - 1 } else { i },
                    ending: if cr { LineEnding::CrLf } else { LineEnding::Lf },
                });
                start = i + 1;
                if lines.len() > 1_000_000 {
                    return Err(SourceError::TooManyLines);
                }
            }
        }
        if start < raw.len() {
            lines.push(SourceLine {
                content: start..raw.len(),
                ending: LineEnding::None,
            });
        }
        if lines.len() > 1_000_000 {
            return Err(SourceError::TooManyLines);
        }
        Ok(Self { raw, lines })
    }
    pub fn raw_bytes(&self) -> &[u8] {
        self.raw.as_bytes()
    }
    pub fn lines(&self) -> &[SourceLine] {
        &self.lines
    }
    pub fn line_text(&self, line: u32) -> Option<&str> {
        self.lines
            .get(line.checked_sub(1)? as usize)
            .map(|l| &self.raw[l.content.clone()])
    }
    pub fn offset(&self, line: u32, column: usize) -> Result<usize, SourceError> {
        let l = self
            .lines
            .get(line.checked_sub(1).ok_or(SourceError::InvalidCoordinate)? as usize)
            .ok_or(SourceError::InvalidCoordinate)?;
        if column > l.content.len() || !self.raw.is_char_boundary(l.content.start + column) {
            return Err(SourceError::InvalidCoordinate);
        }
        Ok(l.content.start + column)
    }
}
/// A Git path, kept as raw bytes because Git permits paths that are not UTF-8.
///
/// Serialized as a string when the bytes are UTF-8 and as a byte array otherwise.
/// Deserialization takes either form, so data stored as byte arrays still loads.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RepoPath(Vec<u8>);
thread_local! {
    static SOURCE_IDENTITY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub(crate) fn serializing_identity() -> bool {
    SOURCE_IDENTITY.get()
}
/// Keep the original byte-array paths and omit supplemental listing evidence from source IDs.
fn with_identity_encoding<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            SOURCE_IDENTITY.set(self.0);
        }
    }
    let _restore = Restore(SOURCE_IDENTITY.replace(true));
    f()
}
impl Serialize for RepoPath {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match std::str::from_utf8(&self.0) {
            Ok(text) if !serializing_identity() => serializer.serialize_str(text),
            _ => self.0.serialize(serializer),
        }
    }
}
impl<'de> Deserialize<'de> for RepoPath {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PathVisitor;
        impl<'de> serde::de::Visitor<'de> for PathVisitor {
            type Value = RepoPath;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a repository path as a string or an array of bytes")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<RepoPath, E> {
                RepoPath::new(v.as_bytes().to_vec()).map_err(E::custom)
            }
            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<RepoPath, E> {
                RepoPath::new(v.to_vec()).map_err(E::custom)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<RepoPath, A::Error> {
                let mut bytes = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(4096));
                while let Some(b) = seq.next_element::<u8>()? {
                    bytes.push(b);
                }
                RepoPath::new(bytes).map_err(serde::de::Error::custom)
            }
        }
        deserializer.deserialize_any(PathVisitor)
    }
}
impl TryFrom<Vec<u8>> for RepoPath {
    type Error = String;
    fn try_from(v: Vec<u8>) -> Result<Self, String> {
        Self::new(v)
    }
}
impl From<RepoPath> for Vec<u8> {
    fn from(v: RepoPath) -> Self {
        v.0
    }
}
impl RepoPath {
    pub fn new(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.is_empty()
            || bytes.contains(&0)
            || bytes.starts_with(b"/")
            || bytes
                .split(|b| *b == b'/')
                .any(|p| p.is_empty() || p == b"." || p == b"..")
        {
            return Err("invalid relative repository path".into());
        }
        Ok(Self(bytes))
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn utf8(&self) -> Result<&str, String> {
        std::str::from_utf8(&self.0).map_err(|_| "GitHub requires a UTF-8 path".into())
    }
    pub fn display(&self) -> String {
        match std::str::from_utf8(&self.0) {
            Ok(s) => s
                .chars()
                .flat_map(|c| {
                    if c.is_control() {
                        c.escape_default().collect::<Vec<_>>()
                    } else {
                        vec![c]
                    }
                })
                .collect(),
            Err(_) => self
                .0
                .iter()
                .map(|b| {
                    if b.is_ascii_graphic() || *b == b' ' {
                        (*b as char).to_string()
                    } else {
                        format!("\\x{b:02x}")
                    }
                })
                .collect(),
        }
    }
    /// Quoted paths use Git's C syntax. Spaces stay literal in unquoted paths.
    pub fn from_git_token(v: &[u8]) -> Result<Self, String> {
        if !v.starts_with(b"\"") {
            return Self::new(v.to_vec());
        }
        if v.len() < 2 || v.last() != Some(&b'"') {
            return Err("unterminated quoted path".into());
        }
        let mut out = Vec::new();
        let mut i = 1;
        while i < v.len() - 1 {
            let b = v[i];
            i += 1;
            if b == b'"' {
                return Err("unescaped quote in path".into());
            }
            if b != b'\\' {
                out.push(b);
                continue;
            }
            if i >= v.len() - 1 {
                return Err("trailing path escape".into());
            }
            let c = v[i];
            i += 1;
            match c {
                b'0'..=b'7' => {
                    let mut n = (c - b'0') as u16;
                    let mut used = 1;
                    while used < 3 && i < v.len() - 1 && (b'0'..=b'7').contains(&v[i]) {
                        n = n * 8 + (v[i] - b'0') as u16;
                        i += 1;
                        used += 1
                    }
                    if n > 255 {
                        return Err("octal path escape is larger than one byte".into());
                    }
                    out.push(n as u8)
                }
                b'a' => out.push(7),
                b'b' => out.push(8),
                b't' => out.push(9),
                b'n' => out.push(10),
                b'v' => out.push(11),
                b'f' => out.push(12),
                b'r' => out.push(13),
                b'\\' | b'"' => out.push(c),
                _ => return Err("invalid Git path escape".into()),
            }
        }
        Self::new(out)
    }
    pub fn without_side(self) -> Result<Self, String> {
        if self.0.starts_with(b"a/") || self.0.starts_with(b"b/") {
            Self::new(self.0[2..].to_vec())
        } else {
            Ok(self)
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePoint {
    pub snapshot: SnapshotId,
    pub file: FileId,
    pub side: Side,
    pub line: u32,
    pub byte_column: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceSelection {
    pub start: SourcePoint,
    pub end: SourcePoint,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryKey {
    pub host: String,
    pub id: u64,
    pub owner: String,
    pub name: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProviderId(Cow<'static, str>);
impl ProviderId {
    pub const GITHUB: ProviderId = ProviderId(Cow::Borrowed("GitHub"));
    pub const GITLAB: ProviderId = ProviderId(Cow::Borrowed("GitLab"));
    pub const ENTIRE: ProviderId = ProviderId(Cow::Borrowed("Entire"));
    pub fn new(id: impl Into<String>) -> Self {
        Self(Cow::Owned(id.into()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn is_github(&self) -> bool {
        *self == Self::GITHUB
    }
    /// GitHub keeps the original tag so existing snapshot ids stay valid.
    fn identity_tag(&self) -> Vec<u8> {
        if self.is_github() {
            b"snapshot-v1".to_vec()
        } else {
            format!("snapshot-{}-v1", self.0.to_ascii_lowercase()).into_bytes()
        }
    }
}
impl Default for ProviderId {
    fn default() -> Self {
        Self::GITHUB
    }
}
impl std::fmt::Display for ProviderId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
/// The two refs of a compare as written in its URL; the commits they resolved to sit in `RemoteTarget`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareRefs {
    pub base: String,
    pub head: String,
    /// The two-dot form: `head` against `base` itself, not against their merge base.
    pub direct: bool,
}
impl CompareRefs {
    /// `base...head`, or `base..head` for a direct compare.
    pub fn label(&self) -> String {
        let dots = if self.direct { ".." } else { "..." };
        format!("{}{dots}{}", self.base, self.head)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteTarget {
    #[serde(default, skip_serializing_if = "ProviderId::is_github")]
    pub provider: ProviderId,
    pub repository: RepositoryKey,
    pub account: String,
    pub pr: u64,
    pub target_tip: String,
    pub comparison_base: String,
    pub head: String,
    pub open: bool,
    #[serde(default)]
    pub draft: bool,
    /// Closed because it was merged, which is not the same as closed and abandoned.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merged: bool,
    pub pending_review: bool,
    /// Set for a compare, which has no PR number (`pr` is 0) and is read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compare: Option<CompareRefs>,
    /// Entire uses opaque repository and Change IDs. These must never be coerced into
    /// the numeric GitHub/GitLab identity fields. Missing in all older snapshots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entire: Option<EntireTarget>,
}
/// The exact repository placement and Change captured from Entire's directory and API.
/// No credentials are stored here; `api_origin` is revalidated before every source read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntireTarget {
    pub forge: String,
    pub repository_id: String,
    pub placement_id: String,
    pub change_id: String,
    pub api_origin: String,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_trail_id: Option<String>,
}
/// Compare only complete Git object IDs. Provider IDs and abbreviated hashes
/// are not evidence that a comment belongs to this comparison.
pub fn same_object_id(a: &str, b: &str) -> bool {
    matches!(a.len(), 40 | 64)
        && a.bytes().all(|b| b.is_ascii_hexdigit())
        && a.eq_ignore_ascii_case(b)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitlabRefs {
    pub base_sha: String,
    pub start_sha: String,
    /// The other half of a position can disambiguate a copy, or contradict
    /// a seemingly valid path or line. Older saves only have the chosen side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_line: Option<u32>,
    /// On the left, other_line can come from the range end alone. Only an
    /// explicit new_line on the opening position can anchor a suggestion.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub position_has_new_line: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_start_line: Option<u32>,
    /// A removal followed by an addition has no same-side span to show.
    /// Retain the actual start separately so reopening can still verify it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_start_line: Option<u32>,
    /// On changed rows the absent side can be zero or a running counter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_code: Option<String>,
}

impl GitlabRefs {
    pub(crate) fn matches_code(path: &[u8], row: crate::patch::RowRef<'_>, code: &str) -> bool {
        let Some((hash, lines)) = code.split_once('_') else {
            return false;
        };
        let Some((old, new)) = lines.split_once('_') else {
            return false;
        };
        // Normalize only a decimal counter on the absent side. Context
        // must match the entire code, including both source coordinates.
        let counter = |s: &str| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u32>().is_ok();
        let expected = Self::code(path, row);
        match row.kind {
            crate::patch::RowKind::Added => counter(old) && format!("{hash}_0_{new}") == expected,
            crate::patch::RowKind::Removed => counter(new) && format!("{hash}_{old}_0") == expected,
            crate::patch::RowKind::Context => code == expected,
        }
    }

    /// GitLab uses the listed path even on an old-side range of a rename.
    pub fn code(path: &[u8], row: crate::patch::RowRef<'_>) -> String {
        use sha1::{Digest, Sha1};
        let hash = Sha1::digest(path)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        format!(
            "{hash}_{}_{}",
            row.old_line().unwrap_or(0),
            row.new_line().unwrap_or(0)
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadComment {
    pub id: u64,
    pub root_id: u64,
    pub path: String,
    pub side: Option<Side>,
    pub line: Option<u32>,
    pub start_line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_side: Option<Side>,
    /// The head alone does not identify a GitLab comparison. Older snapshots
    /// lack these refs and can still show the discussion, but not its code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gitlab_refs: Option<GitlabRefs>,
    /// Explicit provider anchor. Older snapshots leave this unset and use location inference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_level: Option<bool>,
    pub body: String,
    pub author: String,
    pub commit_id: String,
    /// Creation timestamp from the provider, RFC 3339. Snapshots made before this field existed leave it empty.
    #[serde(default)]
    pub created_at: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: SnapshotId,
    pub title: String,
    pub origin: String,
    pub patch: PatchReport,
    pub remote: Option<RemoteTarget>,
    pub comments: Vec<ThreadComment>,
    #[serde(
        default,
        serialize_with = "crate::review_details::Overview::serialize_snapshot"
    )]
    pub overview: crate::review_details::Overview,
    /// Provider patch/file listing may be incomplete; full blobs are not promised.
    pub warnings: Vec<String>,
    /// Where a local review was captured, so its files can be read again after a resume.
    /// Outside the identity: the origin already names the root, and older saves lack this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<LocalRepository>,
    /// For a local compare, a convenience copy of the full head bound into `origin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_head: Option<String>,
}
/// How a local review was captured, which decides where its head side is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocalCapture {
    Compare,
    Staged,
    WorkingTree,
    Changes,
}
impl LocalCapture {
    pub fn reads_worktree(self) -> bool {
        matches!(self, Self::WorkingTree | Self::Changes)
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalRepository {
    #[serde(with = "os_path")]
    pub root: std::path::PathBuf,
    pub capture: LocalCapture,
    /// The base commit, if the base side came from a commit. Git records no
    /// object ID for a file whose content is the same on both sides, such as a pure rename or a
    /// mode change, so that file's blob is looked up in this commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}
/// A path as a string when it is UTF-8 and as raw bytes otherwise, so a Unix path that is not
/// UTF-8 still saves. serde's own `PathBuf` form refuses such paths.
mod os_path {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::path::{Path, PathBuf};
    pub fn serialize<S: Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
        if let Some(text) = path.to_str() {
            return s.serialize_str(text);
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            serde::Serialize::serialize(path.as_os_str().as_bytes(), s)
        }
        #[cfg(not(unix))]
        Err(serde::ser::Error::custom("the path is not UTF-8"))
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Form {
        Text(String),
        Bytes(Vec<u8>),
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
        match Form::deserialize(d)? {
            Form::Text(text) => Ok(PathBuf::from(text)),
            #[cfg(unix)]
            Form::Bytes(bytes) => {
                use std::os::unix::ffi::OsStringExt;
                Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
            }
            #[cfg(not(unix))]
            Form::Bytes(bytes) => String::from_utf8(bytes)
                .map(PathBuf::from)
                .map_err(|_| <D::Error as serde::de::Error>::custom("the path is not UTF-8")),
        }
    }
}
impl Snapshot {
    pub fn new(
        title: String,
        patch: PatchReport,
        remote: Option<RemoteTarget>,
        comments: Vec<ThreadComment>,
    ) -> Self {
        Self::with_origin(title, patch, remote, comments, "patch-bytes".into())
    }
    pub fn with_origin(
        title: String,
        patch: PatchReport,
        remote: Option<RemoteTarget>,
        comments: Vec<ThreadComment>,
        origin: String,
    ) -> Self {
        let id = Self::identity(&patch, remote.as_ref(), &origin);
        Self {
            id,
            title,
            origin,
            patch,
            remote,
            comments,
            overview: Default::default(),
            warnings: vec![],
            local: None,
            local_head: None,
        }
    }
    fn identity(patch: &PatchReport, remote: Option<&RemoteTarget>, origin: &str) -> SnapshotId {
        // Identity input leaves out title changes, pending status, comment data, and account display.
        // Paths keep their original byte-array encoding here so existing snapshot IDs stay valid.
        let tag = remote.map_or_else(
            || ProviderId::GITHUB.identity_tag(),
            |r| r.provider.identity_tag(),
        );
        let mut h = Sha256::new();
        digest_part(&mut h, &tag);
        let remote_source = remote.map(|r| {
            (
                &r.repository,
                r.pr,
                &r.target_tip,
                &r.comparison_base,
                &r.head,
                &r.account,
            )
        });
        digest_json_part(&mut h, origin, patch, &remote_source);
        // Preserve all pre-Entire snapshot IDs and review fingerprints byte for byte.
        // Entire's opaque identities are independently bound, even if a stored origin
        // or a numeric placeholder is reused or edited.
        if let Some(r) = remote.filter(|r| r.provider == ProviderId::ENTIRE) {
            let entire = serde_json::to_vec(&r.entire)
                .expect("serializing only string source identity data");
            digest_part(&mut h, &entire);
        }
        SnapshotId(finish_digest(h))
    }
    pub fn verify_identity(&self) -> bool {
        self.matches_patch(&self.patch)
    }
    pub fn matches_patch(&self, patch: &PatchReport) -> bool {
        self.id == Self::identity(patch, self.remote.as_ref(), &self.origin)
    }
    pub fn file(&self, id: &FileId) -> Option<&crate::patch::FileChange> {
        self.patch.files.iter().find(|f| &f.id == id)
    }
    pub fn validate_point(&self, p: &SourcePoint) -> Result<crate::patch::RowRef<'_>, String> {
        if self.id != p.snapshot {
            return Err("source point comes from a different snapshot".into());
        }
        let r = self
            .file(&p.file)
            .and_then(|f| f.line(p.side, p.line))
            .ok_or("source line is not loaded")?;
        if !r.text().is_char_boundary(p.byte_column) {
            return Err("invalid UTF-8 source column".into());
        }
        Ok(r)
    }
    pub fn copy_selection(&self, s: &SourceSelection) -> Result<String, String> {
        if s.start.snapshot != s.end.snapshot
            || s.start.file != s.end.file
            || s.start.side != s.end.side
        {
            return Err("selection spans multiple files, snapshots, or sides".into());
        }
        self.validate_point(&s.start)?;
        self.validate_point(&s.end)?;
        let (a, b) = if (s.start.line, s.start.byte_column) <= (s.end.line, s.end.byte_column) {
            (&s.start, &s.end)
        } else {
            (&s.end, &s.start)
        };
        let file = self.file(&a.file).ok_or("missing file")?;
        let mut out = String::new();
        for n in a.line..=b.line {
            let row = file
                .line(a.side, n)
                .ok_or("selection includes unloaded context; choose a smaller range")?;
            let lo = if n == a.line { a.byte_column } else { 0 };
            let hi = if n == b.line {
                b.byte_column
            } else {
                row.text().len()
            };
            out.push_str(row.text().get(lo..hi).ok_or("invalid source selection")?);
            if n != b.line {
                out.push_str(std::str::from_utf8(row.ending.bytes()).expect("ASCII line ending"));
            }
        }
        Ok(out)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub id: DraftId,
    pub snapshot: SnapshotId,
    pub file: FileId,
    pub side: Side,
    pub start_line: u32,
    pub line: u32,
    /// A draft whose comment covers the whole file, not one source line.
    /// The side is always [`Side::Right`], and start_line is zero and line is zero.
    /// Validation checks only that the path exists in the snapshot,
    /// and skips the bounds check for line and source point.
    #[serde(default)]
    pub file_level: bool,
    pub body: String,
    pub version: u64,
    pub saved_version: u64,
    pub published: bool,
}
impl Draft {
    pub fn is_saved(&self) -> bool {
        self.version == self.saved_version
    }
    pub fn is_file_level(&self) -> bool {
        self.file_level
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Preferences {
    pub viewed: BTreeMap<String, bool>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub changed_since_review: BTreeSet<FileId>,
}
/// When the file tree uses the artwork's own colours instead of a mask.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileIconColor {
    Always,
    Never,
    #[default]
    #[serde(other)]
    Selected,
}

/// The saved choice, independent of the desktop's reduced-motion preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    Natural,
    Off,
    #[default]
    #[serde(other)]
    Snappy,
}

/// Review-wide options for wrapping, text size, layout, and appearance.
/// The state directory stores these settings once rather than with each snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub split: bool,
    /// A value of `None` lets the file type decide (`presentation::default_wrap`).
    pub wrap: Option<bool>,
    pub font_size: f32,
    pub dark: bool,
    /// A theme selector: a name inside the theme dirs, a path, or the string `"current"`. `None` means built-in.
    pub theme: Option<String>,
    pub file_icon_color: FileIconColor,
    pub motion: Motion,
    /// Show Markdown prose in paired rendered blocks, not raw source lines.
    pub rich: bool,
    /// Experimental: flag words that differ inside each changed rich-diff block.
    pub rich_inline: bool,
    /// Reusable Markdown snippets for review comments, kept in the local state directory.
    pub saved_replies: Vec<SavedReply>,
    /// Git Home layout, saved repos, and launch preferences.
    pub home: crate::home::HomeSettings,
    /// IDs of lenses whose marks are not shown. Their patch half still runs.
    pub lenses_off: BTreeSet<String>,
    pub generated_paths: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedReply {
    pub title: String,
    pub body: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            split: false,
            wrap: None,
            font_size: 14.0,
            dark: true,
            theme: None,
            file_icon_color: FileIconColor::default(),
            motion: Motion::default(),
            rich: true,
            rich_inline: false,
            saved_replies: Vec::new(),
            home: Default::default(),
            lenses_off: BTreeSet::new(),
            generated_paths: vec![],
        }
    }
}

#[cfg(test)]
mod side_tests {
    use super::Side;

    #[test]
    fn the_label_is_sentence_case_and_the_api_form_is_unchanged() {
        assert_eq!(Side::Left.label(), "Left");
        assert_eq!(Side::Right.label(), "Right");
        assert_eq!(Side::Left.api(), "LEFT");
        assert_eq!(Side::Right.api(), "RIGHT");
    }

    #[test]
    fn a_span_says_line_or_lines() {
        assert_eq!(Side::Right.span(1021, 1021), "Right · line 1021");
        assert_eq!(Side::Left.span(3, 5), "Left · lines 3–5");
    }
}

#[cfg(test)]
mod digest_tests {
    use super::*;
    use crate::patch::PatchRow;

    #[test]
    fn streamed_identity_matches_length_prefixed_json() {
        for n in [0, 1, 65_536] {
            let patch = PatchReport { files: vec![] };
            let value = ("é\n\"".repeat(n), &patch, vec![1, 2, 3]);
            let bytes = serde_json::to_vec(&value).unwrap();
            let mut h = Sha256::new();
            digest_part(&mut h, b"tag");
            digest_json_part(&mut h, &value.0, &patch, &value.2);
            digest_part(&mut h, b"suffix");
            assert_eq!(finish_digest(h), digest(&[b"tag", &bytes, b"suffix"]));
        }
    }

    #[test]
    fn row_encoding_matches_derived_json() {
        use crate::patch::{ParseLimits, RowKind, parse_patch};
        let mut patch = parse_patch(
            b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-a\n+b\n",
            ParseLimits::default(),
        )
        .unwrap();
        let file = &mut patch.files[0];
        // Both encodings use byte arrays for non-UTF-8 paths.
        file.old_path = None;
        file.new_path = Some(RepoPath::new(vec![0xff]).unwrap());
        let mut empty = file.hunks[0].clone();
        empty.rows.make_mut().clear();
        file.hunks.push(empty.clone());
        for (i, n) in [0, 1, 9, 10, 99, 100, 999_999, u32::MAX]
            .into_iter()
            .enumerate()
        {
            empty.rows.make_mut().push(PatchRow::new(
                Some(n),
                Some(n),
                match i {
                    0 => "".into(),
                    1 => "λ\r\n\t\"\\\u{0}\u{1f}".into(),
                    2 => "😀".repeat(65_537).into(),
                    _ => "text".into(),
                },
                [LineEnding::None, LineEnding::Lf, LineEnding::CrLf][i % 3],
                RowKind::Context,
            ));
        }
        file.hunks.push(empty);
        patch.files.push(patch.files[0].clone());
        patch.files[1].hunks.reverse();
        let value = ("origin", &patch, "remote");
        let bytes = serde_json::to_vec(&value).unwrap();
        let mut h = Sha256::new();
        digest_part(&mut h, b"tag");
        digest_json_part(&mut h, value.0, &patch, &value.2);
        digest_part(&mut h, b"suffix");
        assert_eq!(finish_digest(h), digest(&[b"tag", &bytes, b"suffix"]));
        assert_eq!(serde_json::to_vec(&value).unwrap(), bytes);
    }

    #[test]
    fn stable_identity_encoding() {
        assert_eq!(
            super::digest(&[b"file-v1", b"", b"docs/guide.md"]),
            "20cc8afbde14bc9cc262bf7b9303cbe9180fd2997f6f7b5c43b19741d3a2de84"
        );
    }
}
