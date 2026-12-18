use std::collections::BTreeMap;
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entity {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub fields: BTreeMap<String, String>,
    pub links: BTreeMap<String, String>,
    pub line: u32,
    pub end: u32,
    pub evidence: BTreeMap<String, u32>,
}

use crate::{
    domain::{FileId, Side, Snapshot},
    patch::FileChange,
    provider::Cancellation,
    revisions::{self, FileClaim, FileRead, Request, RevisionFiles, Revisions},
};
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub struct Change {
    pub old: Option<Entity>,
    pub new: Option<Entity>,
    pub side: Side,
    pub line: u32,
    pub end: u32,
}
impl Change {
    pub fn item(&self) -> &Entity {
        self.new.as_ref().or(self.old.as_ref()).unwrap()
    }
}
fn index(items: Vec<Entity>, side: Side) -> Result<BTreeMap<String, Entity>, String> {
    let context = match side {
        Side::Left => "before (left)",
        Side::Right => "after (right)",
    };
    let mut map = BTreeMap::new();
    for e in items {
        let id = e.id.clone();
        if map.insert(id.clone(), e).is_some() {
            return Err(format!(
                "Duplicate item identity '{}' on the {} side.",
                id, context
            ));
        }
    }
    for e in map.values() {
        for target in e.links.values() {
            if !map.contains_key(target) {
                return Err(format!(
                    "A relationship points outside this file: '{}' links to '{}' on the {} side.",
                    e.id, target, context
                ));
            }
        }
    }
    Ok(map)
}

fn same_fields(left: &Entity, right: &Entity) -> bool {
    left.fields == right.fields
}
fn compare_inner(
    before: Vec<Entity>,
    after: Vec<Entity>,
    cancel: Option<&Cancellation>,
) -> Result<Option<Vec<Change>>, String> {
    let mut a = index(before, Side::Left)?;
    let mut b = index(after, Side::Right)?;
    let ids: BTreeSet<_> = a.keys().chain(b.keys()).cloned().collect();
    let mut out = vec![];
    for id in ids {
        if cancel.is_some_and(Cancellation::cancelled) {
            return Ok(None);
        }
        let old = a.remove(&id);
        let new = b.remove(&id);
        let mut side = if new.is_some() {
            Side::Right
        } else {
            Side::Left
        };
        let e = new.as_ref().or(old.as_ref()).unwrap();
        let (mut line, mut end) = (e.line, e.end.max(e.line));
        if matches!(e.kind.as_str(), "crate" | "path") {
            end = line;
        }
        if let (Some(l), Some(r)) = (&old, &new) {
            if same_fields(l, r) && l.links == r.links && l.kind == r.kind && l.label == r.label {
                continue;
            }
            for (x, y, s) in [(r, l, Side::Right), (l, r, Side::Left)] {
                let mut changed = x
                    .evidence
                    .iter()
                    .filter_map(|(k, n)| {
                        let field_changed = x.fields.get(k) != y.fields.get(k);
                        (field_changed || x.links.get(k) != y.links.get(k)).then_some(*n)
                    })
                    .collect::<Vec<_>>();
                changed.sort_unstable();
                if let Some(&first) = changed.first() {
                    side = s;
                    line = first;
                    end = first;
                    // Keep a field and its adjacent relation together. Do not
                    // select unrelated lines between distant changes.
                    if x.kind == "model" {
                        for &next in &changed[1..] {
                            if next > end.saturating_add(1) {
                                break;
                            }
                            end = next;
                        }
                    } else if x.kind == "function" {
                        end = x.end.max(first);
                    }
                    break;
                }
            }
        }
        out.push(Change {
            old,
            new,
            side,
            line,
            end,
        });
    }
    out.sort_by(|a, b| {
        let (a, b) = (a.item(), b.item());
        (&a.kind, &a.label, &a.id).cmp(&(&b.kind, &b.label, &b.id))
    });
    Ok(Some(out))
}
pub fn compare(before: Vec<Entity>, after: Vec<Entity>) -> Result<Vec<Change>, String> {
    compare_inner(before, after, None).map(Option::unwrap_or_default)
}

pub struct Claim(pub &'static str);
pub const CLAIMS: &[Claim] = &[
    Claim("dependencies"),
    Claim("schema"),
    #[cfg(feature = "syntax")]
    Claim("api"),
    #[cfg(feature = "syntax")]
    Claim("workflow"),
];
impl FileClaim for Claim {
    fn id(&self) -> &str {
        self.0
    }
    fn reads(&self, f: &FileChange) -> bool {
        let path = f.display_path();
        let name = path.rsplit('/').next().unwrap_or_default();
        match self.0 {
            "dependencies" => name == "Cargo.lock",
            "schema" => name.ends_with(".prisma"),
            "api" => api_source_path(&path),
            "workflow" => {
                path.strip_prefix(".github/workflows/") == Some(name)
                    && (name.ends_with(".yml") || name.ends_with(".yaml"))
            }
            _ => false,
        }
    }
}
/// Rust library sources whose public declarations the API lens compares.
fn api_source_path(path: &str) -> bool {
    let Some(name) = path.rsplit('/').next() else {
        return false;
    };
    if !name.ends_with(".rs") || matches!(name, "main.rs" | "build.rs" | "tests.rs") {
        return false;
    }
    let directories: Vec<&str> = path
        .split('/')
        .take(path.split('/').count().saturating_sub(1))
        .collect();
    if directories
        .iter()
        .any(|part| matches!(*part, "tests" | "benches" | "examples"))
        || directories
            .windows(2)
            .any(|pair| pair[0] == "src" && pair[1] == "bin")
    {
        return false;
    }
    name == "lib.rs" || directories.contains(&"src")
}
#[derive(Debug)]
pub struct Comparison {
    pub lens: String,
    pub file: FileId,
    pub result: Result<Vec<Change>, String>,
}
pub fn analyze(
    s: &Snapshot,
    requests: &[Request],
    files: &Revisions,
    cancel: &Cancellation,
) -> Vec<Comparison> {
    let mut results = Vec::new();
    for req in requests {
        let extract: fn(&str) -> Result<Vec<Entity>, String> = match req.lens.as_str() {
            "dependencies" => super::dependencies::extract,
            "schema" => super::schema::extract,
            #[cfg(feature = "syntax")]
            "api" => super::api::extract,
            #[cfg(feature = "syntax")]
            "workflow" => super::workflow::extract,
            _ => continue,
        };
        let schema = req.lens == "schema";
        type ReadResult = Result<(Vec<Entity>, Vec<String>), String>;
        type AnalysisResult = Result<Option<(Vec<Change>, Vec<String>)>, String>;
        for id in req.files.iter().take(revisions::MAX_FILES_PER_LENS) {
            if cancel.cancelled() {
                return vec![];
            }
            let Some(file) = s.patch.files.iter().find(|f| f.id == *id) else {
                continue;
            };
            let read = |side| -> ReadResult {
                let path = revisions::side_path(file, side).display();
                match files.file(side, revisions::side_path(file, side)) {
                    Some(FileRead::Text(text)) => {
                        if schema {
                            let (entities, warnings) = super::schema::extract_partial(text)
                                .map_err(|error| format!("{path}: {error}"))?;
                            let side_label = match side {
                                Side::Left => "before (left)",
                                Side::Right => "after (right)",
                            };
                            let warnings = warnings
                                .into_iter()
                                .map(|warning| format!("{path}: {side_label}: {warning}"))
                                .collect();
                            Ok((entities, warnings))
                        } else {
                            extract(text)
                                .map(|entities| (entities, Vec::new()))
                                .map_err(|error| format!("{path}: {error}"))
                        }
                    }
                    Some(FileRead::Absent) => Ok((vec![], vec![])),
                    Some(FileRead::Unavailable(reason)) => Err(unavailable_message(&path, reason)),
                    Some(FileRead::TooLarge) => Err(too_large_message(&path)),
                    None => Err(unavailable_message(&path, revisions::NEEDS_CONTENTS)),
                }
            };
            let result = (|| -> AnalysisResult {
                let (left, mut warnings) = read(Side::Left)?;
                if cancel.cancelled() {
                    return Ok(None);
                }
                let (right, right_warnings) = read(Side::Right)?;
                warnings.extend(right_warnings);
                if cancel.cancelled() {
                    return Ok(None);
                }
                compare_inner(left, right, Some(cancel))
                    .map(|changes| changes.map(|changes| (changes, warnings)))
                    .map_err(|error| {
                        format!(
                            "{}: {error}",
                            revisions::side_path(file, Side::Right).display()
                        )
                    })
            })();
            if cancel.cancelled() {
                return vec![];
            }
            let (result, warnings) = match result {
                Ok(Some((changes, warnings))) => (Ok(changes), warnings),
                Ok(None) => return vec![],
                Err(error) => (Err(error), vec![]),
            };
            results.push(Comparison {
                lens: req.lens.clone(),
                file: id.clone(),
                result,
            });
            if !warnings.is_empty() {
                results.push(Comparison {
                    lens: req.lens.clone(),
                    file: id.clone(),
                    result: Err(warnings.join("; ")),
                });
            }
        }
    }
    results
}

fn unavailable_message(path: &str, reason: &str) -> String {
    if reason == revisions::NEEDS_CONTENTS {
        format!("{path}: {reason} Both revisions are needed.")
    } else {
        format!("{path}: {reason}")
    }
}
fn too_large_message(path: &str) -> String {
    format!(
        "{path} is over the {} MiB cap.",
        revisions::MAX_FILE_BYTES / (1024 * 1024)
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    fn item(i: usize) -> Entity {
        Entity {
            id: i.to_string(),
            label: format!("Item {i:04}"),
            line: 1,
            ..Default::default()
        }
    }
    fn snapshot(patch: &str) -> Snapshot {
        Snapshot::new(
            "t".into(),
            crate::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap(),
            None,
            vec![],
        )
    }
    fn modified(path: &str) -> String {
        format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-a\n+b\n")
    }
    fn file_id(s: &Snapshot, path: &str) -> FileId {
        s.patch
            .files
            .iter()
            .find(|f| f.display_path() == path)
            .unwrap()
            .id
            .clone()
    }
    fn request(lens: &str, ids: Vec<FileId>) -> Request {
        Request {
            lens: lens.into(),
            files: ids,
        }
    }
    #[test]
    fn exact_order_and_identity() {
        let changes = compare(vec![], (0..1000).rev().map(item).collect()).unwrap();
        assert_eq!(
            changes
                .iter()
                .map(|c| c.item().id.clone())
                .collect::<Vec<_>>(),
            (0..1000).map(|i| i.to_string()).collect::<Vec<_>>()
        );
        assert!(compare(vec![item(1), item(1)], vec![]).is_err());
    }
    #[test]
    fn links_have_side_specific_evidence() {
        let mut a = item(1);
        let mut b = a.clone();
        b.line = 90;
        assert!(
            compare(vec![a.clone()], vec![b.clone()])
                .unwrap()
                .is_empty()
        );
        a.links.insert("needs".into(), "2".into());
        a.evidence.insert("needs".into(), 4);
        assert!(compare(vec![a.clone()], vec![]).is_err());
        let changes = compare(vec![a, item(2)], vec![b, item(2)]).unwrap();
        assert_eq!(
            (changes.len(), changes[0].side, changes[0].line),
            (1, Side::Left, 4)
        );
    }
    #[test]
    fn changes_keep_before_after_field_values_and_evidence() {
        let mut before = item(1);
        before.kind = "crate".into();
        before.line = 10;
        before.fields.insert("version".into(), "1.0.0".into());
        before.evidence.insert("version".into(), 4);
        let mut after = before.clone();
        after.fields.insert("version".into(), "1.1.0".into());
        let changes = compare(vec![before], vec![after]).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(
            change
                .old
                .as_ref()
                .unwrap()
                .fields
                .get("version")
                .map(String::as_str),
            Some("1.0.0")
        );
        assert_eq!(
            change
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("version")
                .map(String::as_str),
            Some("1.1.0")
        );
        assert_eq!((change.side, change.line, change.end), (Side::Right, 4, 4));
    }
    #[test]
    fn two_named_links_between_the_same_endpoints_are_distinct() {
        let target = item(2);
        let mut before = item(1);
        before.links.insert("primary".into(), "2".into());
        before.evidence.insert("primary".into(), 4);
        let mut after = before.clone();
        after.links.insert("secondary".into(), "2".into());
        after.evidence.insert("secondary".into(), 7);
        let changes = compare(vec![before, target.clone()], vec![after, target]).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!((change.side, change.line, change.end), (Side::Right, 7, 7));
        assert_eq!(change.item().links.len(), 2);
        assert_eq!(
            change.item().links.get("primary").map(String::as_str),
            Some("2")
        );
        assert_eq!(
            change.item().links.get("secondary").map(String::as_str),
            Some("2")
        );
    }
    #[test]
    fn duplicate_and_dangling_errors_name_the_side_and_id() {
        let mut duplicate = item(1);
        duplicate.id = "duplicate-id".into();
        let error = compare(vec![duplicate.clone(), duplicate], vec![]).unwrap_err();
        assert!(error.contains("duplicate-id"), "{error}");
        assert!(error.contains("before"), "{error}");
        let mut duplicate = item(1);
        duplicate.id = "duplicate-id".into();
        let error = compare(vec![], vec![duplicate.clone(), duplicate]).unwrap_err();
        assert!(error.contains("duplicate-id"), "{error}");
        assert!(error.contains("after"), "{error}");
        let mut dangling = item(1);
        dangling.id = "source-entity".into();
        dangling
            .links
            .insert("needs".into(), "missing-target".into());
        let error = compare(vec![dangling], vec![]).unwrap_err();
        assert!(error.contains("source-entity"), "{error}");
        assert!(error.contains("missing-target"), "{error}");
        assert!(error.contains("before"), "{error}");
    }
    #[test]
    fn compare_order_is_independent_of_input_order() {
        let ids = |changes: Vec<Change>| {
            changes
                .into_iter()
                .map(|change| change.item().id.clone())
                .collect::<Vec<_>>()
        };
        let left = ids(compare(vec![item(2), item(1)], vec![item(4), item(3)]).unwrap());
        let right = ids(compare(vec![item(1), item(2)], vec![item(3), item(4)]).unwrap());
        assert_eq!(left, right);
        assert_eq!(left, vec!["1", "2", "3", "4"]);
    }
    #[test]
    fn absent_sides_compare_as_added_and_deleted_files() {
        let patch = concat!(
            "diff --git a/added/Cargo.lock b/added/Cargo.lock\nnew file mode 100644\n--- /dev/null\n+++ b/added/Cargo.lock\n@@ -0,0 +1,3 @@\n+[[package]]\n+name = \"added\"\n+version = \"1.0.0\"\n",
            "diff --git a/gone/Cargo.lock b/gone/Cargo.lock\ndeleted file mode 100644\n--- a/gone/Cargo.lock\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-[[package]]\n-name = \"gone\"\n-version = \"1.0.0\"\n",
        );
        let s = snapshot(patch);
        let requests = vec![request(
            "dependencies",
            s.patch.files.iter().map(|f| f.id.clone()).collect(),
        )];
        let files = revisions::load(
            &s,
            &requests,
            |_, _| panic!("patch supplies both added and deleted files"),
            &Cancellation::default(),
        )
        .unwrap();
        let out = analyze(&s, &requests, &files, &Cancellation::default());
        assert_eq!(out.len(), 2);
        let added = out
            .iter()
            .find(|c| s.file(&c.file).unwrap().display_path() == "added/Cargo.lock")
            .unwrap();
        let changes = added.result.as_ref().unwrap();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].old.is_none());
        assert_eq!(changes[0].new.as_ref().unwrap().label, "added");
        let gone = out
            .iter()
            .find(|c| s.file(&c.file).unwrap().display_path() == "gone/Cargo.lock")
            .unwrap();
        let changes = gone.result.as_ref().unwrap();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].new.is_none());
        assert_eq!(changes[0].old.as_ref().unwrap().label, "gone");
        assert_eq!(changes[0].side, Side::Left);
    }
    #[test]
    fn one_lens_error_does_not_stop_other_lenses_or_files() {
        let s = snapshot(&(modified("Cargo.lock") + &modified("schema.prisma")));
        let requests = vec![
            request("dependencies", vec![file_id(&s, "Cargo.lock")]),
            request("schema", vec![file_id(&s, "schema.prisma")]),
        ];
        let files = revisions::load(
            &s,
            &requests,
            |file, side| match file.display_path().as_str() {
                "Cargo.lock" => FileRead::Text("not a lockfile".into()),
                "schema.prisma" => {
                    let text = match side {
                        Side::Left => "model Item {\n  id Int @id\n  name String\n}\n",
                        Side::Right => {
                            "model Item {\n  id Int @id\n  name String\n  extra Boolean\n}\n"
                        }
                    };
                    FileRead::Text(text.into())
                }
                _ => FileRead::Text("".into()),
            },
            &Cancellation::default(),
        )
        .unwrap();
        let out = analyze(&s, &requests, &files, &Cancellation::default());
        assert_eq!(out.len(), 2);
        let dependencies = out.iter().find(|c| c.lens == "dependencies").unwrap();
        let error = dependencies.result.as_ref().unwrap_err();
        assert!(error.contains("Cargo.lock"), "{error}");
        let schema = out.iter().find(|c| c.lens == "schema").unwrap();
        let changes = schema.result.as_ref().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].item().label, "Item");
    }
    #[test]
    fn read_failures_report_path_reason_and_missing_revisions() {
        let s = snapshot(&modified("Cargo.lock"));
        let requests = vec![request("dependencies", vec![file_id(&s, "Cargo.lock")])];
        let too_large = revisions::load(
            &s,
            &requests,
            |_, _| FileRead::TooLarge,
            &Cancellation::default(),
        )
        .unwrap();
        let out = analyze(&s, &requests, &too_large, &Cancellation::default());
        let error = out[0].result.as_ref().unwrap_err();
        assert!(error.contains("Cargo.lock"), "{error}");
        assert!(error.contains("2 MiB cap"), "{error}");
        let unavailable = revisions::load(
            &s,
            &requests,
            |_, _| FileRead::Unavailable("The file is binary.".into()),
            &Cancellation::default(),
        )
        .unwrap();
        let out = analyze(&s, &requests, &unavailable, &Cancellation::default());
        let error = out[0].result.as_ref().unwrap_err();
        assert!(error.contains("Cargo.lock"), "{error}");
        assert!(error.contains("The file is binary."), "{error}");
        let out = analyze(
            &s,
            &requests,
            &Revisions::default(),
            &Cancellation::default(),
        );
        let error = out[0].result.as_ref().unwrap_err();
        assert!(error.contains("Cargo.lock"), "{error}");
        assert!(error.contains(revisions::NEEDS_CONTENTS), "{error}");
        assert!(error.contains("Both revisions are needed"), "{error}");
    }
    #[cfg(feature = "syntax")]
    #[test]
    fn api_claim_matches_library_sources_and_skips_non_library_paths() {
        let claim = CLAIMS.iter().find(|claim| claim.id() == "api").unwrap();
        let matches = |path: &str| {
            let s = snapshot(&modified(path));
            claim.reads(&s.patch.files[0])
        };
        for path in [
            "lib.rs",
            "src/lib.rs",
            "src/parser.rs",
            "src/lens/model.rs",
            "crates/core/src/lens/api.rs",
        ] {
            assert!(matches(path), "expected api claim to read {path}");
        }
        for path in [
            "main.rs",
            "src/main.rs",
            "build.rs",
            "src/build.rs",
            "tests/api.rs",
            "crates/core/tests/api.rs",
            "benches/api.rs",
            "examples/api.rs",
            "src/bin/tool.rs",
            "crates/core/src/bin/tool.rs",
            "src/tests.rs",
            "crates/core/src/tests.rs",
            "tests.rs",
            "src/mod.txt",
        ] {
            assert!(!matches(path), "expected api claim to skip {path}");
        }
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn api_comparisons_keep_same_function_names_isolated_per_file() {
        let s = snapshot(&(modified("src/a.rs") + &modified("src/b.rs")));
        let a_id = file_id(&s, "src/a.rs");
        let b_id = file_id(&s, "src/b.rs");
        let requests = vec![request("api", vec![a_id.clone(), b_id.clone()])];
        let files = revisions::load(
            &s,
            &requests,
            |file, side| {
                let text = match (file.display_path().as_str(), side) {
                    ("src/a.rs", Side::Left) => "pub fn shared(old: u8) {}",
                    ("src/a.rs", Side::Right) => "pub fn shared(new: u8) {}",
                    ("src/b.rs", Side::Left) => "pub fn shared(value: &str) {}",
                    ("src/b.rs", Side::Right) => "pub fn shared(value: String) {}",
                    other => panic!("unexpected read {other:?}"),
                };
                FileRead::Text(text.into())
            },
            &Cancellation::default(),
        )
        .unwrap();
        let out = analyze(&s, &requests, &files, &Cancellation::default());
        assert_eq!(out.len(), 2);
        let a = out.iter().find(|c| c.file == a_id).unwrap();
        let changes = a.result.as_ref().unwrap();
        assert_eq!(changes.len(), 1);
        let old = changes[0].old.as_ref().unwrap();
        let new = changes[0].new.as_ref().unwrap();
        assert_eq!(old.id, "function:shared");
        assert_eq!(new.id, "function:shared");
        assert!(
            old.fields
                .get("signature")
                .is_some_and(|sig| sig.contains("old: u8")),
            "{old:?}"
        );
        assert!(
            new.fields
                .get("signature")
                .is_some_and(|sig| sig.contains("new: u8")),
            "{new:?}"
        );
        let b = out.iter().find(|c| c.file == b_id).unwrap();
        let changes = b.result.as_ref().unwrap();
        assert_eq!(changes.len(), 1);
        let old = changes[0].old.as_ref().unwrap();
        let new = changes[0].new.as_ref().unwrap();
        assert!(
            old.fields
                .get("signature")
                .is_some_and(|sig| sig.contains("value: &str")),
            "{old:?}"
        );
        assert!(
            new.fields
                .get("signature")
                .is_some_and(|sig| sig.contains("value: String")),
            "{new:?}"
        );
    }

    #[test]
    fn schema_analysis_preserves_valid_models_and_reports_missing_targets() {
        let s = snapshot(&modified("schema.prisma"));
        let requests = vec![request("schema", vec![file_id(&s, "schema.prisma")])];
        let files = revisions::load(
            &s,
            &requests,
            |_, side| {
                let text = match side {
                    Side::Left => {
                        "model Release {\n  id Int @id\n  version String\n}\n\nmodel Artifact {\n  id Int @id\n  releaseId Int\n  release Outside @relation(fields: [releaseId], references: [id])\n}\n"
                    }
                    Side::Right => {
                        "model Release {\n  id Int @id\n  version Int\n}\n\nmodel Artifact {\n  id Int @id\n  releaseId Int\n  release Outside @relation(fields: [releaseId], references: [id])\n}\n"
                    }
                };
                FileRead::Text(text.into())
            },
            &Cancellation::default(),
        )
        .unwrap();
        let out = analyze(&s, &requests, &files, &Cancellation::default());
        assert_eq!(out.len(), 2);
        assert!(out[0].result.is_ok());
        let changes = out[0].result.as_ref().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].item().id, "Release");
        assert_eq!(
            changes[0]
                .old
                .as_ref()
                .unwrap()
                .fields
                .get("version")
                .map(String::as_str),
            Some("String")
        );
        assert_eq!(
            changes[0]
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("version")
                .map(String::as_str),
            Some("Int")
        );
        assert!(changes[0].item().links.is_empty());
        let warning = out[1].result.as_ref().unwrap_err();
        assert!(warning.contains("schema.prisma"), "{warning}");
        assert!(warning.contains("missing target Outside"), "{warning}");
    }

    #[test]
    fn cancelled_analysis_returns_no_results() {
        let s = snapshot(&modified("Cargo.lock"));
        let requests = vec![request("dependencies", vec![file_id(&s, "Cargo.lock")])];
        let cancel = Cancellation::default();
        cancel.cancel();
        assert!(analyze(&s, &requests, &Revisions::default(), &cancel).is_empty());
    }
}
