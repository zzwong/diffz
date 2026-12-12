use diffz_core::patch::{ParseLimits, parse_patch};
use diffz_core::presentation::{DisplayRow, rows};

fn notices(patch: &str) -> Vec<Vec<String>> {
    let report = parse_patch(patch.as_bytes(), ParseLimits::default()).unwrap();
    report
        .files
        .iter()
        .map(|file| {
            rows(file, false)
                .into_iter()
                .filter_map(|row| match row {
                    DisplayRow::Notice(text) => Some(text),
                    _ => None,
                })
                .collect()
        })
        .collect()
}

#[test]
fn a_binary_file_shows_no_notice_row_beside_its_one_message() {
    let report = parse_patch(
        b"diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n",
        ParseLimits::default(),
    )
    .unwrap();
    let file = &report.files[0];
    assert!(rows(file, false).is_empty());
    assert_eq!(
        file.empty_note().as_deref(),
        Some("Binary file. diffz does not open binary content.")
    );
}

#[test]
fn a_binary_file_with_a_mode_change_says_so_in_its_one_note() {
    let report = parse_patch(
        b"diff --git a/tool b/tool\nold mode 100644\nnew mode 100755\nindex 1..2\nBinary files a/tool and b/tool differ\n",
        ParseLimits::default(),
    )
    .unwrap();
    let file = &report.files[0];
    assert!(rows(file, false).is_empty());
    assert_eq!(
        file.empty_note().as_deref(),
        Some(
            "Binary file. diffz does not open binary content. The file mode changed (100644 → 100755)."
        )
    );
}

#[test]
fn a_file_with_no_lines_gets_one_plain_note_and_no_notice_rows() {
    let report = parse_patch(
        b"diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n\
          diff --git a/a b/b\nsimilarity index 100%\nrename from a\nrename to b\n\
          diff --git a/e b/e\nnew file mode 100644\nindex 0000000..e69de29\n\
          diff --git a/g b/g\ndeleted file mode 100644\nindex e69de29..0000000\n\
          diff --git a/same b/same\nindex 1..2 100644\n",
        ParseLimits::default(),
    )
    .unwrap();
    let notes: Vec<_> = report.files.iter().map(|f| f.empty_note()).collect();
    assert_eq!(
        notes,
        [
            Some("Only the file mode changed (100644 → 100755).".to_string()),
            Some("Renamed from a. The contents are unchanged (100% similar).".to_string()),
            Some("Empty file.".to_string()),
            Some("Empty file.".to_string()),
            None,
        ]
    );
    for file in &report.files {
        assert!(rows(file, false).is_empty(), "{}", file.display_path());
    }
}

#[test]
fn notes_and_notices_are_sentences_not_debug_output() {
    let report = parse_patch(
        b"diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n\
          diff --git a/e b/e\nnew file mode 100755\nindex 0000000..e69de29\n\
          diff --git a/m b/m\nold mode 100644\nnew mode 100755\n--- a/m\n+++ b/m\n@@ -1 +1 @@\n-x\n+y\n",
        ParseLimits::default(),
    )
    .unwrap();
    for file in &report.files {
        let mut texts: Vec<String> = file.empty_note().into_iter().collect();
        texts.extend(rows(file, false).into_iter().filter_map(|row| match row {
            DisplayRow::Notice(text) => Some(text),
            _ => None,
        }));
        for text in texts {
            assert!(!text.contains("metadata-only"), "{text}");
            assert!(
                !text.starts_with("Added:") && !text.starts_with("Modified:"),
                "{text}"
            );
        }
    }
}

#[test]
fn a_text_file_with_lines_keeps_its_mode_notice_row() {
    let found = notices(
        "diff --git a/m b/m\nold mode 100644\nnew mode 100755\n--- a/m\n+++ b/m\n@@ -1 +1 @@\n-x\n+y\n",
    );
    assert_eq!(found[0], ["Executable permission added"]);
}

#[test]
fn a_file_whose_text_the_host_left_out_says_so() {
    let report = parse_patch(
        b"diff --git a/big.rs b/big.rs\n42-line change; GitHub omitted its text\n--- a/big.rs\n+++ b/big.rs\n\
          diff --git a/huge.rs b/huge.rs\nGitLab omitted its text\n--- a/huge.rs\n+++ b/huge.rs\n",
        ParseLimits::default(),
    )
    .unwrap();
    assert!(report.files[0].hunks.is_empty());
    assert_eq!(
        report.files[0].empty_note().as_deref(),
        Some("GitHub left out the text of this 42-line change.")
    );
    assert_eq!(
        report.files[1].empty_note().as_deref(),
        Some("GitLab left out the text of this change.")
    );
}

#[test]
fn a_submodule_change_is_not_called_binary_or_metadata_only() {
    let found = notices(
        "diff --git a/lib b/lib\nindex 1..2 160000\n--- a/lib\n+++ b/lib\n@@ -1 +1 @@\n-Subproject commit 1111111111111111111111111111111111111111\n+Subproject commit 2222222222222222222222222222222222222222\n",
    );
    assert!(
        found[0]
            .iter()
            .all(|n| !n.contains("binary") && !n.contains("metadata")),
        "{:?}",
        found[0]
    );
}
