//! Extract declared jobs and prerequisite links in a GitHub Actions workflow.
//!
//! Workflow jobs are identified by their job ID. A job owns a link per literal `needs`
//! prerequisite, keyed by that prerequisite's job ID and pointing at the prerequisite entity.

use super::model::Entity;

const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const MAX_ENTITIES: usize = 10_000;
const MAX_LINKS: usize = 100_000;

pub fn extract(text: &str) -> Result<Vec<Entity>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err("Source exceeds 2 MiB.".into());
    }
    yaml::extract(text)
}
#[cfg(feature = "syntax")]
struct LineIndex {
    starts: Vec<usize>,
}

#[cfg(feature = "syntax")]
impl LineIndex {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        Self { starts }
    }

    fn line_of(&self, byte: usize) -> u32 {
        let idx = self
            .starts
            .partition_point(|&s| s <= byte)
            .saturating_sub(1);
        idx as u32 + 1
    }

    fn end_line(&self, text: &str, start: usize, end: usize) -> u32 {
        let mut e = end.max(start);
        let bytes = text.as_bytes();
        while e > start && matches!(bytes.get(e - 1), Some(b'\n' | b'\r')) {
            e -= 1;
        }
        let at = if e > start { e - 1 } else { start };
        self.line_of(at)
    }
}

#[cfg(feature = "syntax")]
mod yaml {
    use super::{Entity, LineIndex, MAX_ENTITIES, MAX_LINKS, MAX_TEXT_BYTES};
    use std::collections::{BTreeMap, BTreeSet};
    use tree_sitter::{Node, Parser};

    pub(super) fn extract(text: &str) -> Result<Vec<Entity>, String> {
        if text.len() > MAX_TEXT_BYTES {
            return Err("Workflow exceeds 2 MiB.".into());
        }
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_yaml::LANGUAGE.into())
            .map_err(|e| format!("YAML parser unavailable: {e}"))?;
        let tree = parser
            .parse(text.as_bytes(), None)
            .ok_or_else(|| "Invalid YAML: no parse tree.".to_string())?;
        let root = tree.root_node();
        if root.has_error()
            && let Some(point) = first_error(root)
        {
            return Err(format!(
                "Invalid YAML at line {}, column {}.",
                point.row + 1,
                point.column + 1
            ));
        }
        if root.has_error() {
            return Err("Invalid YAML.".into());
        }

        let index = LineIndex::new(text);
        let docs: Vec<_> = children(root)
            .into_iter()
            .filter(|n| n.kind().contains("document"))
            .collect();
        if docs.len() > 1 {
            return Err("Unsupported YAML: multiple documents.".into());
        }
        let doc = docs.first().copied().unwrap_or(root);
        let mapping = root_mapping(doc)
            .ok_or_else(|| "Invalid workflow: root must be a mapping.".to_string())?;
        let jobs_node = mapping_value(mapping, "jobs", text)?
            .ok_or_else(|| "Invalid workflow: missing jobs mapping.".to_string())?;
        if has_opaque(jobs_node) {
            return Err("Unsupported YAML syntax in workflow jobs.".into());
        }
        let jobs_map = as_mapping(jobs_node)
            .ok_or_else(|| "Invalid workflow: jobs must be a mapping.".to_string())?;

        let mut entities: BTreeMap<String, Entity> = BTreeMap::new();
        let mut link_count = 0usize;
        for (key_node, value_node) in mapping_pairs(jobs_map)? {
            if has_opaque(key_node) {
                return Err(format!(
                    "Unsupported YAML job key at line {}.",
                    index.line_of(key_node.start_byte())
                ));
            }
            let job_id = scalar(key_node, text).ok_or_else(|| {
                format!(
                    "Unsupported YAML job key at line {}.",
                    index.line_of(key_node.start_byte())
                )
            })?;
            if job_id.is_empty() {
                return Err("Workflow job ID is empty.".into());
            }
            if entities.contains_key(&job_id) {
                return Err(format!("Duplicate job ID '{job_id}'."));
            }
            if entities.len() >= MAX_ENTITIES {
                return Err("Workflow has too many jobs.".into());
            }
            let value_node =
                value_node.ok_or_else(|| format!("Job '{job_id}' has no definition."))?;
            if has_opaque(value_node) {
                return Err(format!(
                    "Unsupported YAML syntax in job '{job_id}' at line {}.",
                    index.line_of(value_node.start_byte())
                ));
            }
            let job_map = as_mapping(value_node)
                .ok_or_else(|| format!("Job '{job_id}' must be a mapping."))?;
            let start_line = index.line_of(key_node.start_byte());
            let end_line = index.end_line(
                text,
                key_node.start_byte(),
                value_node.end_byte().max(key_node.end_byte()),
            );
            let mut entity = Entity {
                id: job_id.clone(),
                kind: "job".into(),
                label: job_id.clone(),
                line: start_line,
                end: end_line,
                ..Default::default()
            };
            let mut seen_props = BTreeSet::new();
            let mut seen_deps = BTreeSet::new();
            for (prop_key, prop_value) in mapping_pairs(job_map)? {
                if has_opaque(prop_key) {
                    continue;
                }
                let Some(prop) = scalar(prop_key, text) else {
                    continue;
                };
                if prop != "name" && prop != "needs" {
                    continue;
                }
                if !seen_props.insert(prop.clone()) {
                    return Err(format!("Duplicate '{prop}' in job '{job_id}'."));
                }
                let prop_value =
                    prop_value.ok_or_else(|| format!("Job '{job_id}' has an empty '{prop}'."))?;
                match prop.as_str() {
                    "name" => {
                        if has_opaque(prop_value) {
                            return Err(format!(
                                "Unsupported YAML syntax in name of job '{job_id}'."
                            ));
                        }
                        let Some(name) = scalar(prop_value, text) else {
                            return Err(format!("Job '{job_id}' name must be a scalar."));
                        };
                        if !is_null(&name, prop_value.kind()) && !name.is_empty() {
                            let line = index.line_of(prop_value.start_byte());
                            entity.label = name.clone();
                            entity.fields.insert("name".into(), name);
                            entity.evidence.insert("name".into(), line);
                        }
                    }
                    "needs" => {
                        let needs = parse_needs(prop_value, &job_id, text, &index)?;
                        for (dependency, line) in needs {
                            if seen_deps.insert(dependency.clone()) {
                                link_count += 1;
                                if link_count > MAX_LINKS {
                                    return Err("Workflow has too many job links.".into());
                                }
                                entity.links.insert(dependency.clone(), dependency.clone());
                                entity.evidence.insert(dependency, line);
                            }
                        }
                    }
                    _ => {}
                }
            }
            entities.insert(job_id, entity);
        }

        for (job_id, entity) in &entities {
            for dependency in entity.links.keys() {
                if !entities.contains_key(dependency) {
                    return Err(format!("Job '{job_id}' needs unknown job '{dependency}'."));
                }
            }
        }
        check_cycles(&entities)?;
        Ok(entities.into_values().collect())
    }

    fn parse_needs(
        node: Node<'_>,
        job_id: &str,
        text: &str,
        index: &LineIndex,
    ) -> Result<Vec<(String, u32)>, String> {
        if has_opaque(node) {
            return Err(format!(
                "Unsupported YAML syntax in needs of job '{job_id}'."
            ));
        }
        let node = unwrap(node);
        if let Some(sequence) = as_sequence(node) {
            let mut out = Vec::new();
            for item in children(sequence) {
                let item = unwrap(item);
                if has_opaque(item) {
                    return Err(format!(
                        "Unsupported YAML syntax in needs of job '{job_id}'."
                    ));
                }
                let Some(dep) = scalar(item, text) else {
                    return Err(format!("Job '{job_id}' has a non-scalar needs entry."));
                };
                validate_need(&dep, item.kind(), job_id)?;
                out.push((dep, index.line_of(item.start_byte())));
            }
            Ok(out)
        } else if let Some(dep) = scalar(node, text) {
            validate_need(&dep, node.kind(), job_id)?;
            Ok(vec![(dep, index.line_of(node.start_byte()))])
        } else {
            Err(format!(
                "Job '{job_id}' needs must be a job ID or a sequence of job IDs."
            ))
        }
    }

    fn validate_need(dep: &str, kind: &str, job_id: &str) -> Result<(), String> {
        if dep.is_empty() || is_null(dep, kind) {
            return Err(format!("Job '{job_id}' has an empty needs entry."));
        }
        if dep.contains("${{") || dep.contains("}}") {
            return Err(format!("Job '{job_id}' uses non-literal needs '{dep}'."));
        }
        if dep.contains(['\n', '\r']) {
            return Err(format!("Job '{job_id}' uses multiline needs syntax."));
        }
        Ok(())
    }

    fn check_cycles(entities: &BTreeMap<String, Entity>) -> Result<(), String> {
        let neighbors: BTreeMap<&str, Vec<&str>> = entities
            .iter()
            .map(|(id, entity)| {
                (
                    id.as_str(),
                    entity.links.keys().map(String::as_str).collect::<Vec<_>>(),
                )
            })
            .collect();
        let mut state: BTreeMap<&str, u8> = entities.keys().map(|k| (k.as_str(), 0)).collect();
        for start in entities.keys() {
            if state.get(start.as_str()).copied().unwrap_or(0) != 0 {
                continue;
            }
            state.insert(start.as_str(), 1);
            let mut path = vec![start.as_str()];
            let mut frames = vec![0usize];
            while !frames.is_empty() {
                let frame = frames.len() - 1;
                let current = path[frame];
                let list = neighbors.get(current).map(Vec::as_slice).unwrap_or(&[]);
                if frames[frame] < list.len() {
                    let next = list[frames[frame]];
                    frames[frame] += 1;
                    let seen = state.get(next).copied().unwrap_or(0);
                    if seen == 1 {
                        let pos = path.iter().position(|&n| n == next).unwrap_or(0);
                        let mut cycle = path[pos..].to_vec();
                        cycle.push(next);
                        return Err(format!("Workflow job cycle: {}.", cycle.join(" -> ")));
                    }
                    if seen == 0 {
                        state.insert(next, 1);
                        path.push(next);
                        frames.push(0);
                    }
                } else {
                    state.insert(current, 2);
                    path.pop();
                    frames.pop();
                }
            }
        }
        Ok(())
    }

    fn children<'a>(node: Node<'a>) -> Vec<Node<'a>> {
        let mut cursor = node.walk();
        node.named_children(&mut cursor)
            .filter(|n| n.kind() != "comment")
            .collect()
    }

    fn unwrap<'a>(mut node: Node<'a>) -> Node<'a> {
        loop {
            let kind = node.kind();
            let transparent = matches!(
                kind,
                "block_node"
                    | "flow_node"
                    | "document"
                    | "block_sequence_item"
                    | "flow_sequence_entry"
            );
            if !transparent {
                return node;
            }
            let kids = children(node);
            if kids.len() == 1 {
                node = kids[0];
            } else {
                return node;
            }
        }
    }

    fn root_mapping<'a>(node: Node<'a>) -> Option<Node<'a>> {
        let node = unwrap(node);
        if is_mapping_kind(node.kind()) {
            return Some(node);
        }
        for child in children(node) {
            if let Some(found) = root_mapping(child) {
                return Some(found);
            }
        }
        None
    }

    fn is_mapping_kind(kind: &str) -> bool {
        kind.contains("mapping") && !kind.contains("pair")
    }

    fn is_sequence_kind(kind: &str) -> bool {
        kind.contains("sequence") && !kind.contains("item") && !kind.contains("entry")
    }

    fn as_mapping(node: Node<'_>) -> Option<Node<'_>> {
        let node = unwrap(node);
        is_mapping_kind(node.kind()).then_some(node)
    }

    fn as_sequence(node: Node<'_>) -> Option<Node<'_>> {
        let node = unwrap(node);
        is_sequence_kind(node.kind()).then_some(node)
    }

    fn mapping_pairs<'a>(mapping: Node<'a>) -> Result<Vec<(Node<'a>, Option<Node<'a>>)>, String> {
        let mut out = Vec::new();
        for child in children(mapping) {
            if !child.kind().contains("pair") {
                continue;
            }
            if let Some(key) = child.child_by_field_name("key") {
                out.push((key, child.child_by_field_name("value")));
            } else {
                let kids = children(child);
                if kids.is_empty() {
                    continue;
                }
                let key = kids[0];
                let value = if kids.len() > 1 {
                    Some(kids[kids.len() - 1])
                } else {
                    None
                };
                out.push((key, value));
            }
        }
        Ok(out)
    }

    fn mapping_value<'a>(
        mapping: Node<'a>,
        wanted: &str,
        text: &str,
    ) -> Result<Option<Node<'a>>, String> {
        let mut found = None;
        for (key, value) in mapping_pairs(mapping)? {
            if has_opaque(key) {
                continue;
            }
            let Some(name) = scalar(key, text) else {
                continue;
            };
            if name == wanted {
                if found.is_some() {
                    return Err(format!("Duplicate '{wanted}' key in workflow."));
                }
                found = value;
            }
        }
        Ok(found)
    }

    fn has_opaque(node: Node<'_>) -> bool {
        let kind = node.kind();
        if kind.contains("anchor") || kind.contains("alias") || kind.contains("tag") {
            return true;
        }
        let mut cursor = node.walk();
        node.named_children(&mut cursor).any(has_opaque)
    }

    fn scalar(node: Node<'_>, text: &str) -> Option<String> {
        let node = unwrap(node);
        let kind = node.kind();
        if !(kind.contains("scalar")
            || matches!(kind, "boolean" | "integer" | "float" | "null" | "string"))
        {
            return None;
        }
        let raw = &text[node.byte_range()];
        Some(decode_scalar(raw, kind))
    }

    fn decode_scalar(raw: &str, kind: &str) -> String {
        let raw = raw.trim();
        let single = kind.contains("single") || (raw.starts_with('\'') && raw.ends_with('\''));
        if single && raw.len() >= 2 {
            return raw[1..raw.len() - 1].replace("''", "'");
        }
        let double = kind.contains("double") || (raw.starts_with('"') && raw.ends_with('"'));
        if double && raw.len() >= 2 {
            return unescape_double(&raw[1..raw.len() - 1]);
        }
        raw.to_string()
    }

    fn unescape_double(raw: &str) -> String {
        let mut out = String::new();
        let mut chars = raw.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('0') => out.push('\0'),
                Some('a') => out.push('\u{7}'),
                Some('b') => out.push('\u{8}'),
                Some('v') => out.push('\u{b}'),
                Some('f') => out.push('\u{c}'),
                Some('e') => out.push('\u{1b}'),
                Some(' ') => out.push(' '),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('/') => out.push('/'),
                Some('x') => push_hex(&mut out, &mut chars, 2),
                Some('u') => push_hex(&mut out, &mut chars, 4),
                Some('U') => push_hex(&mut out, &mut chars, 8),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        }
        out
    }

    fn push_hex(out: &mut String, chars: &mut std::str::Chars<'_>, digits: usize) {
        let mut raw = String::new();
        for _ in 0..digits {
            match chars.next() {
                Some(c) if c.is_ascii_hexdigit() => raw.push(c),
                Some(c) => {
                    out.push_str("\\u{");
                    out.push_str(&raw);
                    out.push('}');
                    out.push(c);
                    return;
                }
                None => break,
            }
        }
        if let Ok(code) = u32::from_str_radix(&raw, 16)
            && let Some(c) = char::from_u32(code)
        {
            out.push(c);
        }
    }

    fn is_null(text: &str, kind: &str) -> bool {
        kind.contains("null") || text == "~" || text.eq_ignore_ascii_case("null")
    }

    fn first_error(node: Node<'_>) -> Option<tree_sitter::Point> {
        if node.is_error() || node.is_missing() {
            return Some(node.start_position());
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if let Some(point) = first_error(child) {
                return Some(point);
            }
        }
        None
    }
}
#[cfg(all(test, feature = "syntax"))]
mod workflow_tests {
    use super::*;

    #[test]
    fn empty_text_has_no_entities() {
        assert_eq!(extract("").unwrap(), vec![]);
        assert_eq!(extract(" \n\t").unwrap(), vec![]);
    }

    #[test]
    fn extracts_jobs_needs_and_exact_evidence() {
        let text = "name: CI\non: [push]\njobs:\n  build:\n    runs-on: ubuntu-latest\n  test:\n    needs: build\n    runs-on: ubuntu-latest\n  lint:\n    name: Lint\n    runs-on: ubuntu-latest\n  deploy:\n    name: Deploy\n    needs: [test, lint]\n    runs-on: ubuntu-latest\n";
        let entities = extract(text).unwrap();
        assert_eq!(entities.len(), 4);
        let deploy = entities.iter().find(|e| e.id == "deploy").unwrap();
        assert_eq!(deploy.kind, "job");
        assert_eq!(deploy.label, "Deploy");
        assert_eq!(
            deploy.fields.get("name").map(String::as_str),
            Some("Deploy")
        );
        assert_eq!((deploy.line, deploy.end), (12, 15));
        assert_eq!(deploy.links.get("test"), Some(&"test".to_string()));
        assert_eq!(deploy.links.get("lint"), Some(&"lint".to_string()));
        assert_eq!(deploy.links.len(), 2);
        assert_eq!(deploy.evidence.get("test"), Some(&14));
        assert_eq!(deploy.evidence.get("lint"), Some(&14));
        assert_eq!(deploy.evidence.get("name"), Some(&13));
        let test = entities.iter().find(|e| e.id == "test").unwrap();
        assert_eq!(test.links.get("build"), Some(&"build".to_string()));
        assert_eq!(test.evidence.get("build"), Some(&7));
        let build = entities.iter().find(|e| e.id == "build").unwrap();
        assert!(build.links.is_empty());
    }

    #[test]
    fn sequence_reordering_and_duplicates_do_not_add_edges() {
        let text = "jobs:\n  a:\n    needs: [b, c, b]\n  b:\n    needs:\n      - c\n  c: {}\n";
        let entities = extract(text).unwrap();
        let a = entities.iter().find(|e| e.id == "a").unwrap();
        assert_eq!(a.links.len(), 2);
        assert_eq!(a.evidence.get("b"), Some(&3));
        assert_eq!(a.evidence.get("c"), Some(&3));
        let b = entities.iter().find(|e| e.id == "b").unwrap();
        assert_eq!(b.links.get("c"), Some(&"c".to_string()));
        assert_eq!(b.evidence.get("c"), Some(&6));
        let c = entities.iter().find(|e| e.id == "c").unwrap();
        assert!(c.links.is_empty());
    }

    #[test]
    fn missing_reference_and_cycle_are_errors() {
        let missing = "jobs:\n  deploy:\n    needs: ghost\n";
        let err = extract(missing).unwrap_err();
        assert!(err.contains("deploy") && err.contains("ghost"), "{err}");
        let cycle = "jobs:\n  a:\n    needs: b\n  b:\n    needs: a\n";
        let err = extract(cycle).unwrap_err();
        assert!(err.contains("cycle"), "{err}");
    }

    #[test]
    fn malformed_duplicate_and_unsupported_workflows_are_errors() {
        let malformed = "jobs:\n  build:\n    needs: [test\n";
        assert!(extract(malformed).is_err());
        let duplicate = "jobs:\n  build: {}\n  build: {}\n";
        assert!(extract(duplicate).unwrap_err().contains("Duplicate"));
        let expression = "jobs:\n  a:\n    needs: ${{ matrix.job }}\n";
        assert!(extract(expression).unwrap_err().contains("non-literal"));
        let anchor = "jobs:\n  a: &job\n    needs: b\n  b: *job\n";
        assert!(extract(anchor).unwrap_err().contains("Unsupported"));
        let unsupported = "hello world";
        assert!(extract(unsupported).is_err());
    }

    fn revision(old: &str, new: &str) -> Result<Vec<crate::lens::model::Change>, String> {
        crate::lens::model::compare(extract(old)?, extract(new)?)
    }

    #[test]
    fn revision_pair_covers_added_and_deleted_jobs() {
        let old = "jobs:\n  build:\n    runs-on: ubuntu-latest\n";
        let new = "jobs:\n  build:\n    runs-on: ubuntu-latest\n  test:\n    needs: build\n    runs-on: ubuntu-latest\n";
        let changes = revision(old, new).unwrap();
        assert_eq!(changes.len(), 1);
        assert!(changes[0].old.is_none());
        let added = changes[0].new.as_ref().unwrap();
        assert_eq!(added.id, "test");
        assert_eq!(added.links.get("build").map(String::as_str), Some("build"));

        let removed = revision(new, old).unwrap();
        assert_eq!(removed.len(), 1);
        assert!(removed[0].new.is_none());
        assert_eq!(removed[0].old.as_ref().unwrap().id, "test");
    }

    #[test]
    fn display_name_change_on_same_job_id_is_a_change_not_add_remove() {
        let old = "jobs:\n  build:\n    name: Build\n    runs-on: ubuntu-latest\n";
        let new = "jobs:\n  build:\n    name: Compile\n    runs-on: ubuntu-latest\n";
        let changes = revision(old, new).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.old.as_ref().unwrap().id, "build");
        assert_eq!(change.new.as_ref().unwrap().id, "build");
        assert_eq!(change.old.as_ref().unwrap().label, "Build");
        assert_eq!(change.new.as_ref().unwrap().label, "Compile");
        assert_eq!(
            change
                .old
                .as_ref()
                .unwrap()
                .fields
                .get("name")
                .map(String::as_str),
            Some("Build")
        );
        assert_eq!(
            change
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("name")
                .map(String::as_str),
            Some("Compile")
        );
    }

    #[test]
    fn needs_reordering_adds_no_edges_or_changes() {
        let old = "jobs:\n  lint: {}\n  test: {}\n  deploy:\n    needs: [test, lint]\n";
        let new =
            "jobs:\n  deploy:\n    needs:\n      - lint\n      - test\n  test: {}\n  lint: {}\n";
        assert!(revision(old, new).unwrap().is_empty());
        let deploy = extract(new)
            .unwrap()
            .into_iter()
            .find(|entity| entity.id == "deploy")
            .unwrap();
        assert_eq!(deploy.links.len(), 2);
        assert_eq!(deploy.links.get("lint").map(String::as_str), Some("lint"));
        assert_eq!(deploy.links.get("test").map(String::as_str), Some("test"));
    }

    #[test]
    fn parallel_branch_fan_in_and_independent_jobs() {
        let old = "jobs:\n  build: {}\n  test1:\n    needs: build\n  test2:\n    needs: build\n  deploy:\n    needs: [test1, test2]\n  notify: {}\n";
        let entities = extract(old).unwrap();
        let by_id = |id: &str| entities.iter().find(|entity| entity.id == id).unwrap();
        assert_eq!(by_id("test1").links.len(), 1);
        assert_eq!(
            by_id("test1").links.get("build").map(String::as_str),
            Some("build")
        );
        assert_eq!(by_id("test2").links.len(), 1);
        assert!(by_id("notify").links.is_empty());
        assert_eq!(by_id("deploy").links.len(), 2);
        assert!(revision(old, old).unwrap().is_empty());

        let new = "jobs:\n  build: {}\n  test1:\n    needs: build\n  test2:\n    needs: build\n  deploy:\n    needs: [test1, test2, notify]\n  notify: {}\n";
        let changes = revision(old, new).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.item().id, "deploy");
        assert_eq!(change.old.as_ref().unwrap().links.len(), 2);
        assert_eq!(change.new.as_ref().unwrap().links.len(), 3);
        assert_eq!(
            change
                .new
                .as_ref()
                .unwrap()
                .links
                .get("notify")
                .map(String::as_str),
            Some("notify")
        );
    }

    #[test]
    fn added_lint_to_deploy_edge_is_exactly_one_new_link() {
        let old = "jobs:\n  lint: {}\n  test: {}\n  deploy:\n    needs: [test]\n";
        let new = "jobs:\n  lint: {}\n  test: {}\n  deploy:\n    needs: [test, lint]\n";
        let changes = revision(old, new).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.old.as_ref().unwrap().id, "deploy");
        assert_eq!(change.new.as_ref().unwrap().id, "deploy");
        let old_deploy = change.old.as_ref().unwrap();
        let new_deploy = change.new.as_ref().unwrap();
        assert_eq!(new_deploy.links.len(), old_deploy.links.len() + 1);
        assert!(!old_deploy.links.contains_key("lint"));
        assert_eq!(
            new_deploy.links.get("lint").map(String::as_str),
            Some("lint")
        );
        assert_eq!(new_deploy.evidence.get("lint"), Some(&5));
        assert_eq!(change.side, crate::domain::Side::Right);
    }

    #[test]
    fn revision_pairs_reject_missing_cycles_invalid_yaml_and_unsupported_syntax() {
        let valid = "jobs:\n  build: {}\n  deploy:\n    needs: build\n";
        let missing = "jobs:\n  build: {}\n  deploy:\n    needs: ghost\n";
        assert!(revision(valid, missing).unwrap_err().contains("ghost"));

        let cycle = "jobs:\n  a:\n    needs: b\n  b:\n    needs: a\n";
        assert!(revision(valid, cycle).unwrap_err().contains("cycle"));
        assert!(revision(cycle, valid).unwrap_err().contains("cycle"));

        let invalid = "jobs:\n  build:\n    needs: [test\n";
        assert!(revision(valid, invalid).is_err());
        let anchor = "jobs:\n  a: &job\n    needs: b\n  b: *job\n";
        assert!(revision(valid, anchor).unwrap_err().contains("Unsupported"));
        let expression = "jobs:\n  a:\n    needs: ${{ matrix.job }}\n";
        assert!(
            revision(valid, expression)
                .unwrap_err()
                .contains("non-literal")
        );
    }
}
