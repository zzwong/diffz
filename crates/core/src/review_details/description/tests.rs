use super::*;
use crate::{
    domain::Snapshot,
    patch::{ParseLimits, parse_patch},
};

fn review(raw: &str) -> Arc<Snapshot> {
    let mut snapshot = Snapshot::new(
        "Demo".into(),
        parse_patch(b"", ParseLimits::default()).unwrap(),
        None,
        vec![],
    );
    snapshot.overview.description = Some(raw.into());
    Arc::new(snapshot)
}

fn images(review: &Arc<Snapshot>) -> Vec<Picture> {
    blocks(review)
        .into_iter()
        .filter_map(|b| match b {
            Block::Image(p) => Some(p),
            _ => None,
        })
        .collect()
}

#[test]
fn positions_are_original_bytes_and_references_are_per_occurrence_and_open_review() {
    let html = r#"<img width="320" height='200' alt="Café" src="https://example.org/a" />"#;
    let md = "![Controls](https://example.org/a)";
    let raw = format!("Héllo\r\n\r\n{html}\r\n\r\nBetween\r\n\r\n{md}\r\n\r\nAfter");
    let current = review(&raw);
    let parts = blocks(&current);
    let [
        Block::Text(a),
        Block::Image(first),
        Block::Text(b),
        Block::Image(second),
        Block::Text(c),
    ] = parts.as_slice()
    else {
        panic!("wrong segmentation")
    };
    assert_eq!(
        (a.trim(), b.trim(), c.trim()),
        ("Héllo", "Between", "After")
    );
    assert_eq!(&raw[first.span.clone()], html);
    assert_eq!(&raw[second.span.clone()], md);
    assert_eq!(first.alt, "Café");
    assert_eq!(second.alt, "Controls");
    assert_eq!(first.dimensions, Some((320, 200)));
    assert_eq!(second.dimensions, None);
    assert_eq!(
        first.source.address(&current),
        Some("https://example.org/a")
    );
    assert_eq!(first.source, images(&current)[0].source);
    assert_ne!(first.source, second.source);
    assert!(second.source.address(&review(&raw)).is_none());
}

#[test]
fn no_hidden_nested_joined_or_ambiguous_candidates() {
    let image = "![alt](https://example.org/a)";
    for raw in [
        format!("```md\n{image}\n```"),
        format!("    {image}"),
        format!("`{image}`"),
        format!("<!--\n\n{image}\n\n-->"),
        format!("a <!--\n\n{image}"),
        format!("a <!--\n\n{image}\n\n-->\n\nAfter"),
        format!("> {image}"),
        format!("- {image}"),
        format!("|x|\n|---|\n|{image}|"),
        format!("x {image}"),
        format!("[{image}](https://example.org)"),
        "!<!-- -->[x](https://example.org)".into(),
        "![x](data:image/png;base64,AA)".into(),
        "![v](https://example.org/x.SVG?a)".into(),
        "![x](https://example.org/&#97;)".into(),
        "![x](https://example.org/%2Fa)".into(),
        "https://example.org/a".into(),
        "<img width='1' height='2' width='3' src='https://example.org/a'>".into(),
        "<img width='8192' height='8192' src='https://example.org/a'>".into(),
        "<img width='1' height='0' src='https://example.org/a'>".into(),
        "<img width='+1' height='1' src='https://example.org/a'>".into(),
        "<img width='1' height='2' src='https://example.org/a' onload='x'>".into(),
        "<img width='1' height='2' src='https://example.org/a'> tail".into(),
        "<img width='1' src='https://example.org/a'>".into(),
    ] {
        assert!(images(&review(&raw)).is_empty(), "{raw}");
    }
}

#[test]
fn preserve_links_and_literal_examples_without_granting_reads() {
    let raw = "|x|\n|---|\n|![a](https://example.org/a)|\n\n```md\n![a](demo)\n```\n\n<!-- hide -->\n\nInline <img src='https://example.org/b'> and ![c](https://example.org/c)";
    let parts = blocks(&review(raw));
    let [Block::Text(t)] = parts.as_slice() else {
        panic!()
    };
    assert!(t.contains("|[image: a](https://example.org/a)|"));
    assert!(t.contains("```md\n![a](demo)\n```"));
    assert!(!t.contains("hide"));
    assert!(
        t.contains("Inline [image](https://example.org/b) and [image: c](https://example.org/c)")
    );
}

#[test]
fn legacy_embedded_images_do_not_become_clickable_links() {
    let current =
        review("Inline ![a](data:image/png;base64,DEMO)\n\n`![code](data:image/png;base64,AA)`");
    let parts = blocks(&current);
    let [Block::Text(t)] = parts.as_slice() else {
        panic!()
    };
    assert_eq!(
        t,
        "Inline [Image unavailable]\n\n`![code](data:image/png;base64,AA)`"
    );
}

#[test]
fn bounded_body_markup_and_occurrences() {
    let many = "![a](https://example.org/a)\n\n".repeat(MAX_IMAGES + 1);
    assert_eq!(images(&review(&many)).len(), MAX_IMAGES);
    assert!(images(&review(&(many + &"x".repeat(MAX_BODY)))).is_empty());
    assert!(
        images(&review(&format!(
            "![a](https://example.org/{})",
            "x".repeat(MAX_MARKUP)
        )))
        .is_empty()
    );
}
