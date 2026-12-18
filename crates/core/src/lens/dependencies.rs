//! Cargo.lock extraction for the dependencies lens.

use super::model::Entity;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Default)]
struct Layout {
    header_line: u32,
    name_line: Option<u32>,
    version_line: Option<u32>,
    source_line: Option<u32>,
    dependencies_line: Option<u32>,
    dependency_lines: Vec<u32>,
    end_line: u32,
}

struct Package {
    name: String,
    version: String,
    source: Option<String>,
    deps: Vec<String>,
    kind: &'static str,
    layout: Option<Layout>,
    id: String,
}

struct DepSpec {
    name: String,
    version: Option<String>,
    source: Option<String>,
}

fn is_table_header(line: &str) -> bool {
    line.trim_start().starts_with('[')
}

fn is_package_header(line: &str) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("[[") else {
        return false;
    };
    let Some(end) = rest.find("]]") else {
        return false;
    };
    rest[..end].trim() == "package"
}

fn field_key(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let eq = trimmed.find('=')?;
    let key = trimmed[..eq].trim();
    matches!(key, "name" | "version" | "source" | "dependencies").then_some(key)
}

fn dependency_lines(
    lines: &[&str],
    start: usize,
    end_exclusive: usize,
    start_col: usize,
) -> Vec<u32> {
    let mut out = Vec::new();
    let mut open = false;
    let mut expect_item = true;
    for (idx, &line) in lines.iter().enumerate().take(end_exclusive).skip(start) {
        let from = if idx == start { start_col } else { 0 };
        if from > line.len() {
            continue;
        }
        let mut chars = line[from..].chars();
        while let Some(c) = chars.next() {
            match c {
                '#' => break,
                '[' if !open => {
                    open = true;
                    expect_item = true;
                }
                ']' if open => return out,
                ',' if open => expect_item = true,
                '"' | '\'' if open => {
                    if expect_item {
                        out.push((idx + 1) as u32);
                        expect_item = false;
                    }
                    if c == '\'' {
                        for n in chars.by_ref() {
                            if n == '\'' {
                                break;
                            }
                        }
                    } else {
                        while let Some(n) = chars.next() {
                            if n == '\\' {
                                chars.next();
                            } else if n == '"' {
                                break;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn layouts(text: &str) -> Vec<Layout> {
    let lines: Vec<&str> = text.lines().collect();
    let mut headers = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if is_table_header(line) {
            headers.push((i, is_package_header(line)));
        }
    }
    let mut out = Vec::new();
    for (h, (start, is_package)) in headers.iter().enumerate() {
        if !*is_package {
            continue;
        }
        let end_exclusive = headers.get(h + 1).map(|(i, _)| *i).unwrap_or(lines.len());
        let mut layout = Layout {
            header_line: (*start + 1) as u32,
            end_line: (*start + 1) as u32,
            ..Default::default()
        };
        let mut last_content = (*start + 1) as u32;
        for i in *start..end_exclusive {
            let raw = lines[i];
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                last_content = (i + 1) as u32;
            }
            if i == *start {
                continue;
            }
            let Some(key) = field_key(raw) else {
                continue;
            };
            let line_no = (i + 1) as u32;
            match key {
                "name" if layout.name_line.is_none() => layout.name_line = Some(line_no),
                "version" if layout.version_line.is_none() => layout.version_line = Some(line_no),
                "source" if layout.source_line.is_none() => layout.source_line = Some(line_no),
                "dependencies" if layout.dependencies_line.is_none() => {
                    layout.dependencies_line = Some(line_no);
                    if let Some(eq) = raw.find('=') {
                        layout.dependency_lines =
                            dependency_lines(&lines, i, end_exclusive, eq + 1);
                    }
                }
                _ => {}
            }
        }
        layout.end_line = last_content;
        out.push(layout);
    }
    out
}

fn parse_dependency(raw: &str) -> Result<DepSpec, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Err("empty dependency entry".into());
    }
    let (head, source) = if text.ends_with(')') {
        let open = text
            .rfind('(')
            .ok_or_else(|| format!("unsupported dependency entry: {raw}"))?;
        let source = text[open + 1..text.len() - 1].trim();
        if source.is_empty() || source.contains('(') || source.contains(')') {
            return Err(format!("unsupported dependency entry: {raw}"));
        }
        (text[..open].trim_end(), Some(source.to_string()))
    } else {
        if text.contains('(') || text.contains(')') {
            return Err(format!("unsupported dependency entry: {raw}"));
        }
        (text, None)
    };
    let parts: Vec<&str> = head.split_whitespace().collect();
    let (name, version) = match (parts.as_slice(), &source) {
        ([name], None) => (*name, None),
        ([name, version], None) => (*name, Some((*version).to_string())),
        ([name, version], Some(_)) => (*name, Some((*version).to_string())),
        _ => return Err(format!("unsupported dependency entry: {raw}")),
    };
    Ok(DepSpec {
        name: name.to_string(),
        version,
        source,
    })
}

fn packages_in(text: &str) -> Result<Vec<Entity>, String> {
    if text.trim().is_empty() {
        return Ok(vec![]);
    }
    let value: toml::Value =
        toml::from_str(text).map_err(|e| format!("invalid Cargo.lock: {e}"))?;
    let root = value
        .as_table()
        .ok_or_else(|| "invalid Cargo.lock: expected a table".to_string())?;
    let raw_packages = match root.get("package") {
        None => return Ok(vec![]),
        Some(value) => value
            .as_array()
            .ok_or_else(|| "invalid Cargo.lock: package must be an array of tables".to_string())?,
    };
    if raw_packages.is_empty() {
        return Ok(vec![]);
    }

    let layouts = layouts(text);
    let mut packages = Vec::with_capacity(raw_packages.len());
    for (index, item) in raw_packages.iter().enumerate() {
        let table = item
            .as_table()
            .ok_or_else(|| format!("invalid Cargo.lock: package {} is not a table", index + 1))?;
        let name = table
            .get("name")
            .and_then(|value| value.as_str())
            .ok_or_else(|| format!("invalid Cargo.lock: package {} is missing name", index + 1))?
            .to_string();
        let version = table
            .get("version")
            .and_then(|value| value.as_str())
            .ok_or_else(|| {
                format!(
                    "invalid Cargo.lock: package {} is missing version",
                    index + 1
                )
            })?
            .to_string();
        let source = match table.get("source") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .ok_or_else(|| {
                        format!(
                            "invalid Cargo.lock: package {} has a non-string source",
                            index + 1
                        )
                    })?
                    .to_string(),
            ),
        };
        let deps = match table.get("dependencies") {
            None => Vec::new(),
            Some(value) => {
                let array = value.as_array().ok_or_else(|| {
                    format!(
                        "invalid Cargo.lock: package {} dependencies must be an array",
                        index + 1
                    )
                })?;
                let mut deps = Vec::with_capacity(array.len());
                for dep in array {
                    let dep = dep.as_str().ok_or_else(|| {
                        format!(
                            "invalid Cargo.lock: package {} has a non-string dependency",
                            index + 1
                        )
                    })?;
                    deps.push(dep.to_string());
                }
                deps
            }
        };
        let kind = if source.is_none() { "path" } else { "crate" };
        packages.push(Package {
            name,
            version,
            source,
            deps,
            kind,
            layout: layouts.get(index).cloned(),
            id: String::new(),
        });
    }

    let mut counts: HashMap<String, usize> = HashMap::new();
    for package in &mut packages {
        let counter = counts
            .entry(format!("{}\0{}", package.kind, package.name))
            .or_insert(0);
        *counter += 1;
        package.id = if *counter == 1 {
            format!("{}:{}", package.kind, package.name)
        } else {
            format!("{}:{}#{}", package.kind, package.name, *counter)
        };
    }

    let mut entities: Vec<Entity> = packages
        .iter()
        .map(|package| {
            let layout = package.layout.as_ref();
            let header_line = layout.map(|l| l.header_line).unwrap_or(1);
            let name_line = layout.and_then(|l| l.name_line).unwrap_or(header_line);
            let end_line = layout
                .map(|l| l.end_line.max(name_line))
                .unwrap_or(name_line);
            let mut fields = BTreeMap::new();
            let mut evidence = BTreeMap::new();
            fields.insert("version".to_string(), package.version.clone());
            evidence.insert(
                "version".to_string(),
                layout.and_then(|l| l.version_line).unwrap_or(name_line),
            );
            if let Some(source) = &package.source {
                fields.insert("source".to_string(), source.clone());
                evidence.insert(
                    "source".to_string(),
                    layout.and_then(|l| l.source_line).unwrap_or(name_line),
                );
            }
            Entity {
                id: package.id.clone(),
                kind: package.kind.to_string(),
                label: package.name.clone(),
                fields,
                links: BTreeMap::new(),
                line: name_line,
                end: end_line,
                evidence,
            }
        })
        .collect();

    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, package) in packages.iter().enumerate() {
        by_name.entry(package.name.clone()).or_default().push(index);
    }

    for package in &packages {
        for (dep_index, raw_dep) in package.deps.iter().enumerate() {
            let spec = parse_dependency(raw_dep)?;
            let mut candidates = Vec::new();
            if let Some(indices) = by_name.get(&spec.name) {
                for &candidate in indices {
                    let package = &packages[candidate];
                    if let Some(version) = &spec.version
                        && package.version.as_str() != version.as_str()
                    {
                        continue;
                    }
                    if let Some(source) = &spec.source
                        && package.source.as_deref() != Some(source.as_str())
                    {
                        continue;
                    }
                    candidates.push(candidate);
                }
            }
            if candidates.is_empty() {
                return Err(format!(
                    "unsupported dependency entry in {}: {raw_dep}",
                    package.name
                ));
            }
            if package.kind != "path" {
                continue;
            }
            let line = package
                .layout
                .as_ref()
                .map(|layout| {
                    layout
                        .dependency_lines
                        .get(dep_index)
                        .copied()
                        .or(layout.dependencies_line)
                        .or(layout.name_line)
                        .unwrap_or(layout.header_line)
                })
                .unwrap_or(1);
            for target in candidates {
                if packages[target].kind != "crate" {
                    continue;
                }
                let entity = &mut entities[target];
                if !entity.links.contains_key(&package.id) {
                    entity.links.insert(package.id.clone(), package.id.clone());
                    entity.evidence.insert(package.id.clone(), line);
                }
            }
        }
    }

    Ok(entities)
}

/// A lockfile can contain several versions of a crate. Compare the full
/// set for each name so a reordered package block never looks like a bump.
pub fn extract(text: &str) -> Result<Vec<Entity>, String> {
    let mut groups = BTreeMap::<String, Vec<Entity>>::new();
    for e in packages_in(text)? {
        let key = format!("{}:{}", e.kind, e.label);
        groups.entry(key).or_default().push(e);
    }
    let mut out = Vec::new();
    for (id, group) in groups {
        if group.len() > 1 && group[0].kind == "path" {
            return Err("Ambiguous path package name.".into());
        }
        let mut item = if group.len() == 1 {
            group.into_iter().next().unwrap()
        } else {
            // Key each version to its own source and line so a bump or a
            // swapped source anchors on the entry that changed.
            let first = &group[0];
            let mut fields = BTreeMap::new();
            let mut links = BTreeMap::new();
            let mut evidence = BTreeMap::new();
            let mut occurrences: HashMap<String, usize> = HashMap::new();
            for entry in &group {
                let version = entry.fields.get("version").cloned().unwrap_or_default();
                let count = occurrences.entry(version.clone()).or_insert(0);
                *count += 1;
                let key = if *count == 1 {
                    format!("version {version}")
                } else {
                    format!("version {version} #{}", *count)
                };
                let source = entry.fields.get("source").cloned().unwrap_or_default();
                fields.insert(key.clone(), source);
                if let Some(&line) = entry.evidence.get("version") {
                    evidence.insert(key, line);
                }
                for (key, value) in &entry.links {
                    links.entry(key.clone()).or_insert_with(|| value.clone());
                }
                for (key, &number) in &entry.evidence {
                    evidence.entry(key.clone()).or_insert(number);
                }
            }
            let mut item = first.clone();
            item.fields = fields;
            item.links = links;
            item.evidence = evidence;
            item.line = first.line;
            item.end = first.end.max(first.line);
            item
        };
        item.id = id;
        out.push(item);
    }
    Ok(out)
}

/// Compares two version strings for display order.
///
/// Numeric dot-separated components compare by value, so `2.0.0` sorts before `10.0.0`.
/// Pre-release labels follow SemVer precedence (`1.0.0-alpha` before `1.0.0`), and build
/// metadata after `+` is ignored. A trailing ` #N` duplicate suffix is stripped before
/// comparing versions and used as a numeric tiebreak, so absent copies sort before duplicates.
/// Non-numeric components compare lexically.
pub fn compare_version_str(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, a_duplicate) = split_duplicate_suffix(a);
    let (b, b_duplicate) = split_duplicate_suffix(b);
    compare_version_plain(a, b).then_with(|| a_duplicate.cmp(&b_duplicate))
}

/// Splits a generated `version #N` field key into its version and duplicate number.
fn split_duplicate_suffix(value: &str) -> (&str, u32) {
    if let Some((version, suffix)) = value.rsplit_once(" #")
        && !suffix.is_empty()
        && suffix.bytes().all(|c| c.is_ascii_digit())
    {
        return (version, suffix.parse().unwrap_or(u32::MAX));
    }
    (value, 0)
}

fn compare_version_plain(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let a = a.split('+').next().unwrap_or(a);
    let b = b.split('+').next().unwrap_or(b);
    let (a_core, a_pre) = match a.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (a, None),
    };
    let (b_core, b_pre) = match b.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (b, None),
    };
    compare_version_parts(a_core, b_core).then_with(|| match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => compare_prerelease(a, b),
    })
}

fn compare_version_parts(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut a = a.split('.');
    let mut b = b.split('.');
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (Some(x), Some(y)) => {
                let order = compare_identifier(x, y);
                if order != Ordering::Equal {
                    return order;
                }
            }
            // Missing components count as zero, so `1.2` equals `1.2.0`.
            (Some(x), None) => {
                let order = compare_identifier(x, "0");
                if order != Ordering::Equal {
                    return order;
                }
            }
            (None, Some(y)) => {
                let order = compare_identifier("0", y);
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

fn is_numeric(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit())
}

fn compare_identifier(a: &str, b: &str) -> std::cmp::Ordering {
    if is_numeric(a) && is_numeric(b) {
        let a = a.trim_start_matches('0');
        let b = b.trim_start_matches('0');
        return a.len().cmp(&b.len()).then_with(|| a.cmp(b));
    }
    a.cmp(b)
}

fn compare_prerelease(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut a = a.split('.');
    let mut b = b.split('.');
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = match (is_numeric(x), is_numeric(y)) {
                    (true, true) => compare_identifier(x, y),
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => x.cmp(y),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens::model::compare;

    #[test]
    fn version_display_order_compares_numerically_and_by_prerelease() {
        use std::cmp::Ordering;
        let mut versions = vec![
            "10.0.0",
            "2.0.0",
            "1.10.0",
            "1.2.0",
            "1.0.0-beta",
            "1.0.0-alpha.2",
            "1.0.0-alpha.1",
            "1.0.0-alpha",
            "1.0.0",
        ];
        versions.sort_by(|a, b| compare_version_str(a, b));
        assert_eq!(
            versions,
            vec![
                "1.0.0-alpha",
                "1.0.0-alpha.1",
                "1.0.0-alpha.2",
                "1.0.0-beta",
                "1.0.0",
                "1.2.0",
                "1.10.0",
                "2.0.0",
                "10.0.0",
            ]
        );
        assert_eq!(compare_version_str("2.0.0", "10.0.0"), Ordering::Less);
        assert_eq!(
            compare_version_str("1.0.0+build1", "1.0.0+build2"),
            Ordering::Equal
        );
        assert_eq!(compare_version_str("1.2", "1.2.0"), Ordering::Equal);
    }

    #[test]
    fn version_display_order_breaks_duplicate_suffix_ties_transitively() {
        use std::cmp::Ordering;
        let mut versions = vec!["1.0.10", "1.0.6", "1.0.5 #2", "1.0.5"];
        versions.sort_by(|a, b| compare_version_str(a, b));
        assert_eq!(versions, vec!["1.0.5", "1.0.5 #2", "1.0.6", "1.0.10"]);
        let ordered = ["1.0.5", "1.0.5 #2", "1.0.6", "1.0.10"];
        for (i, a) in ordered.iter().enumerate() {
            for (j, b) in ordered.iter().enumerate() {
                let expected = i.cmp(&j);
                assert_eq!(compare_version_str(a, b), expected, "{a} vs {b}");
            }
        }
        for i in 0..ordered.len() {
            for j in (i + 1)..ordered.len() {
                for k in (j + 1)..ordered.len() {
                    assert_eq!(compare_version_str(ordered[i], ordered[j]), Ordering::Less);
                    assert_eq!(compare_version_str(ordered[j], ordered[k]), Ordering::Less);
                    assert_eq!(compare_version_str(ordered[i], ordered[k]), Ordering::Less);
                }
            }
        }
    }

    #[test]
    fn two_versions_compare_by_name_regardless_of_order() {
        let entry = |v| {
            format!("[[package]]\nname = \"a\"\nversion = \"{v}\"\nsource = \"registry+example\"\n")
        };
        let both = extract(&(entry(1) + &entry(2))).unwrap();
        assert_eq!(both.len(), 1);
        assert!(
            compare(both.clone(), extract(&(entry(2) + &entry(1))).unwrap())
                .unwrap()
                .is_empty()
        );
        let changes = compare(extract(&entry(1)).unwrap(), both).unwrap();
        assert!(changes[0].old.is_some() && changes[0].new.is_some());
    }

    const EXAMPLE: &str = r#"version = 4

[[package]]
name = "orbit-cli"
version = "0.1.0"
dependencies = [
 "semver",
 "time 0.3.35",
 "rand 0.8.5 (registry+https://github.com/rust-lang/crates.io-index)",
]

[[package]]
name = "rand"
version = "0.8.5"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "semver"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "time"
version = "0.3.35"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "abc"
"#;

    fn by_label<'a>(entities: &'a [Entity], label: &str) -> &'a Entity {
        entities
            .iter()
            .find(|entity| entity.label == label)
            .unwrap()
    }

    #[test]
    fn empty_and_missing_packages_have_no_entities() {
        assert_eq!(extract("").unwrap(), vec![]);
        assert_eq!(extract("version = 4\n").unwrap(), vec![]);
    }

    #[test]
    fn extracts_path_and_crates_with_all_dependency_forms() {
        let entities = packages_in(EXAMPLE).unwrap();
        assert_eq!(entities.len(), 4);

        let cli = by_label(&entities, "orbit-cli");
        assert_eq!(cli.id, "path:orbit-cli");
        assert_eq!(cli.kind, "path");
        assert_eq!(cli.fields.get("version").map(String::as_str), Some("0.1.0"));
        assert!(!cli.fields.contains_key("source"));
        assert_eq!(cli.line, 4);
        assert_eq!(cli.end, 10);
        assert_eq!(cli.evidence.get("version"), Some(&5));
        assert_eq!(cli.links, BTreeMap::new());

        let semver = by_label(&entities, "semver");
        assert_eq!(semver.kind, "crate");
        assert_eq!(semver.line, 18);
        assert_eq!(semver.end, 20);
        assert_eq!(
            semver.fields.get("source").map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert_eq!(semver.evidence.get("version"), Some(&19));
        assert_eq!(semver.evidence.get("source"), Some(&20));
        assert_eq!(
            semver.links.get("path:orbit-cli").map(String::as_str),
            Some("path:orbit-cli")
        );
        assert_eq!(semver.evidence.get("path:orbit-cli"), Some(&7));

        let time = by_label(&entities, "time");
        assert_eq!(time.line, 23);
        assert_eq!(time.end, 26);
        assert_eq!(time.evidence.get("path:orbit-cli"), Some(&8));

        let rand = by_label(&entities, "rand");
        assert_eq!(rand.evidence.get("path:orbit-cli"), Some(&9));
    }

    #[test]
    fn duplicate_versions_have_distinct_ids_and_ambiguous_links_do_not_pick_one() {
        let lock = r#"[[package]]
name = "app"
version = "0.1.0"
dependencies = ["foo"]

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let entities = packages_in(lock).unwrap();
        let foos: Vec<_> = entities.iter().filter(|e| e.label == "foo").collect();
        assert_eq!(foos.len(), 2);
        assert_eq!(foos[0].id, "crate:foo");
        assert_eq!(foos[1].id, "crate:foo#2");
        assert!(foos[0].links.contains_key("path:app"));
        assert!(foos[1].links.contains_key("path:app"));
    }

    #[test]
    fn exact_version_and_source_resolve_only_the_named_package() {
        let lock = r#"[[package]]
name = "app"
version = "0.1.0"
dependencies = [
 "foo 2.0.0",
 "foo 1.0.0 (git+https://example.test/foo)",
]

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "1.0.0"
source = "git+https://example.test/foo"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let entities = packages_in(lock).unwrap();
        let foos: Vec<_> = entities.iter().filter(|e| e.label == "foo").collect();
        assert_eq!(foos.len(), 3);
        assert_eq!(
            foos[0].fields.get("source").map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert!(!foos[0].links.contains_key("path:app"));
        assert_eq!(
            foos[1].fields.get("source").map(String::as_str),
            Some("git+https://example.test/foo")
        );
        assert!(foos[1].links.contains_key("path:app"));
        assert!(foos[2].links.contains_key("path:app"));
        assert_eq!(foos[1].evidence.get("path:app"), Some(&6));
        assert_eq!(foos[2].evidence.get("path:app"), Some(&5));
    }

    #[test]
    fn malformed_and_unsupported_input_is_rejected() {
        assert!(extract("[[package]\nname = \"a\"").is_err());
        assert!(extract("[[package]]\nname = \"a\"\n").is_err());
        assert!(extract("[package]\nname = \"a\"\nversion = \"1\"\n").is_err());
        let bad_dep = r#"[[package]]
name = "app"
version = "1.0.0"
dependencies = ["foo 1.0.0 (unclosed"]
"#;
        assert!(extract(bad_dep).is_err());
        let unknown_dep = r#"[[package]]
name = "app"
version = "1.0.0"
dependencies = ["missing"]
"#;
        assert!(extract(unknown_dep).is_err());
    }

    #[test]
    fn duplicate_dependency_entries_produce_one_link() {
        let lock = r#"[[package]]
name = "app"
version = "1.0.0"
dependencies = ["foo", "foo"]

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let entities = extract(lock).unwrap();
        let foo = by_label(&entities, "foo");
        assert_eq!(foo.links.len(), 1);
        assert_eq!(foo.evidence.get("path:app"), Some(&4));
    }

    #[test]
    fn path_version_bump_reports_no_dependency_change() {
        let before = r#"[[package]]
name = "orbit-core"
version = "0.1.0"

[[package]]
name = "orbit-cli"
version = "0.1.0"
dependencies = ["semver"]

[[package]]
name = "semver"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let after = before
            .replace(
                "name = \"orbit-core\"\nversion = \"0.1.0\"",
                "name = \"orbit-core\"\nversion = \"0.2.0\"",
            )
            .replace(
                "name = \"orbit-cli\"\nversion = \"0.1.0\"",
                "name = \"orbit-cli\"\nversion = \"0.1.1\"",
            );
        let changes = compare(extract(before).unwrap(), extract(&after).unwrap()).unwrap();
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().all(|change| change.item().kind == "path"));
        assert!(
            changes
                .iter()
                .all(|change| change.old.is_some() && change.new.is_some())
        );
        assert!(changes.iter().all(|change| change.item().label != "semver"));
    }

    #[test]
    fn compare_covers_addition_removal_version_and_source_changes() {
        let before = r#"[[package]]
name = "app"
version = "1.0.0"
dependencies = ["keep", "bump", "gone", "totime"]

[[package]]
name = "bump"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "gone"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "keep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "totime"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let after = r#"[[package]]
name = "app"
version = "1.0.0"
dependencies = ["added", "bump", "keep", "totime"]

[[package]]
name = "added"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "bump"
version = "1.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "keep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "totime"
version = "1.0.0"
source = "git+https://example.test/totime"
"#;
        let changes = compare(extract(before).unwrap(), extract(after).unwrap()).unwrap();
        let labels: Vec<&str> = changes.iter().map(|c| c.item().label.as_str()).collect();
        assert_eq!(labels, vec!["added", "bump", "gone", "totime"]);
        assert!(changes[0].old.is_none() && changes[0].new.is_some());
        assert_eq!(changes[0].line, 7);
        assert!(changes[2].old.is_some() && changes[2].new.is_none());
        assert_eq!(changes[2].side, crate::domain::Side::Left);
        let bump = &changes[1];
        assert_eq!(bump.line, 13);
        assert_eq!(bump.side, crate::domain::Side::Right);
        let totime = &changes[3];
        assert_eq!(totime.line, 24);
        assert_eq!(totime.side, crate::domain::Side::Right);
    }

    #[test]
    fn link_only_change_points_at_the_changed_dependency_entry() {
        let before = r#"[[package]]
name = "app"
version = "1.0.0"

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let after = r#"[[package]]
name = "app"
version = "1.0.0"
dependencies = ["foo"]

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let changes = compare(extract(before).unwrap(), extract(after).unwrap()).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.item().label, "foo");
        assert_eq!(change.side, crate::domain::Side::Right);
        assert_eq!(change.line, 4);
    }

    #[test]
    fn unchanged_lockfile_produces_no_changes() {
        let lock = r#"[[package]]
name = "app"
version = "0.1.0"
dependencies = ["foo"]

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let before = extract(lock).unwrap();
        let after = extract(lock).unwrap();
        assert!(compare(before, after).unwrap().is_empty());
    }

    #[test]
    fn multi_version_crates_keep_versions_sources_anchors_and_link_evidence() {
        let lock = r#"[[package]]
name = "app"
version = "0.1.0"
dependencies = ["foo"]

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let entities = extract(lock).unwrap();
        let foo = by_label(&entities, "foo");
        assert_eq!(
            foo.fields.get("version 2.0.0").map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert_eq!(
            foo.fields.get("version 1.0.0").map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert!(!foo.fields.contains_key("version"));
        assert!(!foo.fields.contains_key("source"));
        assert!(foo.line > 0 && foo.end >= foo.line);
        assert_eq!(foo.evidence.get("version 2.0.0"), Some(&8));
        assert_eq!(foo.evidence.get("version 1.0.0"), Some(&13));
        assert_eq!(
            foo.links.get("path:app").map(String::as_str),
            Some("path:app")
        );
        assert_eq!(foo.evidence.get("path:app"), Some(&4));
    }

    #[test]
    fn multi_version_distinct_sources_are_listed_separately_from_versions() {
        let lock = r#"[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "git+https://example.test/foo"
"#;
        let entities = extract(lock).unwrap();
        let foo = by_label(&entities, "foo");
        assert_eq!(
            foo.fields.get("version 1.0.0").map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert_eq!(
            foo.fields.get("version 2.0.0").map(String::as_str),
            Some("git+https://example.test/foo")
        );
        assert_eq!(foo.evidence.get("version 1.0.0"), Some(&3));
        assert_eq!(foo.evidence.get("version 2.0.0"), Some(&8));
    }

    #[test]
    fn multi_version_bump_reports_actual_old_and_new_values() {
        let before = r#"[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let after = before.replace("version = \"2.0.0\"", "version = \"2.1.0\"");
        let changes = compare(extract(before).unwrap(), extract(&after).unwrap()).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.item().label, "foo");
        assert_eq!(
            change
                .old
                .as_ref()
                .unwrap()
                .fields
                .get("version 2.0.0")
                .map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert_eq!(
            change
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("version 2.1.0")
                .map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert_eq!(change.side, crate::domain::Side::Right);
        assert_eq!(change.line, 8);
        assert_eq!(change.end, 8);
    }

    #[test]
    fn multi_version_swapped_sources_report_a_change() {
        let before = r#"[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "git+https://example.test/foo"
"#;
        let after = r#"[[package]]
name = "foo"
version = "1.0.0"
source = "git+https://example.test/foo"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let changes = compare(extract(before).unwrap(), extract(after).unwrap()).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].item().label, "foo");
        assert_eq!(changes[0].side, crate::domain::Side::Right);
        assert_eq!(changes[0].line, 3);
    }

    #[test]
    fn multi_version_reordered_blocks_report_no_change() {
        let before = r#"[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "git+https://example.test/foo"
"#;
        let after = r#"[[package]]
name = "foo"
version = "2.0.0"
source = "git+https://example.test/foo"

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        assert!(
            compare(extract(before).unwrap(), extract(after).unwrap())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn source_only_change_keeps_the_version_and_reports_both_sources() {
        let before = r#"[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let after = r#"[[package]]
name = "foo"
version = "1.0.0"
source = "git+https://example.test/foo"
"#;
        let changes = compare(extract(before).unwrap(), extract(after).unwrap()).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.item().label, "foo");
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
            Some("1.0.0")
        );
        assert_eq!(
            change
                .old
                .as_ref()
                .unwrap()
                .fields
                .get("source")
                .map(String::as_str),
            Some("registry+https://github.com/rust-lang/crates.io-index")
        );
        assert_eq!(
            change
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("source")
                .map(String::as_str),
            Some("git+https://example.test/foo")
        );
        assert_eq!(change.line, 4);
        assert_eq!(change.side, crate::domain::Side::Right);
    }

    #[test]
    fn vendored_path_crate_and_workspace_member_are_neither_labeled_workspace() {
        let lock = r#"[[package]]
name = "workspace-member"
version = "0.1.0"
dependencies = ["vendored"]

[[package]]
name = "vendored"
version = "0.2.0"
dependencies = ["serde"]

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let entities = extract(lock).unwrap();
        for name in ["workspace-member", "vendored"] {
            let entity = by_label(&entities, name);
            assert_eq!(entity.kind, "path");
            assert!(!entity.fields.contains_key("source"));
            assert!(!entity.label.to_lowercase().contains("workspace member"));
            assert!(
                !entity
                    .fields
                    .values()
                    .any(|value| value.to_lowercase().contains("workspace member"))
            );
        }
        let serde = by_label(&entities, "serde");
        assert!(serde.links.contains_key("path:vendored"));
    }

    #[test]
    fn multi_version_link_only_change_keeps_the_dependency_line() {
        let before = r#"[[package]]
name = "app"
version = "0.1.0"

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let after = r#"[[package]]
name = "app"
version = "0.1.0"
dependencies = ["foo 2.0.0"]

[[package]]
name = "foo"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "foo"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        let changes = compare(extract(before).unwrap(), extract(after).unwrap()).unwrap();
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!(change.item().label, "foo");
        assert_eq!(change.side, crate::domain::Side::Right);
        assert_eq!(change.line, 4);
        assert!(change.old.as_ref().unwrap().links.is_empty());
        assert!(change.new.as_ref().unwrap().links.contains_key("path:app"));
    }

    #[test]
    fn thousand_package_lockfile_parses_and_compares_quickly() {
        let mut lock = String::from(
            "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\ndependencies = [\n",
        );
        for i in 0..1000 {
            lock.push_str(&format!(" \"crate{i:04}\",\n"));
        }
        lock.push_str("]\n");
        for i in 0..1000 {
            lock.push_str(&format!(
                "\n[[package]]\nname = \"crate{i:04}\"\nversion = \"1.0.{i}\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            ));
        }
        let start = std::time::Instant::now();
        let before = extract(&lock).unwrap();
        assert_eq!(before.len(), 1001);
        let after = extract(&lock.replace(
            "name = \"crate0500\"\nversion = \"1.0.500\"",
            "name = \"crate0500\"\nversion = \"1.0.501\"",
        ))
        .unwrap();
        let changes = compare(before, after).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].item().label, "crate0500");
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "lockfile pair took {:?}",
            start.elapsed()
        );
    }
}
