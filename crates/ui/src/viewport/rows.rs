//! Position runs refer to the patch by offset. They own no text or cells.
//! Both coordinates are monotone on each side, even across unloaded gaps.
use super::*;
use diffz_core::patch::{FileChange, PatchRow};

struct Run {
    row: usize,
    first: u32,
    count: u32,
    offset: usize,
    // Extra lines belong to the upper or lower edge of this hunk.
    edge: Option<bool>,
}

#[derive(Default)]
pub struct SourceRows {
    file: Option<usize>,
    len: usize,
    pub(super) split: bool,
    pub(super) headers: Vec<usize>,
    sides: [Vec<Run>; 2],
    extra: HashMap<(usize, bool), Vec<PatchRow>>,
}

impl SourceRows {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn new(snapshot: &Snapshot, id: &FileId, split: bool) -> Self {
        let file = snapshot.patch.files.iter().position(|f| &f.id == id);
        let mut rows = Self {
            file,
            ..Self::default()
        };
        rows.rebuild(snapshot, split);
        rows
    }

    fn file<'a>(&self, snapshot: &'a Snapshot) -> Option<&'a FileChange> {
        snapshot.patch.files.get(self.file?)
    }

    pub(super) fn digits(&self) -> usize {
        self.sides
            .iter()
            .filter_map(|side| side.last())
            .map(|r| r.first + (r.count - 1))
            .max()
            .unwrap_or(1)
            .to_string()
            .len()
            .max(3)
    }

    fn context(&mut self, h: usize, above: bool) {
        if let Some(lines) = self.extra.get(&(h, above))
            && let Some(first) = lines.first()
        {
            for side in [Side::Left, Side::Right] {
                self.sides[side as usize].push(Run {
                    row: self.len,
                    first: first.number(side).unwrap(),
                    count: lines.len() as u32,
                    offset: 0,
                    edge: Some(above),
                });
            }
            self.len += lines.len();
        }
    }

    pub(super) fn insert(
        &mut self,
        snapshot: &Snapshot,
        h: usize,
        above: bool,
        lines: Vec<PatchRow>,
    ) {
        let extra = self.extra.entry((h, above)).or_default();
        let at = if above { 0 } else { extra.len() };
        extra.splice(at..at, lines);
        self.rebuild(snapshot, self.split);
    }

    pub(super) fn clear_context(&mut self) {
        self.extra.clear();
    }

    pub(super) fn rebuild(&mut self, snapshot: &Snapshot, split: bool) {
        self.split = split;
        self.headers.clear();
        for side in &mut self.sides {
            side.clear();
        }
        self.len = 0;
        let Some(file) = self.file(snapshot).filter(|f| !f.hunks.is_empty()) else {
            return;
        };
        self.len = usize::from(file.old_mode != file.new_mode);
        for (h, hunk) in file.hunks.iter().enumerate() {
            self.headers.push(self.len);
            self.len += 1;
            self.context(h, true);
            let mut offset = 0;
            let mut removals = 0;
            for group in hunk.rows.chunk_by(|a, b| a.kind == b.kind) {
                let first = &group[0];
                let overlap = if split && first.kind == RowKind::Added {
                    removals
                } else {
                    0
                };
                // In split view the first addition aligns with the first removal.
                let row = self.len - overlap;
                for side in [Side::Left, Side::Right] {
                    if let Some(number) = first.number(side) {
                        self.sides[side as usize].push(Run {
                            row,
                            first: number,
                            count: group.len() as u32,
                            offset,
                            edge: None,
                        });
                    }
                }
                self.len = self.len.max(row + group.len());
                removals = if first.kind == RowKind::Removed {
                    group.len()
                } else {
                    0
                };
                offset += group.len();
            }
            self.context(h, false);
        }
    }

    fn by_row(&self, side: Side, index: usize) -> Option<(&Run, usize)> {
        let runs = &self.sides[side as usize];
        let run = runs[..runs.partition_point(|r| r.row <= index)].last()?;
        let i = index - run.row;
        (i < run.count as usize).then_some((run, i))
    }

    pub(super) fn number(&self, side: Side, index: usize) -> Option<u32> {
        self.by_row(side, index).map(|(r, i)| r.first + i as u32)
    }

    pub(super) fn previous(&self, side: Side, line: u32) -> Option<u32> {
        let runs = &self.sides[side as usize];
        let r = runs[..runs.partition_point(|r| r.first <= line)].last()?;
        Some(line.min(r.first + (r.count - 1)))
    }

    pub(super) fn next(&self, side: Side, line: u32) -> Option<u32> {
        let runs = &self.sides[side as usize];
        let r = runs.get(runs.partition_point(|r| r.first + (r.count - 1) < line))?;
        Some(line.max(r.first))
    }

    pub(super) fn position(&self, side: Side, line: u32) -> Option<(usize, Side)> {
        let runs = &self.sides[side as usize];
        let r = runs[..runs.partition_point(|r| r.first <= line)].last()?;
        let i = line - r.first;
        if i >= r.count {
            return None;
        }
        let row = r.row + i as usize;
        // Context in unified view has two source numbers and one painted cell.
        let painted = if !self.split && self.number(Side::Right, row).is_some() {
            Side::Right
        } else {
            side
        };
        Some((row, painted))
    }

    fn source<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        side: Side,
        index: usize,
    ) -> Option<&'a PatchRow> {
        let (run, i) = self.by_row(side, index)?;
        let h = self
            .headers
            .partition_point(|&at| at <= index)
            .checked_sub(1)?;
        match run.edge {
            Some(above) => self.extra.get(&(h, above))?.get(i),
            None => self.file(snapshot)?.hunks.get(h)?.rows.get(run.offset + i),
        }
    }

    pub(super) fn text<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        side: Side,
        line: u32,
    ) -> Option<&'a str> {
        let (i, _) = self.position(side, line)?;
        Some(&self.source(snapshot, side, i)?.text)
    }

    pub(super) fn get(&self, snapshot: &Snapshot, index: usize) -> Option<DisplayRow> {
        if index >= self.len {
            return None;
        }
        if let Ok(h) = self.headers.binary_search(&index) {
            return Some(presentation::hunk_header(&self.file(snapshot)?.hunks[h]));
        }
        if index == 0 {
            return presentation::mode_notice(self.file(snapshot)?);
        }
        let right = self
            .source(snapshot, Side::Right, index)
            .and_then(|r| Cell::from(r, Side::Right));
        let left = if self.split || right.is_none() {
            self.source(snapshot, Side::Left, index)
                .and_then(|r| Cell::from(r, Side::Left))
        } else {
            None
        };
        Some(DisplayRow::Line {
            left,
            right,
            unified: !self.split,
            old_number: if self.split {
                None
            } else {
                self.number(Side::Left, index)
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Side, Snapshot, SourceRows, presentation};
    use diffz_core::patch::parse_patch;

    #[test]
    fn random_access_matches_both_eager_layouts_and_source_coordinates() {
        let mut input = String::from(
            "diff --git a/a b/a\nold mode 100644\nnew mode 100755\n--- a/a\n+++ b/a\n",
        );
        for (i, (a, b)) in [(1, 3), (3, 1), (0, 2), (2, 0), (2, 2), (32, 32), (33, 33)]
            .into_iter()
            .enumerate()
        {
            let start = 70_000 + i * 100;
            input.push_str(&format!(
                "@@ -{start},{} +{},{} @@ section\n before\n",
                a + 2,
                start + 10,
                b + 2
            ));
            for n in 0..a {
                input.push_str(&format!("-let café_{n} = old;\n"));
            }
            for n in 0..b {
                input.push_str(&format!("+let café_{n} = new;\n"));
            }
            input.push_str(" after\n");
        }
        let patch = parse_patch(input.as_bytes(), Default::default()).unwrap();
        let snapshot = Snapshot::new("test".into(), patch, None, vec![]);
        let file = &snapshot.patch.files[0];
        let words = presentation::WordRuns::new(file);
        let mut rows = SourceRows::new(&snapshot, &file.id, false);
        for split in [false, true, false] {
            rows.rebuild(&snapshot, split);
            let expected = presentation::rows(file, split);
            assert_eq!(rows.len(), expected.len());
            assert!(rows.get(&snapshot, rows.len()).is_none());
            for (i, row) in expected.iter().enumerate().rev() {
                let actual = words
                    .marked_row_with(i, |idx| rows.get(&snapshot, idx))
                    .unwrap();
                assert_eq!(&actual, row);
                for side in [Side::Left, Side::Right] {
                    if let Some(cell) = row.cell(side) {
                        assert_eq!(rows.position(side, cell.number), Some((i, side)));
                        assert_eq!(
                            rows.text(&snapshot, side, cell.number),
                            Some(cell.text.as_ref())
                        );
                    }
                }
            }
            assert_eq!(
                rows.position(Side::Left, 70_000),
                Some((2, if split { Side::Left } else { Side::Right }))
            );
            assert_eq!(rows.previous(Side::Left, 70_090), Some(70_002));
            assert_eq!(rows.next(Side::Right, 70_090), Some(70_110));
        }
    }
}
