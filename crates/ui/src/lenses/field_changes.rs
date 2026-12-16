use diffz_core::lens::model::Change;
use std::collections::BTreeMap;

pub(super) fn field_changes(c: &Change) -> Vec<(&str, Option<&str>, Option<&str>)> {
    let mut fields: BTreeMap<&str, (Option<&str>, Option<&str>)> = BTreeMap::new();
    if let Some(old) = &c.old {
        for (name, value) in &old.fields {
            fields.insert(name.as_str(), (Some(value.as_str()), None));
        }
    }
    if let Some(new) = &c.new {
        for (name, value) in &new.fields {
            fields
                .entry(name.as_str())
                .and_modify(|(_, new_value)| *new_value = Some(value.as_str()))
                .or_insert((None, Some(value.as_str())));
        }
    }
    fields
        .into_iter()
        .filter(|(_, (old, new))| old != new)
        .map(|(name, (old, new))| (name, old, new))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use diffz_core::domain::Side;
    use diffz_core::lens::model::Entity;

    fn entity(fields: &[(&str, &str)]) -> Entity {
        Entity {
            fields: fields
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            ..Default::default()
        }
    }

    fn change(old: Option<Entity>, new: Option<Entity>) -> Change {
        Change {
            old,
            new,
            side: Side::Right,
            line: 1,
            end: 1,
        }
    }

    #[test]
    fn unchanged_fields_omitted() {
        let c = change(
            Some(entity(&[("a", "1"), ("b", "2")])),
            Some(entity(&[("a", "1"), ("b", "2")])),
        );
        assert!(field_changes(&c).is_empty());
    }

    #[test]
    fn changed_type() {
        let c = change(
            Some(entity(&[("type", "string")])),
            Some(entity(&[("type", "int")])),
        );
        assert_eq!(
            field_changes(&c),
            vec![("type", Some("string"), Some("int"))]
        );
    }

    #[test]
    fn removed_field() {
        let c = change(
            Some(entity(&[("a", "1"), ("b", "2")])),
            Some(entity(&[("a", "1")])),
        );
        assert_eq!(field_changes(&c), vec![("b", Some("2"), None)]);
    }

    #[test]
    fn added_model() {
        let c = change(None, Some(entity(&[("b", "2"), ("a", "1")])));
        assert_eq!(
            field_changes(&c),
            vec![("a", None, Some("1")), ("b", None, Some("2"))]
        );
    }
}
