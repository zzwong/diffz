use super::model::Entity;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone)]
struct Attr {
    name: String,
    raw: String,
    args: Option<String>,
}
struct Rel {
    field: String,
    target: String,
    local: Option<Vec<String>>,
    remote: Option<Vec<String>>,
    list: bool,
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
            q = true;
            sp = false;
            o.push(c)
        } else if c.is_whitespace() {
            sp = true
        } else {
            if sp && !o.is_empty() {
                o.push(' ')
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
type Keys = (Option<Vec<String>>, Option<Vec<String>>);
fn rel_keys(args: &Option<String>) -> Result<Keys, String> {
    let Some(args) = args else {
        return Ok((None, None));
    };
    if args.trim().is_empty() {
        return Ok((None, None));
    }
    let (mut f, mut r) = (None, None);
    for part in split_top(args)? {
        let Some((k, v)) = part.split_once(':') else {
            if part.len() >= 2 && part.starts_with('"') && part.ends_with('"') {
                continue;
            }
            return Err("malformed relation".into());
        };
        let (k, v) = (k.trim(), v.trim());
        if k == "fields" {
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
    Ok((f, r))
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
            let (local, remote) = rel_keys(&a.args)?;
            if list && (local.is_some() || remote.is_some()) {
                return Err("relation list owns keys".into());
            }
            rel = Some(Rel {
                field: name.to_string(),
                target: base.to_string(),
                local,
                remote,
                list,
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
pub fn extract(text: &str) -> Result<Vec<Entity>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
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
                    let mut key = a.name.clone();
                    if m.fields.contains_key(&key) {
                        key = format!("{}@{}", key, n)
                    }
                    m.fields.insert(key.clone(), a.raw);
                    m.evidence.insert(key, n);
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
        return Ok(Vec::new());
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
    for d in &drafts {
        for (_, base) in &d.types {
            if !scalars.contains(base.as_str()) && !names.contains(base) {
                return Err(format!("unknown type {base}"));
            }
        }
        for r in &d.rels {
            let Some(t) = by_name.get(r.target.as_str()) else {
                return Err(format!("missing target {}", r.target));
            };
            if let Some(local) = &r.local {
                for k in local {
                    if !d.fields.contains_key(k) {
                        return Err(format!("missing key {k}"));
                    }
                }
            }
            if let Some(remote) = &r.remote {
                for k in remote {
                    if !t.fields.contains_key(k) {
                        return Err(format!("missing target key {k}"));
                    }
                }
            }
        }
    }
    let mut out = Vec::with_capacity(drafts.len());
    for mut d in drafts {
        for r in d.rels {
            if !r.list {
                d.links.insert(r.field, r.target);
            }
        }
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
    Ok(out)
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
    }
}
