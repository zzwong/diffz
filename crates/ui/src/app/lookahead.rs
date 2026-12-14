//! One best-effort prediction per reader. Never wait for a prediction or
//! keep an old review alive just to reuse its syntax colors.
use super::*;
use diffz_core::{patch::FileChange, syntax::Span};
use std::sync::{
    Weak,
    atomic::{AtomicUsize, Ordering},
};

const SOURCE_LIMIT: usize = 16 * 1024;
const TOKEN_LIMIT: usize = 128 * 1024;
type Line = ((Side, u32), Box<[Span]>);
type Packed = Box<[Line]>;

fn fits(file: &FileChange) -> bool {
    // Many tiny hunks would mean many separate parser calls.
    if file.hunks.len() > 16 {
        return false;
    }
    let mut left = SOURCE_LIMIT;
    for hunk in &file.hunks {
        for row in &hunk.rows {
            // Context is parsed on both sides. Charge a newline per row.
            let copies = if row.old_line.is_some() && row.new_line.is_some() {
                2
            } else {
                1
            };
            let Some(rest) = left.checked_sub((row.text.len() + 1) * copies) else {
                return false;
            };
            left = rest;
        }
    }
    left < SOURCE_LIMIT
}

fn pack(spans: &Decorations) -> Option<Packed> {
    let bytes = spans.len() * size_of::<Line>()
        + spans
            .values()
            .map(|v| size_of_val(v.as_slice()))
            .sum::<usize>();
    if spans.is_empty() || bytes > TOKEN_LIMIT {
        return None;
    }
    Some(
        spans
            .iter()
            .map(|(&key, v)| (key, Box::from(v.as_slice())))
            .collect(),
    )
}

#[derive(Default)]
pub(super) struct Lookahead {
    slot: Option<Prediction>,
    worker: Weak<AtomicUsize>,
    forward: Option<bool>,
}

impl Lookahead {
    pub(super) fn take(&mut self, snapshot: &Arc<Snapshot>, file: &FileId) -> Option<Decorations> {
        self.slot.take()?.take(snapshot, file)
    }
}

struct Prediction {
    snapshot: Weak<Snapshot>,
    file: FileId,
    cancel: Arc<AtomicUsize>,
    result: smol::channel::Receiver<Packed>,
}

impl Drop for Prediction {
    fn drop(&mut self) {
        self.cancel.store(1, Ordering::Relaxed);
    }
}

impl Prediction {
    fn take(self, snapshot: &Arc<Snapshot>, file: &FileId) -> Option<Decorations> {
        if &self.file != file || !self.snapshot.ptr_eq(&Arc::downgrade(snapshot)) {
            return None;
        }
        let lines = self.result.try_recv().ok()?;
        Some(
            lines
                .into_vec()
                .into_iter()
                .map(|(key, v)| (key, v.into_vec()))
                .collect(),
        )
    }
}

impl Workbench {
    pub(crate) fn select_with_lookahead(
        &mut self,
        selected: FileId,
        index: Option<usize>,
        forward: bool,
        cx: &mut Context<Self>,
    ) {
        // When comparing two files, save the colors we just displayed instead
        // of guessing a third file. Keep only one result in either case.
        let reversing = self
            .lookahead
            .forward
            .replace(forward)
            .is_some_and(|old| old != forward);
        let previous = if reversing {
            self.displayed_viewport().map(|v| {
                let v = v.borrow();
                (
                    v.file.clone(),
                    v.decorations.clone(),
                    Arc::downgrade(&v.snapshot),
                )
            })
        } else {
            None
        };
        self.select_file(selected, cx);
        if self.lookahead.worker.upgrade().is_some() {
            return;
        }
        let Some(view) = self.displayed_viewport() else {
            return;
        };
        let snapshot = view.borrow().snapshot.clone();
        let (id, reuse) = match previous {
            Some((id, spans, source)) if source.ptr_eq(&Arc::downgrade(&snapshot)) => {
                (id, Some(spans))
            }
            Some(_) => return,
            None => {
                let Some(id) = index.and_then(|i| self.tree().visible_files.get(i)) else {
                    return;
                };
                (id.clone(), None)
            }
        };
        let Some(stats) = self.displayed_stats().and_then(|s| s.files.get(&id)) else {
            return;
        };
        let file = &snapshot.patch.files[stats.index];
        if !self.registry.can_prefetch_highlights(&file.display_path()) || !fits(file) {
            return;
        }
        let file = id;
        let cancel = Arc::new(AtomicUsize::new(0));
        let (tx, result) = smol::channel::bounded(1);
        let snapshot = Arc::downgrade(&snapshot);
        self.lookahead.worker = Arc::downgrade(&cancel);
        self.lookahead.slot = Some(Prediction {
            snapshot: snapshot.clone(),
            file: file.clone(),
            cancel: cancel.clone(),
            result,
        });
        if let Some(spans) = reuse {
            if let Some(lines) = pack(&spans) {
                let _ = tx.try_send(lines);
            }
            return;
        }
        let registry = self.registry.clone();
        // Leave the first turn to the selected file. Cancelled jobs publish
        // nothing, even if the parser completed just as the reader moved on.
        cx.spawn(async move |_, cx| {
            if cancel.load(Ordering::Relaxed) != 0 {
                return;
            }
            cx.background_spawn(async move {
                let Some(snapshot) = snapshot.upgrade() else {
                    return;
                };
                let spans = highlight_file(&registry, &snapshot, &file, &cancel);
                if cancel.load(Ordering::Relaxed) == 0
                    && let Some(lines) = pack(&spans)
                {
                    let _ = tx.try_send(lines);
                }
            })
            .await;
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use diffz_core::{patch::parse_patch, syntax::Token};

    fn snapshot() -> Arc<Snapshot> {
        let patch = parse_patch(
            b"diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n fn main() {}\n",
            Default::default(),
        )
        .unwrap();
        Arc::new(Snapshot::new("test".into(), patch, None, vec![]))
    }

    #[test]
    fn both_sides_and_retained_ranges_count_against_the_limits() {
        let mut file = snapshot().patch.files[0].clone();
        file.hunks[0].rows[0].text = "x".repeat(SOURCE_LIMIT / 2 - 1).into();
        assert!(fits(&file));
        file.hunks[0].rows[0].text = "x".repeat(SOURCE_LIMIT / 2).into();
        assert!(!fits(&file));
        let span = Span {
            bytes: 0..1,
            token: Token::Number,
        };
        let limit = (TOKEN_LIMIT - size_of::<Line>()) / size_of::<Span>();
        let data = |n| [((Side::Right, 1), vec![span.clone(); n])].into();
        assert!(pack(&data(limit)).is_some());
        assert!(pack(&data(limit + 1)).is_none());
        assert!(pack(&Decorations::new()).is_none());
    }

    #[test]
    fn predictions_are_single_use_and_bound_to_one_snapshot_and_file() {
        let s = snapshot();
        let file = &s.patch.files[0].id;
        let data: Decorations = [(
            (Side::Right, 1),
            vec![Span {
                bytes: 0..2,
                token: Token::Keyword,
            }],
        )]
        .into();
        let ready = || {
            let (tx, result) = smol::channel::bounded(1);
            tx.try_send(pack(&data).unwrap()).unwrap();
            Prediction {
                snapshot: Arc::downgrade(&s),
                file: file.clone(),
                cancel: Default::default(),
                result,
            }
        };
        let mut state = Lookahead {
            slot: Some(ready()),
            ..Default::default()
        };
        assert_eq!(state.take(&s, file), Some(data.clone()));
        assert!(state.take(&s, file).is_none());
        assert!(ready().take(&snapshot(), file).is_none());
        let stale = ready();
        let cancel = stale.cancel.clone();
        assert!(stale.take(&s, &FileId("other".into())).is_none());
        assert_eq!(cancel.load(Ordering::Relaxed), 1);
        assert_eq!(Arc::strong_count(&s), 1);
    }
}
