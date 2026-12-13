use super::*;
use crate::{github::scope::GithubKey, local_git::scope::LocalPins};
use diffz_core::scope::{Completion, LocalAction, LocalOptions, Oid};
use rusqlite::Transaction;

fn reserve(tx: &Transaction<'_>, operation: &str, key: &GithubKey, ordered: bool) -> Result<()> {
    tx.execute(
        "INSERT INTO github_sends(operation,host,repository,pr,reviewer,ordered) VALUES(?,?,?,?,?,?)",
        params![operation, key.host, key.repository.to_string(), key.pr.to_string(), key.reviewer, ordered],
    )?;
    Ok(())
}

/// A legacy confirmation is a barrier, not a dated event. Only a single outstanding
/// operation with no competing history has a knowable position before all new sends.
pub(super) fn migrate(tx: &Transaction<'_>) -> Result<()> {
    let mut q = tx.prepare(
        "SELECT id,data FROM outbox WHERE state IN ('in_flight','unknown','confirmed')
         AND NOT EXISTS (SELECT 1 FROM github_sends WHERE operation=outbox.id)",
    )?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let entry: OutboxEntry = serde_json::from_str(&row.get::<_, String>(1)?)?;
        if let Ok(key) = GithubKey::new(&entry.prepared.target) {
            reserve(tx, &row.get::<_, String>(0)?, &key, false)?;
        }
    }
    tx.execute(
        "UPDATE github_sends AS s SET ordered=1 WHERE ordered=0
         AND operation IN (SELECT id FROM outbox WHERE state IN ('in_flight','unknown'))
         AND NOT EXISTS (SELECT 1 FROM github_sends other WHERE
          (other.host,other.repository,other.pr,other.reviewer)=(s.host,s.repository,s.pr,s.reviewer)
          AND other.sequence<>s.sequence)", [],
    )?;
    Ok(())
}

pub(super) fn transition(tx: &Transaction<'_>, entry: &OutboxEntry) -> Result<()> {
    let p = &entry.prepared;
    let Ok(key) = GithubKey::new(&p.target) else {
        return Ok(());
    };
    match entry.state {
        OutboxState::InFlight => reserve(tx, &p.id.0, &key, true)?,
        OutboxState::Confirmed => {
            let (sequence, ordered): (i64, bool) = tx.query_row(
                "SELECT sequence,ordered FROM github_sends WHERE operation=? AND host=? AND repository=? AND pr=? AND reviewer=?",
                params![p.id.0, key.host, key.repository.to_string(), key.pr.to_string(), key.reviewer],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if ordered {
                tx.execute(
                    "INSERT INTO github_completions(sequence,head) VALUES(?,?)",
                    params![sequence, p.target.head],
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn completion(sequence: i64, head: String) -> Result<Completion> {
    Ok(Completion {
        sequence,
        head: Oid::parse(&head).map_err(|_| "invalid completion head")?,
    })
}

// Seek past each chain, not through every head ever linked to it. The picker
// shows only recent choices; it cannot establish absence of an older ancestor.
const MAX_CHAINS: usize = 128;
fn tips(db: &Connection, pins: &LocalPins<'_>) -> Result<Vec<Completion>> {
    let root = pins.root.as_os_str().as_encoded_bytes();
    let base = pins.base.as_str();
    let mut next = db.prepare(
        "SELECT chain FROM local_links WHERE root=? AND base=? AND chain>? ORDER BY chain LIMIT 1",
    )?;
    let mut latest = db.prepare(
        "SELECT sequence,head FROM local_completions WHERE coalesce(chain,sequence)=? ORDER BY sequence DESC LIMIT 1",
    )?;
    let mut chain: i64 = 0;
    let mut result = Vec::new();
    while let Some(id) = next
        .query_row(params![root, base, chain], |r| r.get(0))
        .optional()?
    {
        chain = id;
        let (seq, head) = latest.query_row([chain], |r| Ok((r.get(0)?, r.get(1)?)))?;
        result.push(completion(seq, head)?);
        if result.len() > MAX_CHAINS {
            break;
        }
    }
    Ok(result)
}

impl Store {
    pub(crate) fn unlinked_tips(
        &self,
        pins: &LocalPins<'_>,
    ) -> diffz_core::scope::ScopeResult<Vec<Completion>> {
        use diffz_core::scope::Unavailable::*;
        let db = self.db().map_err(|_| Storage)?;
        if local_link(&db, pins).map_err(|_| Storage)?.is_some() {
            return Err(Stale);
        }
        let all = tips(&db, pins).map_err(|_| Storage)?;
        if all.len() > MAX_CHAINS {
            return Err(Limit);
        }
        Ok(all)
    }

    pub(crate) fn github_completion(&self, key: &GithubKey) -> Result<Option<Completion>> {
        let row: Option<(i64, Option<String>)> = self.db()?.query_row(
            "SELECT sequence,head FROM github_sends LEFT JOIN github_completions USING(sequence)
             WHERE host=? AND repository=? AND pr=? AND reviewer=? AND (ordered=0 OR head IS NOT NULL)
             ORDER BY sequence DESC LIMIT 1",
            params![key.host, key.repository.to_string(), key.pr.to_string(), key.reviewer],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        row.and_then(|(seq, head)| head.map(|h| completion(seq, h)))
            .transpose()
    }

    pub(crate) fn local_options(&self, pins: &LocalPins<'_>) -> Result<LocalOptions> {
        let db = self.db()?;
        let linked = local_link(&db, pins)?.map(|(_, tip)| tip);
        let mut choices = vec![];
        if linked.is_none() {
            let mut q = db.prepare(
                "SELECT sequence,head FROM local_completions c WHERE sequence IN (
                    SELECT max(sequence) FROM local_completions
                    WHERE coalesce(chain,sequence) IN (SELECT chain FROM local_links WHERE root=? AND base=?)
                    GROUP BY coalesce(chain,sequence)) ORDER BY sequence DESC LIMIT 50",
            )?;
            let mut rows = q.query(params![
                pins.root.as_os_str().as_encoded_bytes(),
                pins.base.as_str()
            ])?;
            while let Some(row) = rows.next()? {
                choices.push(completion(row.get(0)?, row.get(1)?)?);
            }
        }
        Ok(LocalOptions {
            root: pins.root.to_owned(),
            linked,
            choices,
        })
    }

    /// Git proves ancestry outside the lock. Recheck the chosen tip under the write lock.
    pub(crate) fn local_action(
        &self,
        pins: &LocalPins<'_>,
        action: &LocalAction,
        checked: &[Completion],
        deadline: std::time::Instant,
        cancel: &Cancellation,
    ) -> Result<bool> {
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let installed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM snapshots WHERE id=? AND id NOT IN (SELECT snapshot_id FROM staged_snapshots))",
            [&pins.snapshot.0], |row| row.get(0),
        )?;
        if !installed {
            return Ok(false);
        }
        let link = local_link(&tx, pins)?;
        let head = pins.head.as_str();
        let root = pins.root.as_os_str().as_encoded_bytes();
        let base = pins.base.as_str();
        let chain = match (link, action) {
            (None, LocalAction::Continue(expected)) => {
                let Some((chain, tip)) = lookup(&tx, root, base, expected.head.as_str())? else {
                    return Ok(false);
                };
                if *expected != tip {
                    return Ok(false);
                }
                Some(chain)
            }
            (None, LocalAction::Done { expected: None }) => {
                if tips(&tx, pins)? != checked {
                    return Ok(false);
                }
                tx.execute("INSERT INTO local_completions(head) VALUES(?)", [head])?;
                Some(tx.last_insert_rowid())
            }
            (
                Some((chain, tip)),
                LocalAction::Done {
                    expected: Some(expected),
                },
            ) if *expected == tip => {
                if tip.head != pins.head {
                    tx.execute(
                        "INSERT INTO local_completions(chain,head) VALUES(?,?)",
                        params![chain, head],
                    )?;
                }
                None
            }
            _ => return Ok(false),
        };
        if let Some(id) = chain {
            tx.execute(
                "INSERT INTO local_links(root,base,head,chain) VALUES(?,?,?,?)",
                params![root, base, head, id],
            )?;
        }
        if cancel.cancelled() || std::time::Instant::now() >= deadline {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }
}

fn local_link(db: &Connection, pins: &LocalPins<'_>) -> Result<Option<(i64, Completion)>> {
    lookup(
        db,
        pins.root.as_os_str().as_encoded_bytes(),
        pins.base.as_str(),
        pins.head.as_str(),
    )
}
fn lookup(
    db: &Connection,
    root: &[u8],
    base: &str,
    head: &str,
) -> Result<Option<(i64, Completion)>> {
    let row: Option<(i64, i64, String)> = db
        .query_row(
            "SELECT l.chain,c.sequence,c.head FROM local_links l JOIN local_completions c
         ON coalesce(c.chain,c.sequence)=l.chain WHERE l.root=? AND l.base=? AND l.head=?
         ORDER BY c.sequence DESC LIMIT 1",
            params![root, base, head],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    row.map(|(id, seq, head)| Ok((id, completion(seq, head)?)))
        .transpose()
}
