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
fn index(items: Vec<Entity>) -> Result<BTreeMap<String, Entity>, String> {
    let mut map = BTreeMap::new();
    for e in items {
        if map.insert(e.id.clone(), e).is_some() {
            return Err("Duplicate item identity.".into());
        }
    }
    if map
        .values()
        .flat_map(|e| e.links.values())
        .any(|id| !map.contains_key(id))
    {
        return Err("A relationship points outside this file.".into());
    }
    Ok(map)
}
pub fn compare(before: Vec<Entity>, after: Vec<Entity>) -> Result<Vec<Change>, String> {
    let mut a = index(before)?;
    let mut b = index(after)?;
    let ids: BTreeSet<_> = a.keys().chain(b.keys()).cloned().collect();
    let mut out = vec![];
    for id in ids {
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
            if l.fields == r.fields && l.links == r.links && l.kind == r.kind && l.label == r.label
            {
                continue;
            }
            for (x, y, s) in [(r, l, Side::Right), (l, r, Side::Left)] {
                let mut changed = x
                    .evidence
                    .iter()
                    .filter_map(|(k, n)| {
                        (x.fields.get(k) != y.fields.get(k) || x.links.get(k) != y.links.get(k))
                            .then_some(*n)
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
    Ok(out)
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
            "api" => name == "lib.rs",
            "workflow" => {
                path.strip_prefix(".github/workflows/") == Some(name)
                    && (name.ends_with(".yml") || name.ends_with(".yaml"))
            }
            _ => false,
        }
    }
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
        for id in req.files.iter().take(revisions::MAX_FILES_PER_LENS) {
            if cancel.cancelled() {
                return vec![];
            }
            let Some(file) = s.patch.files.iter().find(|f| f.id == *id) else {
                continue;
            };
            let read = |side| match files.file(side, revisions::side_path(file, side)) {
                Some(FileRead::Text(text)) => extract(text),
                Some(FileRead::Absent) => Ok(vec![]),
                Some(FileRead::Unavailable(reason)) => Err(reason.clone()),
                Some(FileRead::TooLarge) => Err("File exceeds 2 MiB.".into()),
                None => Err(revisions::NEEDS_CONTENTS.into()),
            };
            let result = read(Side::Left).and_then(|a| compare(a, read(Side::Right)?));
            results.push(Comparison {
                lens: req.lens.clone(),
                file: id.clone(),
                result,
            });
        }
    }
    results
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
}
