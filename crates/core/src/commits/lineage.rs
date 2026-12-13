use super::{ChangeKind, CommitFile, CommitInfo, FileId};
use std::collections::{HashMap, HashSet};

/// The addition that introduced a file, or the parent just outside the list and the
/// name it had there. Siblings can touch the same original under different names.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Origin<'a> {
    revision: &'a str,
    name: &'a str,
}

impl Origin<'_> {
    // Only inherited names can cross a gap. A listed addition starts a different file.
    fn inherits_same_name(self, other: Self, bases: &HashSet<&str>) -> bool {
        self.name == other.name && bases.contains(self.revision) && bases.contains(other.revision)
    }
}

/// A linear run owns one map. At a fork, each child shadows just the names it
/// changes. A removal must shadow the inherited name too.
#[derive(Default)]
struct Paths<'a> {
    base: &'a str,
    fork: Option<usize>,
    changes: HashMap<&'a str, Option<(usize, Origin<'a>)>>,
}

impl<'a> Paths<'a> {
    fn apply(
        &mut self,
        file: &'a CommitFile,
        i: usize,
        sha: &'a str,
        incoming: Option<Origin<'a>>,
        states: &[Self],
    ) -> Origin<'a> {
        let name = file.path.as_str();
        let source = file.previous.as_deref().unwrap_or(name);
        let origin = if let Some(origin) = incoming {
            origin
        } else if file.added {
            Origin {
                revision: sha,
                name,
            }
        } else {
            self.lookup(source, states)
                .map(|(_, origin)| origin)
                .unwrap_or(Origin {
                    revision: self.base,
                    name: source,
                })
        };
        if let Some(old) = &file.previous {
            self.changes.insert(old, None);
        }
        self.changes
            .insert(name, (!file.deleted).then_some((i, origin)));
        origin
    }

    fn lookup(&self, name: &str, states: &[Self]) -> Option<(usize, Origin<'a>)> {
        let mut paths = self;
        loop {
            if let Some(origin) = paths.changes.get(name) {
                return *origin;
            }
            paths = &states[paths.fork?];
        }
    }
}

#[derive(Default)]
struct Links<'a> {
    first: Option<usize>,
    sides: Vec<usize>,
    unlisted_side: Option<&'a str>,
    children: Vec<usize>,
}

fn graph(commits: &[CommitInfo]) -> Vec<Links<'_>> {
    let by_sha: HashMap<_, _> = commits
        .iter()
        .enumerate()
        .map(|(i, c)| (&c.sha, i))
        .collect();
    let mut graph: Vec<_> = commits.iter().map(|_| Links::default()).collect();
    for (i, c) in commits.iter().enumerate() {
        let first = c.parent.as_ref().and_then(|sha| by_sha.get(sha)).copied();
        let mut sides = Vec::new();
        let mut missing = None;
        for sha in &c.other_parents {
            if let Some(&p) = by_sha.get(sha) {
                sides.push(p);
            } else {
                missing = Some(sha.as_str());
            }
        }
        // A first-parent diff cannot distinguish multiple missing sources.
        if c.other_parents.len() == sides.len() + 1 {
            graph[i].unlisted_side = missing;
        }
        for p in first.iter().chain(&sides) {
            graph[*p].children.push(i);
        }
        graph[i].first = first;
        graph[i].sides = sides;
    }
    graph
}

// Git's log order is for display, not for deciding which names a child inherits.
fn parent_first(graph: &[Links]) -> Vec<usize> {
    let mut remaining: Vec<_> = graph
        .iter()
        .map(|g| usize::from(g.first.is_some()) + g.sides.len())
        .collect();
    let mut order: Vec<_> = (0..graph.len()).filter(|&i| remaining[i] == 0).collect();
    let mut next = 0;
    while let Some(&i) = order.get(next) {
        for &child in &graph[i].children {
            remaining[child] -= 1;
            if remaining[child] == 0 {
                order.push(child);
            }
        }
        next += 1;
    }
    order
}

fn ancestors(first: Option<usize>, graph: &[Links]) -> HashSet<usize> {
    let mut seen = HashSet::new();
    let mut pending: Vec<_> = first.into_iter().collect();
    while let Some(i) = pending.pop() {
        if seen.insert(i) {
            pending.extend(graph[i].first);
            pending.extend(&graph[i].sides);
        }
    }
    seen
}

/// Listed commit indexes in display order, once per range file and commit.
/// A deletion names a base file. Other changes name head files, even when an
/// addition and a deletion share the same displayed path.
pub fn commits_by_path(
    commits: &[CommitInfo],
    files: &[(FileId, String, ChangeKind)],
) -> HashMap<FileId, Vec<usize>> {
    commits_by_path_at_base(commits, files, None)
}

pub(super) fn commits_by_path_at_base(
    commits: &[CommitInfo],
    files: &[(FileId, String, ChangeKind)],
    range_base: Option<&str>,
) -> HashMap<FileId, Vec<usize>> {
    let graph = graph(commits);
    let mut states: Vec<_> = commits.iter().map(|_| Paths::default()).collect();
    let mut touches: HashMap<Origin, Vec<usize>> = HashMap::new();
    let mut tips = Vec::new();
    let mut bases = HashSet::new();
    // Parallel merges can import the same base file into separate lineages.
    // Keep their origins separate for head files and for later path reuse.
    let mut imports: HashMap<Origin, HashSet<Origin>> = HashMap::new();
    for i in parent_first(&graph) {
        let c = &commits[i];
        let links = &graph[i];
        let mut paths = match links.first {
            Some(p) if graph[p].children.len() == 1 => std::mem::take(&mut states[p]),
            Some(p) => Paths {
                base: states[p].base,
                fork: Some(p),
                ..Default::default()
            },
            None => {
                let base = c.parent.as_deref().unwrap_or_default();
                bases.insert(base);
                Paths {
                    base,
                    ..Default::default()
                }
            }
        };
        // Truncation also hides parents. Only an exact base edge identifies
        // the revision whose names the range deletions use. If the first
        // parent already descends from that base, a new addition is a reuse.
        let base_side = links
            .unlisted_side
            .filter(|&sha| Some(sha) == range_base && sha != paths.base);
        let mut shared = HashSet::new();
        if !links.sides.is_empty() && !c.files.is_empty() {
            shared = ancestors(links.first, &graph);
        }
        for f in &c.files {
            // A merge can summarize a branch's changes as A, M or R. Follow the
            // surviving destination on that branch. Only D has no destination.
            let incoming = if f.deleted {
                None
            } else {
                links
                    .sides
                    .iter()
                    .filter_map(|&p| states[p].lookup(&f.path, &states))
                    .find(|(last, _)| !shared.contains(last))
                    .map(|(_, origin)| origin)
            };
            // When the fork predates the range, the rename source can have a
            // different boundary revision. Keep its first-parent edits too.
            if let (Some(old), Some(side)) = (&f.previous, incoming)
                && let Some((_, first)) = paths.lookup(old, &states)
                && first != side
                && first.inherits_same_name(side, &bases)
                && let [Some(source), Some(dest)] = touches.get_disjoint_mut([&first, &side])
            {
                dest.extend_from_slice(source);
                dest.sort_unstable();
                dest.dedup();
            }
            let origin = paths.apply(f, i, &c.sha, incoming, &states);
            // The base names a rename by its destination. The original
            // lineage still carries edits made under the earlier name.
            if let Some(revision) = base_side
                && incoming.is_none()
                && (f.added || f.previous.is_some())
            {
                let base_file = Origin {
                    revision,
                    name: &f.path,
                };
                imports.entry(base_file).or_default().insert(origin);
            }
            let indexes = touches.entry(origin).or_default();
            if indexes.last() != Some(&i) {
                indexes.push(i);
            }
        }
        states[i] = paths;
        if links.children.is_empty() {
            tips.push(i);
        }
    }

    let mut result = HashMap::new();
    // Multiple tips in a partial list can share an edit. Stamp each membership
    // before appending so the output never allocates space for duplicate indexes.
    let mut seen = vec![None; commits.len()];
    for (file, (id, name, kind)) in files.iter().enumerate() {
        let mut indexes = Vec::new();
        let mut include = |origin| {
            let Some(touched) = touches.get(&origin) else {
                return false;
            };
            for &i in touched {
                if seen[i] != Some(file) {
                    seen[i] = Some(file);
                    indexes.push(i);
                }
            }
            true
        };
        if *kind == ChangeKind::Deleted {
            // A sibling can edit the same base file directly. Only a match
            // at a different boundary competes with the imported lineage.
            let mut conflict = false;
            for &revision in &bases {
                if include(Origin { revision, name }) && Some(revision) != range_base {
                    conflict = true;
                }
            }
            if !conflict
                && let Some(revision) = range_base
                && let Some(origins) = imports.get(&Origin { revision, name })
            {
                for &origin in origins {
                    include(origin);
                }
            }
        } else {
            for &i in &tips {
                if let Some((_, origin)) = states[i].lookup(name, &states) {
                    include(origin);
                }
            }
        }
        if !indexes.is_empty() {
            indexes.sort_unstable();
            result.insert(id.clone(), indexes);
        }
    }
    result
}
