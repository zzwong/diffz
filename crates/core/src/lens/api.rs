use super::model::Entity;
use std::collections::{BTreeMap, HashSet};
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
            let mut fields = BTreeMap::new();
            fields.insert("name".into(), name.to_string());
            fields.insert("signature".into(), signature);
            fields.insert("visibility".into(), visibility_text);
            let mut evidence = BTreeMap::new();
            evidence.insert("name".into(), name_node.start_position().row as u32 + 1);
            evidence.insert("signature".into(), child.start_position().row as u32 + 1);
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
                line: child.start_position().row as u32 + 1,
                end: child
                    .child_by_field_name("body")
                    .unwrap_or(child)
                    .start_position()
                    .row as u32
                    + 1,
                evidence,
            });
        }
        Ok(entities)
    }

    fn slice<'a>(text: &'a str, node: Node<'_>) -> &'a str {
        &text[node.start_byte()..node.end_byte()]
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

    fn canonical_tokens(node: Node<'_>, start: usize, end: usize, text: &str) -> String {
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
}
