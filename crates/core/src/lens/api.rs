use super::model::Entity;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureImpact {
    pub label: &'static str,
    pub reason: String,
}

/// Classify a public function signature change in caller-facing terms.
///
/// The signatures are the canonical strings stored in an API entity. Missing
/// sides represent an added or removed declaration.
pub fn impact(old_sig: Option<&str>, new_sig: Option<&str>) -> SignatureImpact {
    match (old_sig, new_sig) {
        (None, None) => SignatureImpact {
            label: "Unchanged",
            reason: "Signature is unchanged.".into(),
        },
        (None, Some(_)) => SignatureImpact {
            label: "Added",
            reason: "New public function; existing callers are unaffected.".into(),
        },
        (Some(_), None) => SignatureImpact {
            label: "Potentially breaking",
            reason: "Existing callers can no longer call this function.".into(),
        },
        (Some(old), Some(new)) => {
            if old == new {
                return SignatureImpact {
                    label: "Unchanged",
                    reason: "Signature is unchanged.".into(),
                };
            }
            let reasons = signature_reasons(old, new);
            if reasons.len() == 1 && reasons[0] == "Parameter name changed" {
                return SignatureImpact {
                    label: "Non-breaking",
                    reason: "Parameter renamed; callers are unaffected.".into(),
                };
            }
            let detail = if reasons.is_empty() {
                "Signature changed".to_string()
            } else {
                reasons.join("; ")
            };
            SignatureImpact {
                label: "Potentially breaking",
                reason: format!(
                    "{detail}. Existing callers must be updated to match the new signature."
                ),
            }
        }
    }
}

pub fn describe_change(old_sig: Option<&str>, new_sig: Option<&str>) -> (&'static str, String) {
    let impact = impact(old_sig, new_sig);
    (impact.label, impact.reason)
}

/// Split two canonical Rust signatures into contiguous `(text, changed)` segments.
///
/// Concatenating each side's segment texts reproduces that side exactly. Changed segments
/// cover the tokens that differ between the old and new signature so a reader can highlight
/// changed parameters, parameter types and return types inline.
#[allow(clippy::type_complexity)]
pub fn signature_tokens_diff(old: &str, new: &str) -> (Vec<(String, bool)>, Vec<(String, bool)>) {
    if old == new {
        return (whole_segment(old, false), whole_segment(new, false));
    }
    let max_bytes = old.len().max(new.len());
    let (old_marks, new_marks) = crate::inline::word_diff_with(old, new, max_bytes, 512);
    let mut old_segments = segments(old, &old_marks);
    let mut new_segments = segments(new, &new_marks);
    if !old_segments.iter().any(|(_, changed)| *changed)
        && !new_segments.iter().any(|(_, changed)| *changed)
    {
        old_segments = whole_segment(old, true);
        new_segments = whole_segment(new, true);
    }
    (old_segments, new_segments)
}

/// Locate the first changed line in two multiline signature texts.
///
/// Returns `(old_line, new_line)` using the source start lines supplied by the caller.
/// Identical signatures, including ones that differ only in trailing line endings, return
/// `None`. Canonical signatures stored by [`extract`] are single-line strings, so callers
/// narrowing a real comparison against a patch inspect its changed hunk rows instead.
pub fn changed_signature_lines(
    old: &str,
    old_start: u32,
    new: &str,
    new_start: u32,
) -> Option<(u32, u32)> {
    if old == new {
        return None;
    }
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let count = old_lines.len().max(new_lines.len());
    for index in 0..count {
        let old_line = old_lines.get(index).map(|line| line.trim());
        let new_line = new_lines.get(index).map(|line| line.trim());
        if old_line == new_line {
            continue;
        }
        let old_index = index.min(old_lines.len().saturating_sub(1));
        let new_index = index.min(new_lines.len().saturating_sub(1));
        return Some((
            old_start.saturating_add(old_index as u32),
            new_start.saturating_add(new_index as u32),
        ));
    }
    None
}

fn whole_segment(text: &str, changed: bool) -> Vec<(String, bool)> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![(text.to_string(), changed)]
    }
}

fn segments(text: &str, marks: &[std::ops::Range<usize>]) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    for mark in marks {
        let start = mark.start.min(text.len()).max(cursor);
        let end = mark.end.min(text.len()).max(start);
        if start > cursor {
            out.push((text[cursor..start].to_string(), false));
        }
        if end > start {
            out.push((text[start..end].to_string(), true));
        }
        cursor = cursor.max(end);
    }
    if cursor < text.len() {
        out.push((text[cursor..].to_string(), false));
    }
    if out.is_empty() && !text.is_empty() {
        out.push((text.to_string(), false));
    }
    out
}

struct ParsedSignature {
    visibility: String,
    qualifiers: String,
    name: String,
    generics: String,
    params: Vec<SignatureParam>,
    return_type: String,
}

struct SignatureParam {
    name: String,
    ty: String,
}

fn signature_reasons(old: &str, new: &str) -> Vec<&'static str> {
    let Some(old) = parse_signature(old) else {
        return vec!["Signature changed"];
    };
    let Some(new) = parse_signature(new) else {
        return vec!["Signature changed"];
    };
    let mut reasons = Vec::new();
    let mut push = |reason: &'static str| {
        if !reasons.contains(&reason) {
            reasons.push(reason);
        }
    };
    if old.name != new.name {
        push("Function name changed");
    }
    if old.visibility != new.visibility || old.qualifiers != new.qualifiers {
        push("Function qualifiers changed");
    }
    if old.generics != new.generics {
        push("Generic signature changed");
    }
    if old.params.len() == new.params.len() {
        for (a, b) in old.params.iter().zip(&new.params) {
            if a.ty != b.ty {
                push("Parameter type changed");
            } else if a.name != b.name {
                push("Parameter name changed");
            }
        }
    } else {
        let mut matched = vec![false; new.params.len()];
        for a in &old.params {
            if let Some((i, b)) = new
                .params
                .iter()
                .enumerate()
                .find(|(i, b)| !matched[*i] && b.name == a.name)
            {
                matched[i] = true;
                if a.ty != b.ty {
                    push("Parameter type changed");
                }
            } else {
                push("Parameter removed");
            }
        }
        if matched.iter().any(|m| !*m) {
            push("Required parameter added");
        }
    }
    if old.return_type != new.return_type {
        push("Return type changed");
    }
    reasons
}

fn parse_signature(sig: &str) -> Option<ParsedSignature> {
    let source = format!("{sig} {{}}");
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(&source, None)?;
    let root = tree.root_node();
    if root.has_error() {
        return None;
    }
    let mut cursor = root.walk();
    let func = root
        .named_children(&mut cursor)
        .find(|node| node.kind() == "function_item")?;
    let canon = |node: tree_sitter::Node<'_>| {
        rust::canonical_tokens(func, node.start_byte(), node.end_byte(), &source)
    };
    let child = |kind: &str| {
        let mut cursor = func.walk();
        func.children(&mut cursor).find(|node| node.kind() == kind)
    };
    let visibility = child("visibility_modifier").map(canon).unwrap_or_default();
    let qualifiers = child("function_modifiers").map(canon).unwrap_or_default();
    let name = func
        .child_by_field_name("name")
        .map(canon)
        .unwrap_or_default();
    let type_parameters = func
        .child_by_field_name("type_parameters")
        .map(canon)
        .unwrap_or_default();
    let where_clause = child("where_clause").map(canon).unwrap_or_default();
    let generics = format!("{type_parameters} {where_clause}")
        .trim()
        .to_string();
    let mut params = Vec::new();
    if let Some(parameters) = func.child_by_field_name("parameters") {
        let mut cursor = parameters.walk();
        for param in parameters.named_children(&mut cursor) {
            match param.kind() {
                "parameter" => {
                    let param_name = param
                        .child_by_field_name("pattern")
                        .map(canon)
                        .unwrap_or_default();
                    let ty = param
                        .child_by_field_name("type")
                        .map(canon)
                        .unwrap_or_default();
                    params.push(SignatureParam {
                        name: param_name,
                        ty,
                    });
                }
                "self_parameter" => {
                    let ty = canon(param);
                    params.push(SignatureParam {
                        name: "self".into(),
                        ty,
                    });
                }
                "variadic_parameter" => {
                    let ty = canon(param);
                    params.push(SignatureParam {
                        name: "...".into(),
                        ty,
                    });
                }
                _ => {
                    let full = canon(param);
                    params.push(SignatureParam {
                        name: full.clone(),
                        ty: full,
                    });
                }
            }
        }
    }
    let return_type = match func.child_by_field_name("return_type") {
        Some(node) => canon(node),
        None => "()".into(),
    };
    Some(ParsedSignature {
        visibility,
        qualifiers,
        name,
        generics,
        params,
        return_type,
    })
}

pub fn extract(text: &str) -> Result<Vec<Entity>, String> {
    rust::extract(text)
}
mod rust {
    use super::{BTreeMap, Entity, HashSet};
    use tree_sitter::Node;

    pub(super) fn extract(text: &str) -> Result<Vec<Entity>, String> {
        let mut parser = tree_sitter::Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .map_err(|e| format!("cannot load Rust grammar: {e}"))?;
        let tree = parser
            .parse(text, None)
            .ok_or_else(|| "Rust parser did not return a tree".to_string())?;
        let root = tree.root_node();
        if root.has_error() {
            return Err("malformed Rust syntax".into());
        }
        let mut used = HashSet::new();
        let mut entities = Vec::new();
        let mut cursor = root.walk();
        for child in root.named_children(&mut cursor) {
            if child.kind() != "function_item" {
                continue;
            }
            let Some(visibility) = direct_child(child, "visibility_modifier") else {
                continue;
            };
            let visibility_text =
                canonical_tokens(child, visibility.start_byte(), visibility.end_byte(), text);
            if !visibility_text.starts_with("pub") {
                continue;
            }
            let Some(name_node) = child.child_by_field_name("name") else {
                continue;
            };
            let name = slice(text, name_node);
            if name.is_empty() {
                continue;
            }
            let body_start = child
                .child_by_field_name("body")
                .map(|n| n.start_byte())
                .unwrap_or_else(|| child.end_byte());
            let sig_start = signature_start(child, body_start);
            let signature = canonical_tokens(child, sig_start, body_start, text);
            let id = format!("function:{name}");
            if !used.insert(id.clone()) {
                return Err("Ambiguous public function name.".into());
            }
            let signature_line = line_of(text, sig_start);
            let signature_end_line = signature_end_line(text, sig_start, body_start);
            let mut fields = BTreeMap::new();
            fields.insert("name".into(), name.to_string());
            fields.insert("signature".into(), signature);
            fields.insert("visibility".into(), visibility_text);
            let mut evidence = BTreeMap::new();
            evidence.insert("name".into(), name_node.start_position().row as u32 + 1);
            evidence.insert("signature".into(), signature_line);
            evidence.insert(
                "visibility".into(),
                visibility.start_position().row as u32 + 1,
            );
            entities.push(Entity {
                id,
                kind: "function".into(),
                label: name.to_string(),
                fields,
                links: BTreeMap::new(),
                line: signature_line,
                end: signature_end_line,
                evidence,
            });
        }
        Ok(entities)
    }

    fn slice<'a>(text: &'a str, node: Node<'_>) -> &'a str {
        &text[node.start_byte()..node.end_byte()]
    }

    fn line_of(text: &str, byte: usize) -> u32 {
        text.as_bytes()[..byte.min(text.len())]
            .iter()
            .filter(|&&b| b == b'\n')
            .count() as u32
            + 1
    }

    fn signature_end_line(text: &str, sig_start: usize, body_start: usize) -> u32 {
        let end = body_start.max(sig_start).min(text.len());
        let slice = &text[sig_start..end];
        let trimmed = slice.trim_end();
        if trimmed.is_empty() {
            return line_of(text, sig_start);
        }
        line_of(text, sig_start + trimmed.len() - 1)
    }

    fn direct_child<'tree>(node: Node<'tree>, kind: &str) -> Option<Node<'tree>> {
        let mut cursor = node.walk();

        node.children(&mut cursor)
            .find(|child| child.kind() == kind)
    }

    fn signature_start(node: Node<'_>, body_start: usize) -> usize {
        let mut cursor = node.walk();
        let mut start = node.start_byte();
        for child in node.children(&mut cursor) {
            if child.end_byte() > body_start {
                break;
            }
            if child.kind() == "attribute_item"
                || child.kind() == "attribute"
                || child.kind().contains("comment")
            {
                continue;
            }
            start = child.start_byte();
            break;
        }
        start
    }

    pub(super) fn canonical_tokens(node: Node<'_>, start: usize, end: usize, text: &str) -> String {
        let mut tokens = Vec::new();
        collect_tokens(node, start, end, text, &mut tokens);
        join_tokens(&tokens)
    }

    fn collect_tokens(node: Node<'_>, start: usize, end: usize, text: &str, out: &mut Vec<String>) {
        if node.end_byte() <= start || node.start_byte() >= end {
            return;
        }
        let kind = node.kind();
        if kind.contains("comment")
            || kind == "attribute_item"
            || kind == "attribute"
            || kind == "inner_attribute_item"
        {
            return;
        }
        if (kind == "comma" || kind == ",")
            && node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "parameters" | "where_clause"))
            && node.next_named_sibling().is_none()
        {
            return;
        }
        if node.child_count() == 0 {
            let from = node.start_byte().max(start);
            let to = node.end_byte().min(end);
            if from < to {
                let token = &text[from..to];
                if !token.trim().is_empty() {
                    out.push(token.to_string());
                }
            }
            return;
        }
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            collect_tokens(child, start, end, text, out);
        }
    }

    fn join_tokens(tokens: &[String]) -> String {
        let mut out = String::new();
        let mut previous: Option<&str> = None;
        for token in tokens {
            if token.is_empty() {
                continue;
            }
            if let Some(prev) = previous
                && needs_space(prev, token)
            {
                out.push(' ');
            }
            out.push_str(token);
            previous = Some(token.as_str());
        }
        out
    }

    fn needs_space(prev: &str, next: &str) -> bool {
        let Some(next_first) = next.chars().next() else {
            return false;
        };
        let Some(prev_last) = prev.chars().last() else {
            return false;
        };
        if next == "<" || (next == "(" && (prev_last.is_alphanumeric() || prev == ">")) {
            return false;
        }
        if ",;:.)]>?".contains(next_first) {
            return false;
        }
        if "([<&*!.'#".contains(prev_last) {
            return false;
        }
        if prev == "::" || prev == "." {
            return false;
        }
        if prev == ":" && next == ":" {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "syntax")]
    #[test]
    fn rust_extracts_public_functions_and_canonical_signatures() {
        let text = "\
#[inline]
pub fn open(
    path: &str,
    // comments do not belong to the signature
    mode: Mode,
) -> Result<(), Error> {
    body();
}

fn private() {}
";
        let entities = extract(text).unwrap();
        assert_eq!(entities.len(), 1);
        let entity = &entities[0];
        assert_eq!(entity.kind, "function");
        assert_eq!(entity.label, "open");
        assert_eq!(
            entity.fields.get("signature").map(String::as_str),
            Some("pub fn open(path: &str, mode: Mode) -> Result<(), Error>")
        );
        assert_eq!(entity.line, 2);
        assert_eq!(entity.end, 6);
        assert_eq!(entity.evidence.get("signature"), Some(&2));
    }

    #[test]
    fn rust_signatures_ignore_whitespace_comments_and_body_changes() {
        let old = "\
pub fn open(path: &str, mode: Mode) -> Result<(), Error> {
    old_body();
}
";
        let new = "\
// a comment above
pub fn open(
    path: &str,
    mode: Mode,
) -> Result<(), Error> {
    new_body();
}
";
        let a = extract(old).unwrap();
        let b = extract(new).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(b.len(), 1);
        assert_eq!(a[0].fields.get("signature"), b[0].fields.get("signature"));
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn rust_generics_attributes_and_reduced_visibility() {
        let text = "\
#[cfg(feature = \"x\")]
pub(crate) fn map<T: Clone>(
    input: T,
) -> Vec<T>
where
    T: Send,
{
    vec![input]
}
";
        let entities = extract(text).unwrap();
        assert_eq!(entities.len(), 1);
        assert_eq!(
            entities[0].fields.get("visibility").map(String::as_str),
            Some("pub(crate)")
        );
        assert_eq!(
            entities[0].fields.get("signature").map(String::as_str),
            Some("pub(crate) fn map<T: Clone>(input: T) -> Vec<T> where T: Send")
        );
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn rust_duplicate_names_and_non_functions() {
        let text = "\
pub fn dup() {}
pub fn dup() {}
pub struct Ignored { x: u8 }
impl Ignored {
    pub fn method(&self) {}
}
";
        assert!(extract(text).is_err());
    }
    #[test]
    fn malformed_rust_is_an_error() {
        assert!(extract("pub fn broken(").is_err());
    }

    fn revision(old: &str, new: &str) -> Vec<crate::lens::model::Change> {
        crate::lens::model::compare(extract(old).unwrap(), extract(new).unwrap()).unwrap()
    }

    fn signature(entity: &Entity) -> &str {
        entity.fields.get("signature").map(String::as_str).unwrap()
    }

    #[test]
    fn impact_classifies_added_and_removed_functions() {
        let added = impact(None, Some("pub fn open()"));
        assert_eq!(added.label, "Added");
        assert_eq!(
            added.reason,
            "New public function; existing callers are unaffected."
        );
        let removed = impact(Some("pub fn open()"), None);
        assert_eq!(removed.label, "Potentially breaking");
        assert_eq!(
            removed.reason,
            "Existing callers can no longer call this function."
        );
        assert_eq!(describe_change(None, Some("pub fn open()")).0, "Added");
    }

    #[test]
    fn revision_pair_covers_added_removed_and_unchanged_body() {
        let added = revision("pub fn one() {}", "pub fn one() {}\npub fn two() {}");
        assert_eq!(added.len(), 1);
        assert!(added[0].old.is_none());
        assert_eq!(added[0].new.as_ref().unwrap().id, "function:two");
        let added_impact = impact(None, added[0].new.as_ref().map(signature));
        assert_eq!(added_impact.label, "Added");

        let removed = revision("pub fn one() {}\npub fn two() {}", "pub fn one() {}");
        assert_eq!(removed.len(), 1);
        assert!(removed[0].new.is_none());
        assert_eq!(removed[0].old.as_ref().unwrap().id, "function:two");
        let removed_impact = impact(removed[0].old.as_ref().map(signature), None);
        assert_eq!(removed_impact.label, "Potentially breaking");
        assert!(removed_impact.reason.contains("no longer call"));

        assert!(revision("pub fn one() { old(); }", "pub fn one() { new(); }").is_empty());
        let unchanged = impact(Some("pub fn one()"), Some("pub fn one()"));
        assert_eq!(unchanged.label, "Unchanged");
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn revision_pair_covers_signature_changes() {
        let old = "pub fn parse(input: &str) -> u32 { 0 }";
        let new = "pub fn parse(input: String) -> u64 { 0 }";
        let changes = revision(old, new);
        assert_eq!(changes.len(), 1);
        let old_sig = changes[0].old.as_ref().map(signature);
        let new_sig = changes[0].new.as_ref().map(signature);
        let result = impact(old_sig, new_sig);
        assert_eq!(result.label, "Potentially breaking");
        assert!(
            result.reason.contains("Parameter type changed"),
            "{}",
            result.reason
        );
        assert!(
            result.reason.contains("Return type changed"),
            "{}",
            result.reason
        );

        let added_param = revision(
            "pub fn parse(input: &str) -> u32 { 0 }",
            "pub fn parse(input: &str, limit: u32) -> u32 { 0 }",
        );
        assert_eq!(added_param.len(), 1);
        let result = impact(
            added_param[0].old.as_ref().map(signature),
            added_param[0].new.as_ref().map(signature),
        );
        assert!(
            result.reason.contains("Required parameter added"),
            "{}",
            result.reason
        );

        let removed_param = revision(
            "pub fn parse(input: &str, limit: u32) -> u32 { 0 }",
            "pub fn parse(input: &str) -> u32 { 0 }",
        );
        assert_eq!(removed_param.len(), 1);
        let result = impact(
            removed_param[0].old.as_ref().map(signature),
            removed_param[0].new.as_ref().map(signature),
        );
        assert!(
            result.reason.contains("Parameter removed"),
            "{}",
            result.reason
        );
    }

    #[test]
    fn parameter_rename_is_non_breaking() {
        let old = "pub fn open(path: &str) -> bool { true }";
        let new = "pub fn open(file: &str) -> bool { true }";
        let changes = revision(old, new);
        assert_eq!(changes.len(), 1);
        let result = impact(
            changes[0].old.as_ref().map(signature),
            changes[0].new.as_ref().map(signature),
        );
        assert_eq!(result.label, "Non-breaking");
        assert_eq!(result.reason, "Parameter renamed; callers are unaffected.");

        let renamed_and_retyped = impact(
            Some("pub fn open(path: &str)"),
            Some("pub fn open(file: String)"),
        );
        assert_eq!(renamed_and_retyped.label, "Potentially breaking");
        assert!(
            renamed_and_retyped
                .reason
                .contains("Parameter type changed"),
            "{}",
            renamed_and_retyped.reason
        );
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn impact_names_qualifier_and_generic_changes() {
        let qualifiers = impact(Some("pub fn run()"), Some("pub async fn run()"));
        assert!(
            qualifiers.reason.contains("Function qualifiers changed"),
            "{}",
            qualifiers.reason
        );
        let unsafe_change = impact(Some("pub fn run()"), Some("pub unsafe fn run()"));
        assert!(unsafe_change.reason.contains("Function qualifiers changed"));
        let const_change = impact(Some("pub fn run()"), Some("pub const fn run()"));
        assert!(const_change.reason.contains("Function qualifiers changed"));
        let extern_change = impact(Some("pub fn run()"), Some("pub extern \"C\" fn run()"));
        assert!(extern_change.reason.contains("Function qualifiers changed"));
        let visibility_change = impact(Some("pub fn run()"), Some("pub(crate) fn run()"));
        assert!(
            visibility_change
                .reason
                .contains("Function qualifiers changed")
        );
        let generics = impact(
            Some("pub fn map<T>(value: T)"),
            Some("pub fn map<T: Clone>(value: T)"),
        );
        assert!(
            generics.reason.contains("Generic signature changed"),
            "{}",
            generics.reason
        );
    }

    #[test]
    fn signature_token_diff_splits_changed_parameters_and_return_type() {
        let old = "pub fn open(path: &str, mode: Mode) -> bool";
        let new = "pub fn open(file: &str, mode: Mode) -> u64";
        let (old_segments, new_segments) = signature_tokens_diff(old, new);
        let old_text: String = old_segments.iter().map(|(text, _)| text.as_str()).collect();
        let new_text: String = new_segments.iter().map(|(text, _)| text.as_str()).collect();
        assert_eq!(old_text, old);
        assert_eq!(new_text, new);
        let changed = |segments: &[(String, bool)]| {
            segments
                .iter()
                .filter(|(_, changed)| *changed)
                .map(|(text, _)| text.as_str())
                .collect::<Vec<_>>()
                .join("")
        };
        assert!(changed(&old_segments).contains("path"), "{old_segments:?}");
        assert!(!changed(&old_segments).contains("mode"));
        assert!(changed(&new_segments).contains("file"), "{new_segments:?}");
        assert!(changed(&new_segments).contains("u64"), "{new_segments:?}");
        assert!(!changed(&new_segments).contains("mode"));
        assert!(!changed(&new_segments).contains("&str"));

        let (same_old, same_new) = signature_tokens_diff(old, old);
        assert!(same_old.iter().all(|(_, changed)| !changed));
        assert!(same_new.iter().all(|(_, changed)| !changed));
    }

    #[test]
    fn changed_signature_lines_narrows_multiline_parameter_edits() {
        let old = "pub fn open(\n    path: &str,\n    mode: Mode,\n) -> bool";
        let new = "pub fn open(\n    path: &str,\n    limit: usize,\n) -> Result<(), Error>";
        assert_eq!(changed_signature_lines(old, 10, new, 20), Some((12, 22)));
        assert_eq!(changed_signature_lines(old, 10, old, 10), None);

        let added_line =
            "pub fn open(\n    path: &str,\n    mode: Mode,\n    limit: usize,\n) -> bool";
        assert_eq!(
            changed_signature_lines(old, 10, added_line, 20),
            Some((13, 23))
        );
        assert_eq!(
            changed_signature_lines("pub fn open(path: &str)", 4, "pub fn open(path: String)", 9),
            Some((4, 9))
        );
    }

    #[cfg(feature = "syntax")]
    #[test]
    fn reduced_visibility_is_removed_and_multiline_signature_range_is_kept() {
        let changes = revision(
            "pub fn open(path: &str) -> bool { true }",
            "fn open(path: &str) -> bool { true }",
        );
        assert_eq!(changes.len(), 1);
        assert!(changes[0].new.is_none());
        assert_eq!(changes[0].old.as_ref().unwrap().id, "function:open");

        let old = "#[inline]\npub fn open(\n    path: &str,\n    mode: Mode,\n) -> Result<(), Error> {\n    old();\n}\n";
        let new = "pub fn open(\n    path: &str,\n    limit: usize,\n) -> Result<(), Error> {\n    new();\n}\n";
        let changes = revision(old, new);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].line, 1);
        assert_eq!(changes[0].end, 4);

        let old_entity = &extract(old).unwrap()[0];
        assert_eq!(old_entity.line, 2);
        assert_eq!(old_entity.end, 5);
        assert_eq!(old_entity.evidence.get("signature"), Some(&2));
        let new_entity = &extract(new).unwrap()[0];
        assert_eq!(new_entity.line, 1);
        assert_eq!(new_entity.end, 4);
        assert_eq!(new_entity.evidence.get("signature"), Some(&1));
    }
}
