PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS snapshots (
 id TEXT PRIMARY KEY NOT NULL,
 title TEXT NOT NULL,
 data TEXT NOT NULL,
 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
-- Unlike hidden reviews, a staged snapshot has never owned a reader or saved marks.
CREATE TABLE IF NOT EXISTS staged_snapshots (
 snapshot_id TEXT PRIMARY KEY NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE
);
-- Resuming changes recency, not the frozen snapshot. Sequence breaks ties within a second.
CREATE TABLE IF NOT EXISTS snapshot_opens (
 sequence INTEGER PRIMARY KEY,
 snapshot_id TEXT UNIQUE NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
 opened_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE VIEW IF NOT EXISTS snapshot_recency AS
 SELECT s.id, s.title, max(s.updated_at, coalesce(o.opened_at, 0)) AS updated_at,
        o.sequence, s.rowid AS saved_order
 FROM snapshots s LEFT JOIN snapshot_opens o ON o.snapshot_id = s.id;
-- Additive metadata for Home's recent/continue list without decompressing snapshot JSON.
CREATE TABLE IF NOT EXISTS snapshot_meta (
 snapshot_id TEXT PRIMARY KEY NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
 file_count INTEGER NOT NULL DEFAULT 0,
 provider TEXT,
 repo_slug TEXT,
 pr_number INTEGER,
 head_oid TEXT,
 local_path TEXT
);
-- Check saved marks against the full patch without decoding it on Home.
CREATE TABLE IF NOT EXISTS snapshot_file_ids (
 snapshot_id TEXT PRIMARY KEY NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
 ids TEXT NOT NULL
);
-- Additive schema: older binaries ignore these rows and still read snapshots.
-- A delayed checks read completes a single installation. Older clients see
-- the incomplete notice in the snapshot. Even their writes invalidate this row.
CREATE TABLE IF NOT EXISTS snapshot_checks (
 snapshot_id TEXT PRIMARY KEY NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
 capture INTEGER NOT NULL,
 data BLOB
);
CREATE TRIGGER IF NOT EXISTS clear_snapshot_checks AFTER UPDATE OF data ON snapshots
BEGIN
 DELETE FROM snapshot_checks WHERE snapshot_id=OLD.id;
END;
CREATE TABLE IF NOT EXISTS snapshot_blame (
 snapshot_id TEXT NOT NULL REFERENCES snapshots(id) ON DELETE CASCADE,
 path TEXT NOT NULL,
 releases_key TEXT NOT NULL,
 data TEXT NOT NULL,
 PRIMARY KEY(snapshot_id, path, releases_key)
);
CREATE TABLE IF NOT EXISTS drafts (
 id TEXT PRIMARY KEY NOT NULL,
 snapshot_id TEXT NOT NULL REFERENCES snapshots(id),
 version INTEGER NOT NULL CHECK(version >= 1),
 data TEXT NOT NULL,
 published INTEGER NOT NULL DEFAULT 0 CHECK(published IN (0,1))
);
CREATE INDEX IF NOT EXISTS drafts_snapshot ON drafts(snapshot_id);
CREATE TABLE IF NOT EXISTS views (
 snapshot_id TEXT PRIMARY KEY REFERENCES snapshots(id),
 revision INTEGER NOT NULL DEFAULT 0,
 data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS outbox (
 id TEXT PRIMARY KEY,
 state TEXT NOT NULL CHECK(state IN ('prepared','in_flight','confirmed','rejected','unknown')),
 data TEXT NOT NULL,
 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE TABLE IF NOT EXISTS hidden_recents (snapshot_id TEXT PRIMARY KEY REFERENCES snapshots(id));
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL);
-- Stale-while-revalidate Home discovery cache (additive; user_version stays 1).
CREATE TABLE IF NOT EXISTS home_cache (
 key TEXT PRIMARY KEY NOT NULL,
 data TEXT NOT NULL,
 updated_at INTEGER NOT NULL DEFAULT (unixepoch())
);
-- Operation order, not callback time, determines the last confirmed head.
CREATE TABLE IF NOT EXISTS github_sends (
 sequence INTEGER PRIMARY KEY,
 operation TEXT UNIQUE NOT NULL REFERENCES outbox(id),
 host TEXT NOT NULL, repository TEXT NOT NULL, pr TEXT NOT NULL, reviewer TEXT NOT NULL,
 ordered INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS github_change ON github_sends(host,repository,pr,reviewer,sequence);
CREATE TABLE IF NOT EXISTS github_completions (
 sequence INTEGER PRIMARY KEY REFERENCES github_sends(sequence),
 head TEXT NOT NULL
);
-- A chain is named by its first Done. Neither events nor links own a session.
CREATE TABLE IF NOT EXISTS local_completions (
 sequence INTEGER PRIMARY KEY,
 chain INTEGER REFERENCES local_completions(sequence),
 head TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS local_chain ON local_completions(coalesce(chain,sequence),sequence);
CREATE TABLE IF NOT EXISTS local_links (
 root BLOB NOT NULL, base TEXT NOT NULL, head TEXT NOT NULL,
 chain INTEGER NOT NULL REFERENCES local_completions(sequence),
 PRIMARY KEY(root,base,head)
);
CREATE INDEX IF NOT EXISTS local_roots ON local_links(root,base,chain);
PRAGMA user_version = 1;
