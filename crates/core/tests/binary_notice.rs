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
fn a_binary_file_with_a_mode_change_still_says_so() {
    let found = notices(
        "diff --git a/tool b/tool\nold mode 100644\nnew mode 100755\nindex 1..2\nBinary files a/tool and b/tool differ\n",
    );
    assert_eq!(found[0], ["Executable permission added"]);
}

#[test]
fn only_a_text_file_without_hunks_is_called_metadata_only() {
    let found = notices(
        "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n\
         diff --git a/a b/b\nsimilarity index 100%\nrename from a\nrename to b\n\
         diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n\
         diff --git a/e b/e\nindex 1..2 100644\n",
    );
    assert_eq!(
        found[0],
        [
            "Executable permission added",
            "Modified: metadata-only change"
        ]
    );
    assert_eq!(found[1], ["Renamed: metadata-only change"]);
    assert!(found[2].is_empty(), "{:?}", found[2]);
    assert!(found[3].is_empty(), "{:?}", found[3]);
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
