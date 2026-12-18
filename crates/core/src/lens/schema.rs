use super::model::Entity;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone)]
struct Attr {
    name: String,
    raw: String,
    args: Option<String>,
}
#[derive(Clone)]
struct Rel {
    field: String,
    target: String,
    name: Option<String>,
    local: Option<Vec<String>>,
    remote: Option<Vec<String>>,
}
struct Field {
    name: String,
    base: String,
    value: String,
    rel: Option<Rel>,
}
struct Draft {
    name: String,
    line: u32,
    end: u32,
    fields: BTreeMap<String, String>,
    evidence: BTreeMap<String, u32>,
    links: BTreeMap<String, String>,
    attrs: Vec<(String, String, u32)>,
    rels: Vec<Rel>,
    types: Vec<(String, String)>,
}
fn ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(),Some(x)if x.is_ascii_alphabetic()||x=='_')
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}
fn strip(s: &str) -> &str {
    let (mut q, mut e) = (false, false);
    for (i, c) in s.char_indices() {
        if q {
            if e {
                e = false
            } else if c == '\\' {
                e = true
            } else if c == '"' {
                q = false
            }
        } else if c == '"' {
            q = true
        } else if c == '/' && s[i..].starts_with("//") {
            return &s[..i];
        }
    }
    s
}
fn norm(s: &str) -> String {
    let mut o = String::new();
    let (mut q, mut e, mut sp) = (false, false, false);
    for c in s.chars() {
        if q {
            o.push(c);
            if e {
                e = false
            } else if c == '\\' {
                e = true
            } else if c == '"' {
                q = false
            }
        } else if c == '"' {
            let prev = o.chars().last();
            let tight_after = prev.is_some_and(|p| matches!(p, '(' | '[' | '{'));
            let punctuation_space = prev.is_some_and(|p| matches!(p, ',' | ':'));
            if !o.is_empty() && !tight_after && (sp || punctuation_space) {
                o.push(' ');
            }
            sp = false;
            q = true;
            o.push(c)
        } else if c.is_whitespace() {
            sp = true
        } else {
            let prev = o.chars().last();
            let no_space_before = matches!(c, ',' | ')' | ']' | '}' | ':' | '(');
            let no_space_after = prev.is_some_and(|p| matches!(p, '(' | '[' | '{'));
            let punctuation_space = prev.is_some_and(|p| matches!(p, ',' | ':'));
            if !o.is_empty() && !no_space_before && !no_space_after && (sp || punctuation_space) {
                o.push(' ');
            }
            sp = false;
            o.push(c)
        }
    }
    o
}
fn parse_attr(raw: &str) -> Result<(String, Option<String>), String> {
    let (name, args) = if let Some(i) = raw.find('(') {
        let (mut d, mut q, mut e, mut close) = (0i32, false, false, None);
        for (j, c) in raw[i..].char_indices() {
            if q {
                if e {
                    e = false
                } else if c == '\\' {
                    e = true
                } else if c == '"' {
                    q = false
                }
            } else if c == '"' {
                q = true
            } else if c == '(' {
                d += 1
            } else if c == ')' {
                d -= 1;
                if d < 0 {
                    return Err("malformed attribute".into());
                }
                if d == 0 {
                    close = Some(i + j);
                    break;
                }
            }
        }
        let close = close.ok_or("malformed attribute")?;
        if close != raw.len() - 1 {
            return Err("malformed attribute".into());
        }
        (&raw[..i], Some(raw[i + 1..close].to_string()))
    } else {
        (raw, None)
    };
    let p = if name.starts_with("@@") {
        2
    } else if name.starts_with('@') {
        1
    } else {
        return Err("malformed attribute".into());
    };
    let n = &name[p..];
    if n.is_empty()
        || !n
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    {
        return Err("malformed attribute".into());
    }
    Ok((name.to_string(), args))
}
fn attrs(mut s: &str) -> Result<Vec<Attr>, String> {
    let mut out = Vec::new();
    s = s.trim();
    while !s.is_empty() {
        if !s.starts_with('@') {
            return Err("malformed attribute".into());
        }
        let (mut d, mut q, mut e, mut end) = (0i32, false, false, s.len());
        for (i, c) in s.char_indices() {
            if q {
                if e {
                    e = false
                } else if c == '\\' {
                    e = true
                } else if c == '"' {
                    q = false
                };
                continue;
            }
            match c {
                '"' => q = true,
                '(' => d += 1,
                ')' => {
                    d -= 1;
                    if d < 0 {
                        return Err("malformed attribute".into());
                    }
                }
                c if c.is_whitespace() && d == 0 => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        if q || d != 0 {
            return Err("malformed attribute".into());
        }
        let raw = &s[..end];
        let (name, args) = parse_attr(raw)?;
        out.push(Attr {
            name,
            raw: norm(raw),
            args,
        });
        s = s[end..].trim_start();
    }
    Ok(out)
}
fn split_top(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let (mut q, mut e, mut d, mut start) = (false, false, 0i32, 0usize);
    for (i, c) in s.char_indices() {
        if q {
            if e {
                e = false
            } else if c == '\\' {
                e = true
            } else if c == '"' {
                q = false
            };
            continue;
        }
        match c {
            '"' => q = true,
            '(' | '[' | '{' => d += 1,
            ')' | ']' | '}' => {
                d -= 1;
                if d < 0 {
                    return Err("malformed arguments".into());
                }
            }
            ',' if d == 0 => {
                out.push(s[start..i].trim().to_string());
                start = i + 1
            }
            _ => {}
        }
    }
    if q || d != 0 {
        return Err("malformed arguments".into());
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_string())
    } else if !s.trim().is_empty() {
        return Err("malformed arguments".into());
    }
    if out.iter().any(|x| x.is_empty()) {
        return Err("malformed arguments".into());
    }
    Ok(out)
}
fn parse_list(v: &str) -> Result<Vec<String>, String> {
    let inner = v
        .strip_prefix('[')
        .and_then(|x| x.strip_suffix(']'))
        .ok_or("malformed keys")?;
    let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
    for p in inner.split(',') {
        let p = p.trim();
        if !ident(p) || !seen.insert(p.to_string()) {
            return Err("malformed keys".into());
        }
        out.push(p.to_string());
    }
    Ok(out)
}
type Keys = (Option<String>, Option<Vec<String>>, Option<Vec<String>>);
fn quoted_name(part: &str) -> Option<String> {
    let inner = part.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    Some(out)
}
fn rel_keys(args: &Option<String>) -> Result<Keys, String> {
    let Some(args) = args else {
        return Ok((None, None, None));
    };
    if args.trim().is_empty() {
        return Ok((None, None, None));
    }
    let (mut name, mut f, mut r) = (None, None, None);
    for part in split_top(args)? {
        let Some((k, v)) = part.split_once(':') else {
            let Some(parsed) = quoted_name(&part) else {
                return Err("malformed relation".into());
            };
            if name.is_some() {
                return Err("malformed relation".into());
            }
            name = Some(parsed);
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        if k == "name" {
            if name.is_some() {
                return Err("duplicate relation keys".into());
            }
            name = Some(quoted_name(v).ok_or("malformed relation")?);
        } else if k == "fields" {
            if f.is_some() {
                return Err("duplicate relation keys".into());
            }
            f = Some(parse_list(v)?)
        } else if k == "references" {
            if r.is_some() {
                return Err("duplicate relation keys".into());
            }
            r = Some(parse_list(v)?)
        } else if !ident(k) || v.is_empty() {
            return Err("malformed relation".into());
        }
    }
    if f.is_some() != r.is_some() {
        return Err("malformed relation".into());
    }
    Ok((name, f, r))
}
fn field(line: &str) -> Result<Field, String> {
    let i = line.find(char::is_whitespace).ok_or("malformed field")?;
    let name = &line[..i];
    if !ident(name) {
        return Err("malformed field name".into());
    }
    let rest = line[i..].trim_start();
    let j = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let ty = &rest[..j];
    let (base, list) = if let Some(b) = ty.strip_suffix("[]") {
        (b, true)
    } else {
        (ty.strip_suffix('?').unwrap_or(ty), false)
    };
    if !ident(base) {
        return Err("malformed field type".into());
    }
    let at = attrs(rest[j..].trim())?;
    let (mut rel, mut seen) = (None, false);
    for a in &at {
        if a.name.starts_with("@@") {
            return Err("malformed attribute".into());
        }
        if a.name == "@relation" {
            if seen {
                return Err("duplicate relation attribute".into());
            }
            seen = true;
            let (rel_name, local, remote) = rel_keys(&a.args)?;
            if list && (local.is_some() || remote.is_some()) {
                return Err("relation list owns keys".into());
            }
            rel = Some(Rel {
                field: name.to_string(),
                target: base.to_string(),
                name: rel_name,
                local,
                remote,
            });
        }
    }
    let mut value = ty.to_string();
    if !at.is_empty() {
        value.push(' ');
        value.push_str(
            &at.iter()
                .map(|a| a.raw.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
    Ok(Field {
        name: name.to_string(),
        base: base.to_string(),
        value,
        rel,
    })
}
/// Extract every model plus any per-model relation or key warnings.
///
/// Syntax errors, malformed headers and unsupported top-level blocks still fail the whole
/// file. A missing target model, unknown field type or missing relation key only drops the
/// affected link and records a warning, leaving the rest of the schema comparable.
pub fn extract_partial(text: &str) -> Result<(Vec<Entity>, Vec<String>), String> {
    if text.trim().is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let (mut drafts, mut cur, mut any) = (Vec::new(), None::<Draft>, false);
    for (idx, raw) in text.lines().enumerate() {
        let n = idx as u32 + 1;
        let t = strip(raw).trim();
        if t.is_empty() {
            continue;
        }
        any = true;
        if t == "}" && cur.is_some() {
            let mut d = cur.take().unwrap();
            d.end = n;
            drafts.push(d);
            continue;
        }
        if let Some(m) = cur.as_mut() {
            if t.starts_with("@@") {
                for a in attrs(t)? {
                    if !a.name.starts_with("@@") {
                        return Err("malformed model attribute".into());
                    }
                    m.attrs.push((a.name, a.raw, n));
                }
                continue;
            }
            if t.contains('}') || t.contains('{') {
                return Err("malformed model".into());
            }
            let f = field(t)?;
            if m.fields.contains_key(&f.name) {
                return Err(format!("duplicate field {}", f.name));
            }
            m.fields.insert(f.name.clone(), f.value);
            m.evidence.insert(f.name.clone(), n);
            m.types.push((f.name, f.base));
            if let Some(r) = f.rel {
                m.rels.push(r)
            }
            continue;
        }
        let rest = t
            .strip_prefix("model")
            .ok_or_else(|| format!("unsupported line {n}"))?;
        if !rest.starts_with(char::is_whitespace) {
            return Err("malformed model".into());
        }
        let rest = rest.trim_start();
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        let name = &rest[..end];
        if !ident(name) {
            return Err("malformed model name".into());
        }
        let tail = rest[end..].trim();
        let draft = Draft {
            name: name.to_string(),
            line: n,
            end: n,
            fields: BTreeMap::new(),
            evidence: BTreeMap::new(),
            links: BTreeMap::new(),
            attrs: Vec::new(),
            rels: Vec::new(),
            types: Vec::new(),
        };
        if tail == "{}" {
            let mut d = draft;
            d.end = n;
            drafts.push(d)
        } else if tail == "{" {
            cur = Some(draft)
        } else {
            return Err("malformed model header".into());
        }
    }
    if cur.is_some() {
        return Err("unclosed model".into());
    }
    if !any {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut names = BTreeSet::new();
    for d in &drafts {
        if !names.insert(d.name.clone()) {
            return Err("duplicate model".into());
        }
    }
    let scalars: BTreeSet<&str> = [
        "String", "Boolean", "Int", "BigInt", "Float", "Decimal", "DateTime", "Json", "Bytes",
    ]
    .into();
    let by_name: BTreeMap<&str, &Draft> = drafts.iter().map(|d| (d.name.as_str(), d)).collect();
    let mut warnings = Vec::new();
    let mut valid_rels: Vec<Vec<Rel>> = Vec::with_capacity(drafts.len());
    for d in &drafts {
        for (field, base) in &d.types {
            let relation_field = d.rels.iter().any(|r| r.field == *field);
            if !relation_field && !scalars.contains(base.as_str()) && !names.contains(base) {
                warnings.push(format!("model {}: unknown type {}", d.name, base));
            }
        }
        let mut keep = Vec::new();
        for r in &d.rels {
            let Some(t) = by_name.get(r.target.as_str()) else {
                warnings.push(format!(
                    "model {}: missing target {} for relation field {}",
                    d.name, r.target, r.field
                ));
                continue;
            };
            let mut valid = true;
            if let Some(local) = &r.local {
                for k in local {
                    if !d.fields.contains_key(k) {
                        warnings.push(format!(
                            "model {}: missing key {} for relation field {}",
                            d.name, k, r.field
                        ));
                        valid = false;
                    }
                }
            }
            if let Some(remote) = &r.remote {
                for k in remote {
                    if !t.fields.contains_key(k) {
                        warnings.push(format!(
                            "model {}: missing target key {} on {} for relation field {}",
                            d.name, k, t.name, r.field
                        ));
                        valid = false;
                    }
                }
            }
            if valid {
                keep.push(r.clone());
            }
        }
        valid_rels.push(keep);
    }
    let relation_links = relation_links(&drafts, &valid_rels);
    add_model_attributes(&mut drafts);
    for (i, field, target) in relation_links {
        drafts[i].links.insert(field, target);
    }
    let mut out = Vec::with_capacity(drafts.len());
    for d in drafts {
        out.push(Entity {
            id: d.name.clone(),
            kind: "model".into(),
            label: d.name,
            fields: d.fields,
            links: d.links,
            line: d.line,
            end: d.end,
            evidence: d.evidence,
        });
    }
    Ok((out, warnings))
}

pub fn extract(text: &str) -> Result<Vec<Entity>, String> {
    let (entities, warnings) = extract_partial(text)?;
    if let Some(warning) = warnings.into_iter().next() {
        return Err(warning);
    }
    Ok(entities)
}

fn add_model_attributes(drafts: &mut [Draft]) {
    for d in drafts {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for (name, _, _) in &d.attrs {
            *counts.entry(name.clone()).or_default() += 1;
        }
        let mut occurrences: BTreeMap<String, usize> = BTreeMap::new();
        for (name, raw, line) in &d.attrs {
            let repeated_name = counts.get(name).copied().unwrap_or(0) > 1;
            let base = if repeated_name {
                raw.clone()
            } else {
                name.clone()
            };
            let count = occurrences.entry(base.clone()).or_default();
            *count += 1;
            let key = if *count == 1 {
                base
            } else {
                format!("{base}#{count}")
            };
            d.fields.insert(key.clone(), raw.clone());
            d.evidence.insert(key, *line);
        }
    }
}

fn relation_links(drafts: &[Draft], valid_rels: &[Vec<Rel>]) -> Vec<(usize, String, String)> {
    let index_by_name: BTreeMap<&str, usize> = drafts
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name.as_str(), i))
        .collect();
    let mut links: Vec<(usize, String, String)> = Vec::new();
    for (i, d) in drafts.iter().enumerate() {
        for r in &valid_rels[i] {
            if r.local.is_some() {
                links.push((i, r.field.clone(), r.target.clone()));
                continue;
            }
            let Some(&target_index) = index_by_name.get(r.target.as_str()) else {
                continue;
            };
            let target = &drafts[target_index];
            // Check every parsed relation, not only valid ones: when the owning side
            // of a named relation is dropped for a missing key, the remaining inverse
            // list field must not turn into a reversed edge between the models.
            let counterparts: Vec<&Rel> = target
                .rels
                .iter()
                .filter(|other| other.target == d.name && other.name == r.name)
                .collect();
            if counterparts.iter().any(|other| other.local.is_some()) {
                continue;
            }
            let current = (d.name.as_str(), r.field.as_str());
            let has_smaller = counterparts.iter().any(|other| {
                let candidate = (target.name.as_str(), other.field.as_str());
                candidate < current
            });
            if !has_smaller {
                links.push((i, r.field.clone(), r.target.clone()));
            }
        }
    }
    links
}
#[cfg(test)]
mod tests {
    use super::*;
    const S: &str = "model Release {\n  id Int @id @default(autoincrement())\n  version String\n  artifacts Artifact[] @relation(\"ReleaseArtifacts\")\n  @@unique([version])\n}\n\nmodel Artifact {\n  id Int @id @default(autoincrement())\n  releaseId Int\n  release Release @relation(\"ReleaseArtifacts\", fields: [releaseId], references: [id])\n}\n";
    #[test]
    fn extracts_models_fields_attrs_and_explicit_relations() {
        let e = extract(S).unwrap();
        assert_eq!(e.len(), 2);
        let r = &e[0];
        assert_eq!(
            (r.id.as_str(), r.kind.as_str(), r.line, r.end),
            ("Release", "model", 1, 6)
        );
        assert_eq!(
            r.fields.get("id").map(String::as_str),
            Some("Int @id @default(autoincrement())")
        );
        assert_eq!(r.fields.get("version").map(String::as_str), Some("String"));
        assert_eq!(
            r.fields.get("artifacts").map(String::as_str),
            Some("Artifact[] @relation(\"ReleaseArtifacts\")")
        );
        assert_eq!(
            r.fields.get("@@unique").map(String::as_str),
            Some("@@unique([version])")
        );
        assert!(r.links.is_empty());
        assert_eq!(r.evidence.get("version"), Some(&3));
        let a = &e[1];
        assert_eq!(
            (a.id.as_str(), a.label.as_str(), a.line, a.end),
            ("Artifact", "Artifact", 8, 12)
        );
        assert_eq!(a.links.get("release").map(String::as_str), Some("Release"));
        assert_eq!(a.evidence.get("release"), Some(&11));
        assert_eq!(
            a.fields.get("release").map(String::as_str),
            Some("Release @relation(\"ReleaseArtifacts\", fields: [releaseId], references: [id])")
        );
    }
    #[test]
    fn empty_and_invalid_schemas_are_rejected() {
        assert_eq!(extract(" \n").unwrap(), vec![]);
        assert!(extract("enum Role { A }").is_err());
        assert!(extract("model A {\n id Int\n id String\n}").is_err());
        assert!(extract("model A {\n b B @relation(fields: [id], references: [id])\n}").is_err());
        assert!(extract("model A {\n id Int\n @@id([id]\n}").is_err());
        assert!(extract("model A {\n id Int @id").is_err());
        assert!(
            extract("model A {\n id Int @relation(fields: [nope], references: [id])\n}").is_err()
        );
        assert!(
            extract(
                "model A {\n id Int\n b B @relation(\"A\", name: \"B\")\n}\nmodel B {\n id Int\n}"
            )
            .is_err()
        );
    }

    #[test]
    fn partial_extraction_keeps_valid_models_and_reports_unresolved_relations() {
        let schema = "model Release {\n  id Int @id\n  version String\n}\n\nmodel Artifact {\n  id Int @id\n  releaseId Int\n  release Outside @relation(fields: [releaseId], references: [id])\n}\n";
        let (entities, warnings) = extract_partial(schema).unwrap();
        assert_eq!(entities.len(), 2);
        let artifact = entities
            .iter()
            .find(|entity| entity.id == "Artifact")
            .unwrap();
        assert!(artifact.links.is_empty());
        assert_eq!(
            artifact.fields.get("release").map(String::as_str),
            Some("Outside @relation(fields: [releaseId], references: [id])")
        );
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("Artifact"), "{warnings:?}");
        assert!(
            warnings[0].contains("missing target Outside"),
            "{warnings:?}"
        );
        assert!(extract(schema).is_err());

        let unknown = "model Release {\n  id Int @id\n  payload Jsonb\n}\n";
        let (entities, warnings) = extract_partial(unknown).unwrap();
        assert_eq!(entities.len(), 1);
        assert!(
            warnings.iter().any(|w| w.contains("unknown type Jsonb")),
            "{warnings:?}"
        );

        let missing_local = "model Release {\n  id Int @id\n  artifacts Artifact[]\n}\n\nmodel Artifact {\n  id Int @id\n  release Release @relation(fields: [releaseId], references: [id])\n}\n";
        let (entities, warnings) = extract_partial(missing_local).unwrap();
        assert_eq!(entities.len(), 2);
        assert!(entities.iter().all(|entity| entity.links.is_empty()));
        assert!(
            warnings.iter().any(|w| w.contains("missing key releaseId")),
            "{warnings:?}"
        );

        let missing_remote = "model Release {\n  id Int @id\n  artifacts Artifact[]\n}\n\nmodel Artifact {\n  id Int @id\n  releaseId Int\n  release Release @relation(fields: [releaseId], references: [slug])\n}\n";
        let (entities, warnings) = extract_partial(missing_remote).unwrap();
        assert_eq!(entities.len(), 2);
        assert!(entities.iter().all(|entity| entity.links.is_empty()));
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("missing target key slug")),
            "{warnings:?}"
        );
    }

    #[test]
    fn dropped_owning_relation_does_not_emit_reversed_list_link() {
        let schema = "model Release {\n  id Int @id\n  artifacts Artifact[] @relation(\"ReleaseArtifacts\")\n}\n\nmodel Artifact {\n  id Int @id\n  release Release @relation(\"ReleaseArtifacts\", fields: [releaseId], references: [id])\n}\n";
        let (entities, warnings) = extract_partial(schema).unwrap();
        assert_eq!(entities.len(), 2);
        for entity in &entities {
            assert!(
                entity.links.is_empty(),
                "broken relation emitted a reversed link on {}: {:?}",
                entity.id,
                entity.links
            );
        }
        assert!(
            warnings.iter().any(|w| w.contains("missing key releaseId")),
            "{warnings:?}"
        );
    }

    #[test]
    fn partial_extraction_still_rejects_syntax_errors() {
        assert!(extract_partial("model A {\n id Int").is_err());
        assert!(extract_partial("enum Role { A }").is_err());
        assert!(extract_partial("model A {\n id Int\n @@id([id]\n}").is_err());
    }

    fn revision(old: &str, new: &str) -> Vec<crate::lens::model::Change> {
        crate::lens::model::compare(extract(old).unwrap(), extract(new).unwrap()).unwrap()
    }

    fn model(text: &str, name: &str) -> Entity {
        extract(text)
            .unwrap()
            .into_iter()
            .find(|entity| entity.id == name)
            .unwrap()
    }

    const BASE: &str = "model Release {\n  id Int @id\n  version String\n}\n";

    #[test]
    fn compare_covers_added_removed_models_fields_types_and_keys() {
        let added = revision(
            BASE,
            "model Release {\n  id Int @id\n  version String\n}\nmodel Artifact {\n  id Int @id\n}\n",
        );
        assert_eq!(added.len(), 1);
        assert!(added[0].old.is_none());
        assert_eq!(added[0].new.as_ref().unwrap().id, "Artifact");

        let removed = revision(
            "model Release {\n  id Int @id\n  version String\n}\nmodel Artifact {\n  id Int @id\n}\n",
            BASE,
        );
        assert_eq!(removed.len(), 1);
        assert!(removed[0].new.is_none());
        assert_eq!(removed[0].old.as_ref().unwrap().id, "Artifact");

        let added_required = revision(
            BASE,
            "model Release {\n  id Int @id\n  version String\n  title String\n}\n",
        );
        assert_eq!(added_required.len(), 1);
        let change = &added_required[0];
        assert_eq!(change.item().id, "Release");
        assert!(!change.old.as_ref().unwrap().fields.contains_key("title"));
        assert_eq!(
            change
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("title")
                .map(String::as_str),
            Some("String")
        );

        let optional_to_required = revision(
            "model Release {\n  id Int @id\n  title String?\n}\n",
            "model Release {\n  id Int @id\n  title String\n}\n",
        );
        assert_eq!(optional_to_required.len(), 1);
        assert_eq!(
            optional_to_required[0]
                .old
                .as_ref()
                .unwrap()
                .fields
                .get("title")
                .map(String::as_str),
            Some("String?")
        );
        assert_eq!(
            optional_to_required[0]
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("title")
                .map(String::as_str),
            Some("String")
        );

        let type_change = revision(BASE, "model Release {\n  id Int @id\n  version Int\n}\n");
        assert_eq!(type_change.len(), 1);
        assert_eq!(
            type_change[0]
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("version")
                .map(String::as_str),
            Some("Int")
        );

        let key_change = revision(
            "model Release {\n  id Int\n  version String @id\n}\n",
            "model Release {\n  id Int @id\n  version String @id\n}\n",
        );
        assert_eq!(key_change.len(), 1);
        assert_eq!(
            key_change[0]
                .new
                .as_ref()
                .unwrap()
                .fields
                .get("id")
                .map(String::as_str),
            Some("Int @id")
        );
    }

    const TWO_RELATIONS: &str = "model Release {\n  id Int @id\n  version String\n  artifacts Artifact[] @relation(\"ReleaseArtifacts\")\n  @@unique([version])\n}\n\nmodel Artifact {\n  id Int @id\n  releaseId Int\n  release Release @relation(\"ReleaseArtifacts\", fields: [releaseId], references: [id])\n}\n";

    #[test]
    fn compare_covers_named_foreign_key_relations() {
        let old = model(TWO_RELATIONS, "Artifact");
        assert_eq!(
            old.links.get("release").map(String::as_str),
            Some("Release")
        );
        assert_eq!(old.evidence.get("releaseId"), Some(&10));
        assert_eq!(old.evidence.get("release"), Some(&11));
        assert_eq!(
            old.fields.get("release").map(String::as_str),
            Some("Release @relation(\"ReleaseArtifacts\", fields: [releaseId], references: [id])")
        );
        let change = revision(
            TWO_RELATIONS,
            &TWO_RELATIONS.replace("references: [id]", "references: [version]"),
        );
        assert_eq!(change.len(), 1);
        assert_eq!(change[0].item().id, "Artifact");
        assert_eq!(change[0].side, crate::domain::Side::Right);
        assert_eq!(change[0].line, 11);
    }

    #[test]
    fn whitespace_comments_blank_lines_and_order_do_not_change_schema() {
        let old = "model Release {\n  id Int @id\n  version String\n  @@index([version])\n  @@index([id])\n  @@index([version])\n}\n\nmodel Artifact {\n  id Int @id\n  releaseId Int\n  release Release @relation(\"ReleaseArtifacts\", fields: [releaseId], references: [id])\n}\n";
        let new = "// models can move\nmodel Artifact {\n\n  id   Int    @id\n  releaseId Int\n  // formatting changed around relation keys\n  release Release @relation(\"ReleaseArtifacts\",fields:[releaseId],references:[id])\n}\n\n\nmodel Release {\n  @@index([id])\n  id Int @id\n  version String\n  @@index([version])\n  // a comment between repeated indexes\n  @@index([version])\n}\n";
        assert!(revision(old, new).is_empty());
    }

    #[test]
    fn relations_count_once_and_keep_distinct_relations_apart() {
        let one_to_one = "model User {\n  id Int @id\n  profile Profile? @relation(\"UserProfile\")\n}\n\nmodel Profile {\n  id Int @id\n  userId Int @unique\n  user User @relation(\"UserProfile\", fields: [userId], references: [id])\n}\n";
        let entities = extract(one_to_one).unwrap();
        let links: usize = entities.iter().map(|entity| entity.links.len()).sum();
        assert_eq!(links, 1);
        let user = entities.iter().find(|entity| entity.id == "User").unwrap();
        let profile = entities
            .iter()
            .find(|entity| entity.id == "Profile")
            .unwrap();
        assert!(user.links.is_empty());
        assert_eq!(profile.links.get("user").map(String::as_str), Some("User"));

        let one_to_many = extract(TWO_RELATIONS).unwrap();
        let links: usize = one_to_many.iter().map(|entity| entity.links.len()).sum();
        assert_eq!(links, 1);
        let release = one_to_many
            .iter()
            .find(|entity| entity.id == "Release")
            .unwrap();
        let artifact = one_to_many
            .iter()
            .find(|entity| entity.id == "Artifact")
            .unwrap();
        assert!(release.links.is_empty());
        assert_eq!(
            artifact.links.get("release").map(String::as_str),
            Some("Release")
        );

        let two_relations = "model User {\n  id Int @id\n  authored Post[] @relation(\"Author\")\n  edited Post[] @relation(\"Editor\")\n}\n\nmodel Post {\n  id Int @id\n  authorId Int\n  author User @relation(\"Author\", fields: [authorId], references: [id])\n  editorId Int\n  editor User @relation(\"Editor\", fields: [editorId], references: [id])\n}\n";
        let entities = extract(two_relations).unwrap();
        let post = entities.iter().find(|entity| entity.id == "Post").unwrap();
        assert_eq!(post.links.len(), 2);
        assert_eq!(post.links.get("author").map(String::as_str), Some("User"));
        assert_eq!(post.links.get("editor").map(String::as_str), Some("User"));
        let total_links: usize = entities.iter().map(|entity| entity.links.len()).sum();
        assert_eq!(total_links, 2);
    }

    #[test]
    fn relation_name_argument_pairs_like_a_positional_name() {
        let schema = "model User {\n  id Int @id\n  profile Profile? @relation(\"UserProfile\")\n}\n\nmodel Profile {\n  id Int @id\n  userId Int @unique\n  user User @relation(name: \"UserProfile\", fields: [userId], references: [id])\n}\n";
        let entities = extract(schema).unwrap();
        let user = entities.iter().find(|entity| entity.id == "User").unwrap();
        let profile = entities
            .iter()
            .find(|entity| entity.id == "Profile")
            .unwrap();
        assert!(user.links.is_empty());
        assert_eq!(profile.links.get("user").map(String::as_str), Some("User"));
        let total_links: usize = entities.iter().map(|entity| entity.links.len()).sum();
        assert_eq!(total_links, 1);
    }

    #[test]
    fn repeated_model_attributes_use_content_keys_with_evidence_only_lines() {
        let old = "model A {\n  id Int @id\n  name String\n  @@index([name])\n  @@index([id])\n}\n";
        let new = "model A {\n\n  id Int @id\n  name String\n  // shift lines\n  @@index([id])\n  @@index([name])\n}\n";
        assert!(revision(old, new).is_empty());
        let entity = model(new, "A");
        assert_eq!(
            entity.fields.get("@@index([name])").map(String::as_str),
            Some("@@index([name])")
        );
        assert_eq!(
            entity.fields.get("@@index([id])").map(String::as_str),
            Some("@@index([id])")
        );
        assert_eq!(entity.evidence.get("@@index([name])"), Some(&7));
        assert_eq!(entity.evidence.get("@@index([id])"), Some(&6));
        assert!(
            entity
                .fields
                .keys()
                .all(|key| !key.contains("@5") && !key.contains("@6"))
        );

        let duplicate =
            "model A {\n  id Int @id\n  @@index([id])\n  @@index([id])\n  @@index([id])\n}\n";
        let entity = model(duplicate, "A");
        assert_eq!(
            entity.fields.get("@@index([id])").map(String::as_str),
            Some("@@index([id])")
        );
        assert_eq!(
            entity.fields.get("@@index([id])#2").map(String::as_str),
            Some("@@index([id])")
        );
        assert_eq!(
            entity.fields.get("@@index([id])#3").map(String::as_str),
            Some("@@index([id])")
        );
        assert_eq!(entity.evidence.get("@@index([id])#2"), Some(&4));
    }
}
