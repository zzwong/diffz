use diffz_core::{domain::*, patch::*, presentation};

#[test]
fn display_rows_share_immutable_source_allocations() {
    let patch = parse_patch(
        "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n context café שלום\n-old\n+new\n".as_bytes(),
        ParseLimits::default(),
    ).unwrap();
    let file = &patch.files[0];
    for split in [false, true] {
        let rows = presentation::rows(file, split);
        for row in &rows {
            for side in [Side::Left, Side::Right] {
                if let Some(cell) = row.cell(side) {
                    let source = file.hunks[0]
                        .rows
                        .iter()
                        .find(|r| r.number(side) == Some(cell.number))
                        .unwrap();
                    assert_eq!(&*cell.text, source.text());
                    assert_eq!(
                        cell.text.as_ptr(),
                        source.text().as_ptr(),
                        "display must share source bytes"
                    );
                }
            }
        }
    }
}

#[test]
fn source_serialization_and_identity_survive_round_trip() {
    let patch = parse_patch(
        include_bytes!("../../../fixtures/unicode/change.patch"),
        ParseLimits::default(),
    )
    .unwrap();
    let snapshot = Snapshot::new("Unicode".into(), patch, None, vec![]);
    let json = serde_json::to_string(&snapshot).unwrap();
    let restored: Snapshot = serde_json::from_str(&json).unwrap();
    assert_eq!(restored.id, snapshot.id);
    assert!(restored.verify_identity());
    assert_eq!(serde_json::to_string(&restored).unwrap(), json);
}

#[test]
fn lazy_word_marks_match_eager_rows_in_both_layouts() {
    let mut patch = String::from("diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n");
    let mut expected_pairs = 0;
    for (i, (old, new)) in [(1, 1), (3, 2), (0, 1), (32, 32), (33, 33), (1, 0), (2, 2)]
        .into_iter()
        .enumerate()
    {
        let start = 70_000 + 100 * i;
        patch.push_str(&format!(
            "@@ -{start},{} +{},{} @@\n context\n",
            old + 1,
            start + 5,
            new + 1
        ));
        for n in 0..old {
            patch.push_str(&format!("-let café_{n} = old_value;\n"));
        }
        for n in 0..new {
            patch.push_str(&format!("+let café_{n} = new_value;\n"));
        }
        if old == new && old <= 32 {
            expected_pairs += old;
        }
    }
    let patch = parse_patch(patch.as_bytes(), ParseLimits::default()).unwrap();
    let file = &patch.files[0];
    let runs = presentation::WordRuns::new(file);
    for split in [false, true] {
        let expected = presentation::rows(file, split);
        let mut rows = presentation::unmarked_rows(file, split);
        assert_eq!(rows.len(), expected.len());
        // Shift display positions without changing source coordinates.
        rows.insert(0, presentation::DisplayRow::Notice("mode".into()));
        let mut marked = 0;
        for (i, eager) in expected.iter().enumerate().rev() {
            let lazy = runs.marked_row(&rows, i + 1).unwrap();
            for side in [Side::Left, Side::Right] {
                if let Some(cell) = lazy.cell(side) {
                    assert!(rows[i + 1].cell(side).unwrap().intra.is_empty());
                    assert_eq!(cell.intra, eager.cell(side).unwrap().intra);
                    marked += usize::from(!cell.intra.is_empty());
                }
            }
        }
        assert_eq!(marked, expected_pairs * 2);
    }
}
