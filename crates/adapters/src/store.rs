//! SQLite stores durable acknowledgements. One file lock keeps concurrent UI writers apart.
mod draft_index;
mod history;
#[cfg(test)]
mod history_tests;
mod snapshot_rows;
use crate::{AdapterError, Result, provider::valid_review_id};
use diffz_core::{
    domain::*,
    provider::{Cancellation, Opened, RecentSession, ReviewRules, SavedView},
    review::*,
    review_details::{BlameRead, Blamed, PendingChecks, releases_key, reviewed_progress},
};
use draft_index::DraftIndex;
use fs2::FileExt;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

fn verify_snapshot(s: &Snapshot) -> Result<()> {
    if !s.verify_identity() {
        return Err("snapshot identity and its source data do not agree".into());
    }
    Ok(())
}

fn encode_snapshot(s: &Snapshot) -> Result<Vec<u8>> {
    verify_snapshot(s)?;
    // Opening a review waits for this write before the first content frame.
    // Batch serde's small writes without keeping a second, uncompressed snapshot.
    // Level 2 keeps match searching, which matters for repeated row fields.
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(2));
    let mut buffered = std::io::BufWriter::with_capacity(64 * 1024, &mut encoder);
    serde_json::to_writer(&mut buffered, s)?;
    // Drain the buffer without forcing a zlib sync flush before finish.
    buffered.into_inner().map_err(|e| e.into_error())?;
    Ok(encoder.finish()?)
}

/// Extracts the repository root from `git:"/path/to/repo":...` origins produced by `LocalGit`.
fn local_path_from_origin(origin: &str) -> Option<String> {
    let rest = origin.strip_prefix("git:")?;
    let mut chars = rest.char_indices();
    if !matches!(chars.next(), Some((_, '"'))) {
        return None;
    }
    let mut escaped = false;
    let mut end_quote = None;
    for (idx, ch) in chars {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            end_quote = Some(idx);
            break;
        }
    }
    let end = end_quote?;
    serde_json::from_str::<String>(&rest[..=end]).ok()
}
const KEEP_RECENT: usize = 50;

enum SnapshotWrite<'a> {
    Save,
    Stage(Option<&'a SavedView>, &'a Cancellation),
    Install(&'a Cancellation),
}

// Access only while holding the connection lock. Neither the previous draft
// body nor a second copy of the frozen snapshot stays in memory.
#[derive(Default)]
struct DraftValidation {
    draft: Option<DraftId>,
    index: Option<DraftIndex>,
    changes: u64,
    data_version: i64,
}

pub struct Store {
    validation: Mutex<DraftValidation>,
    conn: Mutex<Connection>,
    _lock: File,
    pub directory: PathBuf,
}
impl Drop for Store {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self._lock);
    }
}
pub(crate) fn private_file(path: &Path) -> Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    Ok(o.open(path)?)
}
/// Whether a live `Store` holds the writer lock of `dir`. Probing holds the lock for an instant,
/// so a `Store::open` racing the probe can fail as if another instance were running.
pub fn in_use(dir: &Path) -> Result<bool> {
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW);
    }
    let lock = match o.open(dir.join("writer.lock")) {
        Ok(lock) => lock,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if lock.try_lock_exclusive().is_err() {
        return Ok(true);
    }
    FileExt::unlock(&lock)?;
    Ok(false)
}
/// Creates the state directory `dir`, readable only by its owner.
pub(crate) fn private_dir(dir: &Path) -> Result<()> {
    if dir.exists() && dir.symlink_metadata()?.file_type().is_symlink() {
        return Err("state directory cannot be symlinked".into());
    }
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}
impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        private_dir(dir)?;
        let lock = private_file(&dir.join("writer.lock"))?;
        lock.try_lock_exclusive().map_err(|_| {
            AdapterError::Message("another diffz instance is using this state directory".into())
        })?;
        let db = dir.join("review.sqlite3");
        drop(private_file(&db)?);
        let mut c = Connection::open(&db)?;
        c.busy_timeout(Duration::from_secs(2))?;
        c.pragma_update(None, "foreign_keys", "ON")?;
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "synchronous", "FULL")?;
        let v: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if v > 1 {
            return Err("the draft database is newer; downgrading is not supported".into());
        }
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(include_str!("schema.sql"))?;
        history::migrate(&tx)?;
        tx.commit()?;
        let s = Self {
            validation: Mutex::default(),
            conn: Mutex::new(c),
            _lock: lock,
            directory: dir.to_path_buf(),
        };
        s.recover_inflight()?;
        s.prune(KEEP_RECENT)?;
        Ok(s)
    }
    pub fn prune(&self, keep: usize) -> Result<usize> {
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("DROP TABLE IF EXISTS temp.doomed")?;
        tx.execute(
            "CREATE TEMP TABLE doomed AS SELECT id FROM snapshots s
             WHERE id NOT IN (SELECT id FROM snapshot_recency
                              WHERE id NOT IN (SELECT snapshot_id FROM staged_snapshots)
                              ORDER BY updated_at DESC, sequence DESC, saved_order DESC LIMIT ?1)
             AND NOT EXISTS (SELECT 1 FROM drafts d WHERE d.snapshot_id = s.id AND d.published = 0)
             AND id NOT IN (SELECT json_extract(data, '$.prepared.snapshot') FROM outbox
                            WHERE state IN ('prepared', 'in_flight', 'unknown'))",
            [keep as i64],
        )?;
        tx.execute_batch(
            "DELETE FROM drafts WHERE snapshot_id IN temp.doomed;
             DELETE FROM views WHERE snapshot_id IN temp.doomed;
             DELETE FROM hidden_recents WHERE snapshot_id IN temp.doomed;
             DELETE FROM snapshot_meta WHERE snapshot_id IN temp.doomed;",
        )?;
        let removed = tx.execute("DELETE FROM snapshots WHERE id IN temp.doomed", [])?;
        tx.execute_batch("DROP TABLE temp.doomed")?;
        tx.commit()?;
        let free: i64 = c.query_row(
            "SELECT freelist_count * page_size FROM pragma_freelist_count, pragma_page_size",
            [],
            |r| r.get(0),
        )?;
        if free > 4 << 20 {
            c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM;")?;
        }
        Ok(removed)
    }
    fn db(&self) -> Result<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| "draft store lock was poisoned".into())
    }
    fn validation(&self) -> Result<std::sync::MutexGuard<'_, DraftValidation>> {
        self.validation
            .lock()
            .map_err(|_| "draft validation lock was poisoned".into())
    }

    // Bind the index to the transaction that verified its source. Publish
    // only after a successful commit, still under the connection lock.
    fn commit_snapshot(
        &self,
        tx: rusqlite::Transaction<'_>,
        index: Option<DraftIndex>,
    ) -> Result<()> {
        let data_version = tx.pragma_query_value(None, "data_version", |r| r.get(0))?;
        let changes = tx.total_changes();
        let mut validation = self.validation()?;
        tx.commit()?;
        *validation = DraftValidation {
            index,
            changes,
            data_version,
            draft: None,
        };
        Ok(())
    }

    // Promotion and view saves change recency or marks, never patch data.
    // Carry a current index across these writes without reviving a stale one.
    fn commit_view(&self, tx: rusqlite::Transaction<'_>, before: u64) -> Result<()> {
        let mut validation = self.validation()?;
        let changes = tx.total_changes();
        tx.commit()?;
        if validation.changes == before {
            validation.changes = changes;
        }
        Ok(())
    }

    pub fn put_snapshot(&self, s: &Snapshot) -> Result<()> {
        self.write_snapshot(s, SnapshotWrite::Save)
    }
    pub(crate) fn stage_snapshot(
        &self,
        s: &Snapshot,
        initial: Option<&SavedView>,
        cancel: &Cancellation,
    ) -> Result<()> {
        if cancel.cancelled() {
            return Err("Opening cancelled.".into());
        }
        // An installed snapshot keeps its metadata until the new reader
        // takes ownership. Avoid compressing a value we would discard.
        let installed: bool = self.db()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM snapshots s WHERE s.id=?1 AND NOT EXISTS
                (SELECT 1 FROM staged_snapshots WHERE snapshot_id=s.id))",
            [&s.id.0],
            |row| row.get(0),
        )?;
        if installed {
            verify_snapshot(s)?;
            if cancel.cancelled() {
                return Err("Opening cancelled.".into());
            }
            return Ok(());
        }
        // Recheck inside the transaction after encoding outside the lock.
        self.write_snapshot(s, SnapshotWrite::Stage(initial, cancel))
    }
    pub(crate) fn install_snapshot(&self, s: &Snapshot) -> Result<()> {
        // A new snapshot already has its metadata. Only a revisit needs to replace it.
        if Self::staged(&*self.db()?, &s.id)? {
            self.show_recent(&s.id)
        } else {
            self.open_snapshot(s, &Cancellation::default())
        }
    }
    pub(crate) fn open_snapshot(&self, s: &Snapshot, cancel: &Cancellation) -> Result<()> {
        self.write_snapshot(s, SnapshotWrite::Install(cancel))
    }
    fn staged(c: &Connection, id: &SnapshotId) -> Result<bool> {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM staged_snapshots WHERE snapshot_id=?1)",
            [&id.0],
            |row| row.get(0),
        )?)
    }
    /// A refresh can replace a saved snapshot's metadata, never create a session or seed a view.
    pub(crate) fn refresh_snapshot(&self, s: &Snapshot, cancel: &Cancellation) -> Result<()> {
        let data = encode_snapshot(s)?;
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if cancel.cancelled() {
            return Err("Refresh cancelled.".into());
        }
        if tx.execute(
            "UPDATE snapshots SET title=?2,data=?3 WHERE id=?1",
            params![s.id.0, s.title, data],
        )? != 1
        {
            return Err("The saved snapshot is no longer available.".into());
        }
        // Release numbering can change even when the patch is identical.
        tx.execute("DELETE FROM snapshot_blame WHERE snapshot_id=?1", [&s.id.0])?;
        if cancel.cancelled() {
            return Err("Refresh cancelled.".into());
        }
        tx.commit()?;
        Ok(())
    }
    fn write_snapshot(&self, s: &Snapshot, write: SnapshotWrite<'_>) -> Result<()> {
        // Check before encoding. A completion during serialization can be
        // saved twice, but a pending capture can never lose its reservation.
        let pending = s
            .overview
            .pending_checks
            .as_ref()
            .filter(|p| p.get().is_none());
        // Encoding a large patch must not hold up settings and other readers of the store.
        let data = encode_snapshot(s)?;
        let index = DraftIndex::new(s);
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Even a session without a view owns its metadata. An interrupted first open,
        // however, can be restaged with the marks from the latest acceptance.
        if let SnapshotWrite::Stage(_, cancel) = write {
            if cancel.cancelled() {
                return Err("Opening cancelled.".into());
            }
            if Self::staged(&tx, &s.id)? {
                tx.execute("DELETE FROM views WHERE snapshot_id=?1", [&s.id.0])?;
            } else if tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM snapshots WHERE id=?1)",
                [&s.id.0],
                |row| row.get::<_, bool>(0),
            )? {
                return Ok(());
            }
        }
        tx.execute("DELETE FROM snapshot_blame WHERE snapshot_id=?1", [&s.id.0])?;
        tx.execute("INSERT INTO snapshots(id,title,data) VALUES(?1,?2,?3) ON CONFLICT(id) DO UPDATE SET title=excluded.title,data=excluded.data",params![s.id.0,s.title,data])?;
        if let Some(pending) = pending {
            tx.execute(
                "INSERT INTO snapshot_checks(snapshot_id,capture) VALUES(?1,?2)",
                params![s.id.0, pending.capture_id()],
            )?;
        }
        if let SnapshotWrite::Stage(initial, _) = write {
            tx.execute(
                "INSERT OR IGNORE INTO staged_snapshots VALUES(?1)",
                [&s.id.0],
            )?;
            if let Some(view) = initial {
                tx.execute(
                    "INSERT INTO views(snapshot_id,revision,data) VALUES(?1,?2,?3)",
                    params![
                        s.id.0,
                        view.revision.min(i64::MAX as u64) as i64,
                        serde_json::to_string(view)?
                    ],
                )?;
            }
        } else if matches!(write, SnapshotWrite::Install(_)) {
            Self::record_open(&tx, &s.id)?;
        }
        Self::index_files(&tx, s)?;
        let file_count = s.patch.files.len() as i64;
        let (provider, repo_slug, pr_number, head_oid, local_path) = match &s.remote {
            Some(r) => (
                Some(r.provider.as_str().to_string()),
                Some(format!("{}/{}", r.repository.owner, r.repository.name)),
                (r.pr > 0).then_some(r.pr as i64),
                Some(r.head.clone()),
                None,
            ),
            None => (None, None, None, None, local_path_from_origin(&s.origin)),
        };
        tx.execute(
            "INSERT INTO snapshot_meta(snapshot_id,file_count,provider,repo_slug,pr_number,head_oid,local_path)
             VALUES(?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(snapshot_id) DO UPDATE SET
               file_count=excluded.file_count,
               provider=excluded.provider,
               repo_slug=excluded.repo_slug,
               pr_number=excluded.pr_number,
               head_oid=excluded.head_oid,
               local_path=excluded.local_path",
            params![
                s.id.0,
                file_count,
                provider,
                repo_slug,
                pr_number,
                head_oid,
                local_path
            ],
        )?;
        if let SnapshotWrite::Install(cancel) = write
            && cancel.cancelled()
        {
            return Err("Opening cancelled.".into());
        }
        self.commit_snapshot(tx, index)
    }
    fn index_files(c: &Connection, s: &Snapshot) -> Result<()> {
        let ids: Vec<_> = s.patch.files.iter().map(|f| &f.id.0).collect();
        c.execute(
            "INSERT OR IGNORE INTO snapshot_file_ids(snapshot_id,ids) VALUES(?1,?2)",
            params![s.id.0, serde_json::to_string(&ids)?],
        )?;
        Ok(())
    }
    /// Writes only successful blame reads. The release key prevents a late write from an old
    /// compare from being applied when a refresh changes release numbering under the same id.
    pub fn save_blame(&self, id: &SnapshotId, key: &str, found: &BlameRead) -> Result<()> {
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (path, ranges) in found {
            let Some(ranges) = ranges else { continue };
            let data = serde_json::to_string(ranges)?;
            tx.execute(
                "INSERT INTO snapshot_blame(snapshot_id,path,releases_key,data) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(snapshot_id,path,releases_key) DO UPDATE SET data=excluded.data",
                params![id.0, path, key, data],
            )?;
        }
        tx.execute(
            "UPDATE snapshots SET updated_at=unixepoch() WHERE id=?1",
            [&id.0],
        )?;
        tx.commit()?;
        Ok(())
    }
    /// Update only the result reserved by this install. A newer capture,
    /// full refresh or prune makes the late completion a no-op.
    pub(crate) fn save_checks(&self, id: &SnapshotId, pending: &PendingChecks) -> Result<()> {
        let result = pending.get().ok_or("Checks have not finished")?;
        let data = serde_json::to_vec(&(&result.checks, result.check_collection, &result.notices))?;
        self.db()?.execute(
            "UPDATE snapshot_checks SET data=?3 WHERE snapshot_id=?1 AND capture=?2 AND data IS NULL",
            params![id.0, pending.capture_id(), data],
        )?;
        Ok(())
    }

    fn read_snapshot(c: &Connection, id: &SnapshotId) -> Result<Snapshot> {
        let raw: rusqlite::types::Value =
            c.query_row("SELECT data FROM snapshots WHERE id=?1", [&id.0], |r| {
                r.get(0)
            })?;
        let mut snapshot = Self::decode_snapshot(id, raw, u64::MAX)?;
        let mut statement = c.prepare_cached(
            "SELECT data FROM snapshot_checks WHERE snapshot_id=?1 AND data IS NOT NULL",
        )?;
        let mut rows = statement.query([&id.0])?;
        if let Some(row) = rows.next()? {
            let overview = &mut snapshot.overview;
            (overview.checks, overview.check_collection, overview.notices) =
                serde_json::from_slice(row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?)?;
        }
        Ok(snapshot)
    }
    fn decode_snapshot(
        id: &SnapshotId,
        raw: rusqlite::types::Value,
        max_json: u64,
    ) -> Result<Snapshot> {
        let s: Snapshot = match raw {
            rusqlite::types::Value::Text(json) => serde_json::from_str(&json)?,
            rusqlite::types::Value::Blob(packed) => {
                if max_json == u64::MAX
                    && packed.len() >= 32 * 1024
                    && let Some(s) = snapshot_rows::decode(&packed)
                {
                    s
                } else {
                    use std::io::Read;
                    let mut json = Vec::with_capacity(packed.len() * 8);
                    flate2::read::ZlibDecoder::new(packed.as_slice())
                        .take(max_json.saturating_add(1))
                        .read_to_end(&mut json)?;
                    if json.len() as u64 > max_json {
                        return Err("saved snapshot exceeds the reopen limit".into());
                    }
                    serde_json::from_slice(&json)?
                }
            }
            _ => return Err("saved snapshot has an unknown encoding".into()),
        };
        if &s.id != id || !s.verify_identity() {
            return Err("saved snapshot integrity check failed".into());
        }
        Ok(s)
    }
    /// Try one recent review as a hint. The caller still verifies the live PR and viewer.
    pub(crate) fn github_reopen(&self, slug: &str, pr: u64) -> Result<Option<Snapshot>> {
        let Ok(pr) = i64::try_from(pr) else {
            return Ok(None);
        };
        let candidate = self
            .db()?
            .query_row(
                "SELECT id, data FROM snapshots
             WHERE id = (
                SELECT s.id FROM snapshot_recency s
                JOIN snapshot_meta m ON m.snapshot_id = s.id
                WHERE m.provider = ?1 AND m.repo_slug = ?2 COLLATE NOCASE AND m.pr_number = ?3
                AND m.file_count BETWEEN 1 AND 100
                AND s.id NOT IN (SELECT snapshot_id FROM hidden_recents)
                AND s.id NOT IN (SELECT snapshot_id FROM staged_snapshots)
                ORDER BY s.updated_at DESC, s.sequence DESC, s.saved_order DESC LIMIT 1
             ) AND octet_length(data) <= ?4",
                params![ProviderId::GITHUB.as_str(), slug, pr, 1 << 20],
                |r| Ok((SnapshotId(r.get(0)?), r.get(1)?)),
            )
            .optional()?;
        // Release the store lock before inflating the patch. A damaged or oversized
        // snapshot is a miss and must not prevent a fresh read.
        Ok(candidate.and_then(|(id, raw)| Self::decode_snapshot(&id, raw, 8 << 20).ok()))
    }
    pub fn snapshot(&self, id: &SnapshotId) -> Result<Snapshot> {
        let mut c = self.db()?;
        let tx = c.transaction()?;
        let s = Self::snapshot_with_blame(&tx, id)?;
        self.commit_snapshot(tx, DraftIndex::new(&s))?;
        Ok(s)
    }

    fn snapshot_with_blame(c: &Connection, id: &SnapshotId) -> Result<Snapshot> {
        let mut s = Self::read_snapshot(c, id)?;
        let key = releases_key(&s.overview.releases);
        let mut q = c.prepare(
            "SELECT path,data FROM snapshot_blame WHERE snapshot_id=?1 AND releases_key=?2",
        )?;
        let rows = q.query_map(params![id.0, key], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (path, data) = row?;
            s.overview
                .blame
                .insert(path, Some(serde_json::from_str::<Vec<Blamed>>(&data)?));
        }
        Ok(s)
    }
    fn validate_location(c: &Connection, index: Option<&DraftIndex>, d: &Draft) -> Result<()> {
        if index.is_some_and(|index| index.covers(d)) {
            return Ok(());
        }
        let s = Self::snapshot_with_blame(c, &d.snapshot)?;
        let f = s.file(&d.file).ok_or("draft file is absent")?;
        if !d.is_file_level() && !f.eligible(d.side, d.start_line, d.line) {
            return Err("the draft range does not exist in the frozen patch".into());
        }
        Ok(())
    }
    pub fn save_draft(&self, mut d: Draft) -> Result<u64> {
        if d.version == 0 || d.version > i64::MAX as u64 || d.body.len() > 1024 * 1024 {
            return Err("draft metadata fails version or size checks".into());
        }
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let old: Option<String> = tx
            .query_row("SELECT data FROM drafts WHERE id=?1", [&d.id.0], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(old) = &old {
            let p: Draft = serde_json::from_str(old)?;
            if p.id != d.id
                || p.file_level != d.file_level
                || p.snapshot != d.snapshot
                || p.file != d.file
                || p.side != d.side
                || p.start_line != d.start_line
                || p.line != d.line
                || p.published
            {
                return Err(
                    "a draft's source identity and published state cannot be rewritten".into(),
                );
            }
            if p.version > d.version {
                return Err("the draft write is stale; the newer text remains stored".into());
            }
            if p.version == d.version && p.body != d.body {
                return Err("draft text differs for the existing version".into());
            }
        }
        if d.published {
            return Err("only confirmed outbox evidence may mark a draft published".into());
        }
        // Take the writer lock before checking either counter. total_changes
        // covers writes on this connection, data_version commits by others.
        // A miss validates the frozen source in this same transaction.
        let data_version: i64 = tx.pragma_query_value(None, "data_version", |r| r.get(0))?;
        let mut validation = self.validation()?;
        if validation.changes != tx.total_changes() || validation.data_version != data_version {
            *validation = DraftValidation::default();
        }
        let hit = old.is_some() && validation.draft.as_ref() == Some(&d.id);
        if !hit {
            Self::validate_location(&tx, validation.index.as_ref(), &d)?;
        }
        d.saved_version = d.version;
        let raw = serde_json::to_string(&d)?;
        tx.execute("INSERT INTO drafts(id,snapshot_id,version,data,published) VALUES(?1,?2,?3,?4,0) ON CONFLICT(id) DO UPDATE SET version=excluded.version,data=excluded.data",params![d.id.0,d.snapshot.0,d.version as i64,raw])?;
        Self::keep_session(&tx, &d.snapshot)?;
        tx.commit()?;
        validation.draft = Some(d.id);
        validation.changes = c.total_changes();
        validation.data_version = data_version;
        Ok(d.version)
    }
    pub fn discard_draft(&self, id: &DraftId, version: u64) -> Result<()> {
        let changed = self.db()?.execute(
            "DELETE FROM drafts WHERE id=?1 AND version=?2 AND published=0",
            params![id.0, version as i64],
        )?;
        if changed != 1 {
            return Err("the draft changed, is published, or no longer exists".into());
        }
        Ok(())
    }
    pub fn drafts(&self, id: &SnapshotId) -> Result<Vec<Draft>> {
        let c = self.db()?;
        let mut q = c.prepare("SELECT data FROM drafts WHERE snapshot_id=?1 ORDER BY id")?;
        let raws = q
            .query_map([&id.0], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        raws.into_iter()
            .map(|s| Ok(serde_json::from_str(&s)?))
            .collect()
    }
    pub fn save_view(&self, id: &SnapshotId, v: &SavedView) -> Result<()> {
        let mut c = self.db()?;
        let tx = c.transaction()?;
        let before = tx.total_changes();
        tx.execute("INSERT INTO views(snapshot_id,revision,data) VALUES(?1,?2,?3) ON CONFLICT(snapshot_id) DO UPDATE SET revision=excluded.revision,data=excluded.data WHERE excluded.revision >= views.revision",params![id.0,v.revision.min(i64::MAX as u64) as i64,serde_json::to_string(v)?])?;
        Self::keep_session(&tx, id)?;
        self.commit_view(tx, before)
    }
    pub fn view(&self, id: &SnapshotId) -> Result<SavedView> {
        let raw: Option<String> = self
            .db()?
            .query_row(
                "SELECT data FROM views WHERE snapshot_id=?1",
                [&id.0],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match raw {
            Some(s) => serde_json::from_str(&s)?,
            None => SavedView::default(),
        })
    }
    pub fn settings(&self) -> Result<diffz_core::domain::Settings> {
        let raw: Option<String> = self
            .db()?
            .query_row("SELECT data FROM settings WHERE key='reader'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(match raw {
            Some(s) => serde_json::from_str(&s)?,
            None => Default::default(),
        })
    }
    pub fn save_settings(&self, s: &diffz_core::domain::Settings) -> Result<()> {
        self.db()?.execute(
            "INSERT INTO settings(key,data) VALUES('reader',?1) ON CONFLICT(key) DO UPDATE SET data=excluded.data",
            params![serde_json::to_string(s)?],
        )?;
        Ok(())
    }
    pub fn home_cache(&self) -> Result<diffz_core::home::HomeCache> {
        let raw: Option<String> = self
            .db()?
            .query_row("SELECT data FROM home_cache WHERE key='default'", [], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }
    pub fn save_home_cache(&self, cache: &diffz_core::home::HomeCache) -> Result<()> {
        self.db()?.execute(
            "INSERT INTO home_cache(key,data,updated_at) VALUES('default',?1,unixepoch())
             ON CONFLICT(key) DO UPDATE SET data=excluded.data,updated_at=unixepoch()",
            params![serde_json::to_string(cache)?],
        )?;
        Ok(())
    }
    pub fn save_repo_prs_cache(
        &self,
        key: &str,
        prs: Vec<diffz_core::home::RemotePrSummary>,
    ) -> Result<()> {
        let mut cache = self.home_cache()?;
        cache.repo_prs.insert(key.to_string(), prs);
        self.save_home_cache(&cache)
    }
    pub fn opened(&self, id: &SnapshotId) -> Result<Opened> {
        let opened = Opened {
            snapshot: self.snapshot(id)?,
            drafts: self.drafts(id)?,
            view: self.view(id)?,
        };
        self.show_recent(id)?;
        Ok(opened)
    }
    pub fn show_recent(&self, id: &SnapshotId) -> Result<()> {
        self.show_recent_unless_cancelled(id, &Cancellation::default())
    }
    pub(crate) fn show_recent_unless_cancelled(
        &self,
        id: &SnapshotId,
        cancel: &Cancellation,
    ) -> Result<()> {
        let mut c = self.db()?;
        let tx = c.transaction()?;
        let before = tx.total_changes();
        Self::record_open(&tx, id)?;
        // The write can wait for SQLite after the snapshot has already loaded.
        if cancel.cancelled() {
            return Err("Opening cancelled.".into());
        }
        self.commit_view(tx, before)
    }
    // An acknowledged edit belongs to an installed reader even if its ordered
    // recency write failed. Never prune or reseed that session as a preview.
    fn keep_session(tx: &rusqlite::Transaction<'_>, id: &SnapshotId) -> Result<()> {
        tx.execute("DELETE FROM staged_snapshots WHERE snapshot_id=?1", [&id.0])?;
        Ok(())
    }
    fn record_open(tx: &rusqlite::Transaction<'_>, id: &SnapshotId) -> Result<()> {
        Self::keep_session(tx, id)?;
        tx.execute("DELETE FROM hidden_recents WHERE snapshot_id=?1", [&id.0])?;
        // Replacing this small row assigns a fresh sequence even when the timestamp ties.
        tx.execute(
            "INSERT OR REPLACE INTO snapshot_opens(snapshot_id) VALUES(?1)",
            [&id.0],
        )?;
        Ok(())
    }
    pub fn hide_recent(&self, id: Option<&SnapshotId>) -> Result<()> {
        if let Some(id) = id {
            self.db()?.execute(
                "INSERT OR IGNORE INTO hidden_recents SELECT id FROM snapshots WHERE id=?1",
                [&id.0],
            )?;
        } else {
            self.db()?.execute(
                "INSERT OR IGNORE INTO hidden_recents SELECT id FROM snapshots",
                [],
            )?;
        }
        Ok(())
    }
    pub fn recent(&self) -> Result<Vec<RecentSession>> {
        let c = self.db()?;
        let mut q = c.prepare(
            "SELECT
                s.id,
                s.title,
                s.updated_at,
                (SELECT COUNT(*) FROM drafts d WHERE d.snapshot_id = s.id AND d.published = 0),
                v.data,
                COALESCE(m.file_count, 0),
                m.provider,
                m.repo_slug,
                m.pr_number,
                m.head_oid,
                m.local_path,
                f.ids
             FROM snapshot_recency s
             LEFT JOIN snapshot_meta m ON m.snapshot_id = s.id
             LEFT JOIN views v ON v.snapshot_id = s.id
             LEFT JOIN snapshot_file_ids f ON f.snapshot_id = v.snapshot_id AND m.file_count IS NOT NULL
             WHERE s.id NOT IN (SELECT snapshot_id FROM hidden_recents)
             AND s.id NOT IN (SELECT snapshot_id FROM staged_snapshots)
             ORDER BY s.updated_at DESC, s.sequence DESC, s.saved_order DESC
             LIMIT 30",
        )?;
        let mut missing = Vec::new();
        let mut sessions = Vec::new();
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let view_raw: Option<String> = r.get(4)?;
            let draft_count = r.get::<_, i64>(3)?.max(0) as usize;
            let total = r.get::<_, i64>(5)?.max(0) as usize;
            let view = view_raw.and_then(|raw| serde_json::from_str::<SavedView>(&raw).ok());
            let (reviewed_files, total_files) = match view {
                Some(view) if total > 0 && view.preferences.viewed.values().any(|&v| v) => {
                    let viewed = view.preferences.viewed;
                    match r.get::<_, Option<String>>(11)? {
                        Some(raw) => serde_json::from_str::<Vec<String>>(&raw)
                            .map_or((0, total), |ids| reviewed_progress(&viewed, &ids)),
                        None => {
                            missing.push((sessions.len(), viewed));
                            (0, total)
                        }
                    }
                }
                _ => (0, total),
            };
            let provider = r.get::<_, Option<String>>(6)?.map(ProviderId::new);
            let pr_number = r
                .get::<_, Option<i64>>(8)?
                .and_then(|n| u64::try_from(n).ok())
                .filter(|&n| n > 0);
            let local_path = r.get::<_, Option<String>>(10)?.map(PathBuf::from);
            sessions.push(RecentSession {
                id: SnapshotId(r.get(0)?),
                title: r.get(1)?,
                updated_at: r.get(2)?,
                draft_count,
                reviewed_files,
                total_files,
                provider,
                repo_slug: r.get(7)?,
                pr_number,
                head_oid: r.get(9)?,
                local_path,
            });
        }
        // Only a legacy session with true marks needs its patch. An unreadable patch
        // cannot confirm any marks and must not hide the other reviews on Home.
        for (index, viewed) in missing {
            let session = &mut sessions[index];
            if let Ok(snapshot) = Self::read_snapshot(&c, &session.id) {
                Self::index_files(&c, &snapshot)?;
                (session.reviewed_files, session.total_files) =
                    reviewed_progress(&viewed, snapshot.patch.files.iter().map(|f| &f.id.0));
            }
        }
        Ok(sessions)
    }
    pub fn insert_prepared(
        &self,
        p: &PreparedReview,
        rules: &dyn ReviewRules,
    ) -> Result<OutboxEntry> {
        self.insert_prepared_with_phase(p, rules, None)
    }
    pub fn insert_prepared_with_phase(
        &self,
        p: &PreparedReview,
        rules: &dyn ReviewRules,
        phase: Option<OutboxPhase>,
    ) -> Result<OutboxEntry> {
        if !p.verify(rules) {
            return Err("prepared review fingerprint mismatch".into());
        }
        if p.target.provider == ProviderId::ENTIRE
            && p.verdict == Verdict::Comment
            && p.comments.is_empty()
            && p.summary.trim().is_empty()
        {
            return Err("an empty Entire review cannot enter the outbox".into());
        }
        if let Some(phase) = &phase {
            match phase {
                OutboxPhase::Review {
                    started: Some(_), ..
                } => return Err("prepared review cannot start with a checkpoint".into()),
                OutboxPhase::Approval { request }
                    if request.payload.trim().is_empty()
                        || request.expected_head_sha.trim().is_empty() =>
                {
                    return Err("prepared approval requires a payload and expected head".into());
                }
                _ => {}
            }
        }
        let e = OutboxEntry {
            prepared: p.clone(),
            state: OutboxState::Prepared,
            baseline_review_ids: vec![],
            remote_id: None,
            phase,
            diagnostic: None,
        };
        self.db()?.execute(
            "INSERT INTO outbox(id,state,data) VALUES(?1,'prepared',?2)",
            params![p.id.0, serde_json::to_string(&e)?],
        )?;
        Ok(e)
    }
    pub fn outbox(&self) -> Result<Vec<OutboxEntry>> {
        let c = self.db()?;
        let mut q = c.prepare("SELECT data FROM outbox ORDER BY updated_at DESC")?;
        let raws = q
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        raws.into_iter()
            .map(|s| Ok(serde_json::from_str(&s)?))
            .collect()
    }
    pub fn operation(&self, id: &OperationId) -> Result<OutboxEntry> {
        let raw: String =
            self.db()?
                .query_row("SELECT data FROM outbox WHERE id=?1", [&id.0], |r| r.get(0))?;
        Ok(serde_json::from_str(&raw)?)
    }
    /// Durably checkpoint provider progress without reserving another send.
    pub fn update_outbox_phase(
        &self,
        p: &PreparedReview,
        next: OutboxPhase,
        rules: &dyn ReviewRules,
    ) -> Result<OutboxEntry> {
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw: String = tx.query_row(
            "SELECT data FROM outbox WHERE id=?1 AND state='in_flight'",
            [&p.id.0],
            |r| r.get(0),
        )?;
        let mut entry: OutboxEntry = serde_json::from_str(&raw)?;
        if entry.prepared.id != p.id
            || entry.prepared.fingerprint != p.fingerprint
            || !p.verify(rules)
            || !entry.prepared.verify(rules)
        {
            return Err("outbox payload changed after preview".into());
        }
        if entry.state != OutboxState::InFlight
            || !entry
                .phase
                .as_ref()
                .is_some_and(|phase| phase.can_advance_to(&next))
        {
            return Err("invalid outbox phase transition".into());
        }
        entry.phase = Some(next);
        tx.execute(
            "UPDATE outbox SET data=?1,updated_at=unixepoch() WHERE id=?2",
            params![serde_json::to_string(&entry)?, p.id.0],
        )?;
        tx.commit()?;
        Ok(entry)
    }
    pub fn transition(&self, e: &OutboxEntry, rules: &dyn ReviewRules) -> Result<()> {
        if e.prepared.target.provider == ProviderId::ENTIRE && e.state == OutboxState::Confirmed {
            return Err("Entire confirmation requires a verified outbox result".into());
        }
        if e.prepared.target.provider.is_github() && e.state == OutboxState::Confirmed {
            return Err("GitHub confirmation requires a verified outbox result".into());
        }
        self.write_transition(e, Some(rules))
    }
    /// Only the outbox has matched the provider response and comments to the payload.
    pub(crate) fn record_outcome(&self, e: &OutboxEntry, rules: &dyn ReviewRules) -> Result<()> {
        self.write_transition(e, Some(rules))
    }
    /// Skips re-verification; only for moves that leave the stored review byte-identical.
    fn write_transition(&self, e: &OutboxEntry, rules: Option<&dyn ReviewRules>) -> Result<()> {
        let mut c = self.db()?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let raw: String = tx.query_row(
            "SELECT data FROM outbox WHERE id=?1",
            [&e.prepared.id.0],
            |r| r.get(0),
        )?;
        let old: OutboxEntry = serde_json::from_str(&raw)?;
        if old.prepared.id != e.prepared.id
            || old.prepared.fingerprint != e.prepared.fingerprint
            || old.phase != e.phase
            || rules.is_some_and(|r| !e.prepared.verify(r))
        {
            return Err("outbox payload changed after preview".into());
        }
        if !old.state.can_transition(e.state) {
            return Err(format!("bad outbox move {:?} → {:?}", old.state, e.state).into());
        }
        let provider = &e.prepared.target.provider;
        // A second outbox handle must not slip between the preflight reads
        // and the first write. Claim the Change inside the same transaction.
        if *provider == ProviderId::ENTIRE && e.state == OutboxState::InFlight {
            let mut q =
                tx.prepare("SELECT data FROM outbox WHERE state IN ('in_flight','unknown')")?;
            for raw in q.query_map([], |row| row.get::<_, String>(0))? {
                let other: OutboxEntry = serde_json::from_str(&raw?)?;
                if crate::outbox::same_target(&other.prepared.target, &e.prepared.target) {
                    return Err("this Change has an unresolved operation".into());
                }
            }
        }
        if rules.is_some()
            && (e
                .remote_id
                .iter()
                .chain(&e.baseline_review_ids)
                .any(|id| !valid_review_id(provider, id))
                || (old.state != OutboxState::Prepared
                    && old.baseline_review_ids != e.baseline_review_ids))
        {
            return Err("invalid remote review ID or changed baseline".into());
        }
        tx.execute(
            "UPDATE outbox SET state=?1,data=?2,updated_at=unixepoch() WHERE id=?3",
            params![e.state.as_str(), serde_json::to_string(e)?, e.prepared.id.0],
        )?;
        history::transition(&tx, e)?;
        if e.state == OutboxState::Confirmed {
            let id = e
                .remote_id
                .as_ref()
                .ok_or("the confirmed review lacks its remote evidence ID")?;
            if e.prepared.target.provider.is_github()
                && (old.remote_id.as_ref().is_some_and(|known| known != id)
                    || old.baseline_review_ids.contains(id))
            {
                return Err("the remote evidence ID does not match this send".into());
            }
            for comment in &e.prepared.comments {
                let data: Option<String> = tx
                    .query_row(
                        "SELECT data FROM drafts WHERE id=?1",
                        [&comment.draft.0],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(data) = data {
                    let mut d: Draft = serde_json::from_str(&data)?;
                    if d.version == comment.version && d.body == comment.body {
                        d.published = true;
                        tx.execute(
                            "UPDATE drafts SET published=1,data=?1 WHERE id=?2",
                            params![serde_json::to_string(&d)?, d.id.0],
                        )?;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
    fn recover_inflight(&self) -> Result<()> {
        for mut e in self.outbox()? {
            if e.state == OutboxState::InFlight {
                e.state = OutboxState::UnknownOutcome;
                e.diagnostic=Some("the process stopped after sending became possible; reconcile before submitting again".into());
                self.write_transition(&e, None)?;
            }
        }
        Ok(())
    }
}

#[test]
fn github_reopen_tries_only_the_latest_visible_candidate_and_bounds_decoding() {
    use diffz_core::patch::{ParseLimits, parse_patch};
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let review = |head: &str| {
        let remote = serde_json::from_value(serde_json::json!({
            "repository": {"host":"github.com", "id":5, "owner":"Demo", "name":"Repo"},
            "pr":7, "account":"viewer", "target_tip":"a".repeat(40),
            "comparison_base":"a".repeat(40), "head":head.repeat(40),
            "open":true, "pending_review":false
        }))
        .unwrap();
        let patch = parse_patch(
            b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n",
            ParseLimits::default(),
        )
        .unwrap();
        Snapshot::new("Review".into(), patch, Some(remote), vec![])
    };
    let older = review("b");
    let mut newer = review("c");
    let candidate = || store.github_reopen("demo/repo", 7).unwrap().map(|s| s.id);
    store.put_snapshot(&older).unwrap();
    store
        .stage_snapshot(&newer, None, &Cancellation::default())
        .unwrap();
    assert_eq!(candidate(), Some(older.id.clone()));
    store.install_snapshot(&newer).unwrap();
    assert_eq!(candidate(), Some(newer.id.clone()));
    store.hide_recent(Some(&newer.id)).unwrap();
    assert_eq!(candidate(), Some(older.id));
    store.show_recent(&newer.id).unwrap();
    newer.title = "x".repeat(8 << 20);
    store.put_snapshot(&newer).unwrap();
    assert_eq!(candidate(), None);
    assert_eq!(store.snapshot(&newer.id).unwrap().title.len(), 8 << 20);
}

#[test]
fn cancelling_while_sqlite_is_busy_rolls_back_visibility_and_order() {
    use std::time::Instant;

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let patch = diffz_core::patch::PatchReport { files: vec![] };
    let snapshot = Snapshot::new("Saved".into(), patch, None, vec![]);
    let id = &snapshot.id;
    store.put_snapshot(&snapshot).unwrap();
    store.hide_recent(Some(id)).unwrap();
    let writer = Connection::open(dir.path().join("review.sqlite3")).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let cancel = Cancellation::default();
    std::thread::scope(|scope| {
        let attempt = scope.spawn(|| store.show_recent_unless_cancelled(id, &cancel));
        // Only the promotion takes the store mutex. Wait for it rather than sleeping.
        let deadline = Instant::now() + Duration::from_secs(1);
        while store.conn.try_lock().is_ok() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        cancel.cancel();
        writer.execute_batch("ROLLBACK").unwrap();
        assert!(attempt.join().unwrap().is_err());
    });
    assert!(store.recent().unwrap().is_empty());
    let opens: i64 = writer
        .query_row("SELECT COUNT(*) FROM snapshot_opens", [], |r| r.get(0))
        .unwrap();
    assert_eq!(opens, 0);
}

#[test]
fn late_checks_survive_restart_without_writing_the_snapshot_again() {
    use diffz_core::{
        patch::{ParseLimits, parse_patch},
        review_details::{CheckCollection, Overview, ReviewNotice},
    };
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let patch = parse_patch(
        b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n",
        ParseLimits::default(),
    )
    .unwrap();
    let mut snapshot = Snapshot::new("Review".into(), patch, None, vec![]);
    let result = Overview {
        checks: vec![diffz_core::review_details::Check {
            name: "Build".into(),
            status: "queued".into(),
            kind: "Check".into(),
            conclusion: None,
            url: None,
        }],
        check_collection: Some(CheckCollection::Incomplete),
        notices: vec![ReviewNotice::Error("One page failed".into())],
        ..Default::default()
    };
    let first = Arc::new(PendingChecks::default());
    let second = Arc::new(PendingChecks::default());
    for pending in [&first, &second] {
        snapshot.overview = Overview {
            pending_checks: Some(pending.clone()),
            description: Some("Keep this".into()),
            check_collection: Some(CheckCollection::Incomplete),
            notices: vec![ReviewNotice::Fact("Loading".into())],
            ..Default::default()
        };
        store.install_snapshot(&snapshot).unwrap();
    }
    let id = &snapshot.id;
    let order = || {
        store
            .db()
            .unwrap()
            .query_row(
                "SELECT sequence FROM snapshot_opens WHERE snapshot_id=?1",
                [&id.0],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
    };
    let sequence = order();
    store
        .db()
        .unwrap()
        .execute_batch(
            "CREATE TEMP TRIGGER forbid_rewrite BEFORE UPDATE ON snapshots
         BEGIN SELECT RAISE(ABORT, 'unexpected snapshot update'); END;",
        )
        .unwrap();
    first.finish(Overview::default());
    store.save_checks(id, &first).unwrap();
    assert_eq!(store.snapshot(id).unwrap().overview.notices.len(), 1);
    second.finish(result.clone());
    store.save_checks(id, &second).unwrap();
    assert_eq!(order(), sequence);
    drop(store);

    let store = Store::open(dir.path()).unwrap();
    let saved = store.snapshot(id).unwrap().overview;
    assert_eq!(saved.checks, result.checks);
    assert!(!saved.checks.is_empty());
    assert_eq!(saved.description.as_deref(), Some("Keep this"));
    assert_eq!(saved.check_collection, Some(CheckCollection::Incomplete));
    assert!(matches!(saved.notices.as_slice(), [ReviewNotice::Error(_)]));
    snapshot.overview = Overview::default();
    store
        .refresh_snapshot(&snapshot, &Cancellation::default())
        .unwrap();
    store.save_checks(id, &second).unwrap();
    let refreshed = store.snapshot(id).unwrap().overview;
    assert!(refreshed.checks.is_empty() && refreshed.notices.is_empty());
}
