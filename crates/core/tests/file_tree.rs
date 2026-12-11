use diffz_core::{
    domain::FileId,
    file_tree::{FileTree, RowGroup, grouped_rows},
};
use std::collections::{HashMap, HashSet};
#[test]
fn nested_paths_are_compacted_sorted_and_collapsible() {
    let entries = vec![
        (FileId("b".into()), "src/deep/b.rs".into()),
        (FileId("a".into()), "src/deep/a.rs".into()),
        (FileId("r".into()), "README.md".into()),
    ];
    let tree = FileTree::new(entries);
    let rows = tree.rows(&HashSet::new(), "");
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        vec!["src/deep", "a.rs", "b.rs", "README.md"]
    );
    let rows = tree.rows(&HashSet::from(["src/deep".into()]), "");
    assert_eq!(rows.len(), 2);
    let rows = tree.rows(&HashSet::from(["src/deep".into()]), "a.rs");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].file, Some(FileId("a".into())));
    assert_eq!(rows[0].prefix, "src/deep/");
}
#[test]
fn filtering_keeps_ancestors_and_no_unrelated_files() {
    let tree = FileTree::new(vec![
        (FileId("a".into()), "src/a.rs".into()),
        (FileId("b".into()), "tests/b.rs".into()),
    ]);
    let rows = tree.rows(&HashSet::new(), "tests/b");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].prefix.as_str(), rows[0].label.as_str()),
        ("tests/", "b.rs")
    );
    assert_eq!(rows[0].depth, 0);

    let tree = FileTree::new(vec![
        (FileId("a".into()), "src/a.rs".into()),
        (FileId("b".into()), "src/b.rs".into()),
        (FileId("c".into()), "tests/c.rs".into()),
    ]);
    let rows = tree.rows(&HashSet::new(), ".rs");
    assert_eq!(rows.len(), 4);
    assert_eq!(
        (rows[0].label.as_str(), rows[3].prefix.as_str()),
        ("src", "tests/")
    );
}

fn shape(rows: &[diffz_core::file_tree::TreeRow]) -> Vec<(usize, String, String, bool)> {
    rows.iter()
        .map(|r| (r.depth, r.prefix.clone(), r.label.clone(), r.file.is_some()))
        .collect()
}

#[test]
fn single_file_folders_fold_into_the_file_row() {
    let entries = [
        "crates/ui/src/app/profile.rs",
        "crates/ui/src/reader.rs",
        "crates/ui/src/reader/command_handlers.rs",
        "crates/ui/src/keyboard.rs",
        "docs/performance.md",
        "CHANGELOG.md",
    ]
    .iter()
    .map(|p| (FileId((*p).into()), (*p).to_string()))
    .collect();
    let rows = FileTree::new(entries).rows(&HashSet::new(), "");
    let want = |d: usize, p: &str, l: &str, f: bool| (d, p.to_string(), l.to_string(), f);
    assert_eq!(
        shape(&rows),
        vec![
            want(0, "", "crates/ui/src", false),
            want(1, "app/", "profile.rs", true),
            want(1, "reader/", "command_handlers.rs", true),
            want(1, "", "keyboard.rs", true),
            want(1, "", "reader.rs", true),
            want(0, "docs/", "performance.md", true),
            want(0, "", "CHANGELOG.md", true),
        ]
    );
    assert_eq!(rows[1].path, "crates/ui/src/app/profile.rs");
}

#[test]
fn lone_file_in_a_deep_chain_is_one_row() {
    let tree = FileTree::new(vec![(FileId("f".into()), "a/b/c/f.rs".into())]);
    let rows = tree.rows(&HashSet::new(), "");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].prefix.as_str(), rows[0].label.as_str()),
        ("a/b/c/", "f.rs")
    );
}

#[test]
fn folders_with_more_than_one_entry_keep_their_row() {
    let tree = FileTree::new(vec![
        (FileId("1".into()), "two/a.rs".into()),
        (FileId("2".into()), "two/b.rs".into()),
        (FileId("3".into()), "mixed/x.rs".into()),
        (FileId("4".into()), "mixed/sub/y.rs".into()),
    ]);
    let rows = tree.rows(&HashSet::new(), "");
    assert_eq!(
        shape(&rows),
        vec![
            (0, "".into(), "mixed".into(), false),
            (1, "sub/".into(), "y.rs".into(), true),
            (1, "".into(), "x.rs".into(), true),
            (0, "".into(), "two".into(), false),
            (1, "".into(), "a.rs".into(), true),
            (1, "".into(), "b.rs".into(), true),
        ]
    );
}

#[test]
fn colliding_display_names_keep_each_file_in_stable_order() {
    let entries = vec![
        (FileId("b".into()), "same.txt".into()),
        (FileId("a".into()), "same.txt".into()),
        (FileId("c".into()), "other.rs".into()),
    ];
    let mut reversed = entries.clone();
    reversed.reverse();
    for entries in [entries, reversed] {
        let tree = FileTree::new(entries);
        let rows = tree.rows(&HashSet::new(), "same");
        assert_eq!(
            rows.iter()
                .filter_map(|r| r.file.clone())
                .collect::<Vec<_>>(),
            vec![FileId("a".into()), FileId("b".into())]
        );
        assert!(rows.iter().all(|r| r.path == "same.txt"));
    }
}

#[test]
fn colliding_files_do_not_fold_into_a_single_file_row() {
    let tree = FileTree::new(vec![
        (FileId("a".into()), "deep/folder/same.txt".into()),
        (FileId("b".into()), "deep/folder/same.txt".into()),
    ]);
    let collapsed = HashSet::from(["deep/folder".into()]);
    let rows = tree.rows(&HashSet::new(), "");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].path, "deep/folder");
    assert!(rows[0].file.is_none());
    assert_eq!(tree.rows(&collapsed, "").len(), 1);
    assert_eq!(tree.rows(&collapsed, "same").len(), 3);
}

#[test]
fn old_path_filter_keeps_colliding_file_identity() {
    use std::collections::HashMap;

    let tree = FileTree::new(vec![
        (FileId("a".into()), "same.txt".into()),
        (FileId("b".into()), "same.txt".into()),
    ])
    .with_old_paths(HashMap::from([
        (FileId("a".into()), "old-a.txt".into()),
        (FileId("b".into()), "old-b.txt".into()),
    ]));
    for id in ["a", "b"] {
        let old = format!("old-{id}.txt");
        let rows = tree.rows(&HashSet::new(), &old);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].file, Some(FileId(id.into())));
        assert_eq!(rows[0].old_path.as_deref(), Some(old.as_str()));
    }
}

#[test]
fn distinct_git_paths_with_matching_display_names_remain_navigable() {
    use diffz_core::patch::{ParseLimits, parse_patch};

    // Generated by Git from four distinct filenames: a newline and literal \\n,
    // plus a non-UTF-8 byte and literal \\xff. No unusual host filenames are needed.
    let patch = parse_patch(
        include_bytes!("fixtures/path-display-collisions.patch"),
        ParseLimits::default(),
    )
    .unwrap();
    assert_eq!(patch.files.len(), 4);
    let raw: HashSet<_> = patch.files.iter().map(|f| f.path().bytes()).collect();
    assert_eq!(raw.len(), 4);
    let entries: Vec<_> = patch
        .files
        .iter()
        .map(|f| (f.id.clone(), f.display_path()))
        .collect();
    let displayed: HashSet<_> = entries.iter().map(|(_, path)| path).collect();
    assert_eq!(displayed.len(), 2);
    let expected: HashSet<_> = patch.files.iter().map(|f| f.id.clone()).collect();
    let rows = FileTree::new(entries).rows(&HashSet::new(), "");
    assert_eq!(rows.len(), 4);
    let visible: HashSet<_> = rows.into_iter().filter_map(|r| r.file).collect();
    assert_eq!(visible, expected);
}
#[test]
fn grouped_rows_list_each_group_flat_and_drop_groups_a_query_empties() {
    let file = |id: &str, path: &str| (FileId(id.into()), path.to_string());
    let groups = [
        RowGroup {
            key: "\0commit a".into(),
            label: "a first".into(),
            commit: Some(0),
            files: vec![file("x", "src/deep/x.rs"), file("r", "README.md")],
        },
        RowGroup {
            key: "\0commit b".into(),
            label: "b second".into(),
            commit: Some(1),
            files: vec![file("x", "src/deep/x.rs")],
        },
    ];
    let old = HashMap::new();
    let rows = grouped_rows(&groups, &old, &HashSet::new(), "");
    let shape: Vec<_> = rows
        .iter()
        .map(|r| (r.depth, r.prefix.as_str(), r.label.as_str(), r.commit))
        .collect();
    assert_eq!(
        shape,
        [
            (0, "", "a first", Some(0)),
            (1, "src/deep/", "x.rs", None),
            (1, "", "README.md", None),
            (0, "", "b second", Some(1)),
            (1, "src/deep/", "x.rs", None),
        ]
    );
    let rows = grouped_rows(&groups, &old, &HashSet::from(["\0commit a".into()]), "");
    assert_eq!(rows.len(), 3);
    assert!(!rows[0].expanded);
    let rows = grouped_rows(
        &groups,
        &old,
        &HashSet::from(["\0commit a".into()]),
        "readme",
    );
    assert_eq!(
        rows.iter().map(|r| r.label.as_str()).collect::<Vec<_>>(),
        ["a first", "README.md"]
    );
}
