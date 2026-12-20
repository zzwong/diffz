mod padding;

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

const VIDEO: &str = "https://user-images.githubusercontent.com/42/sunset.mp4";

#[test]
fn only_bare_upload_lines_become_video_names() {
    let raw = format!(
        "Before\r\n{VIDEO}\r\nAfter\n\nhttps://github.com/user-attachments/assets/été.WEBM\n\nhttps://private-user-images.githubusercontent.com/9/demo.Mov"
    );
    let parts = blocks(&review(&raw));
    let [Block::WithVideos(passages)] = parts.as_slice() else {
        panic!("expected a single prose slot")
    };
    let [
        Passage::Text(a),
        Passage::Video { offset, name, .. },
        Passage::Text(b),
        Passage::Video { name: second, .. },
        Passage::Video { name: third, .. },
    ] = passages.as_slice()
    else {
        panic!("wrong passages")
    };
    assert_eq!((a.trim(), b.trim()), ("Before", "After"));
    assert_eq!(*offset, raw.find(VIDEO).unwrap());
    assert_eq!(
        (name.as_str(), second.as_str(), third.as_str()),
        ("sunset.mp4", "été.WEBM", "demo.Mov")
    );
    assert_eq!(parsed_links(&format!("See {VIDEO} here.")), [VIDEO]);
    for raw in [
        format!("See {VIDEO}"),
        format!("{VIDEO} here"),
        format!("<{VIDEO}>"),
        format!("[{VIDEO}]({VIDEO})"),
        format!("`{VIDEO}`"),
        format!("    {VIDEO}"),
        format!("```\n{VIDEO}\n```"),
        format!("<!--\n\n{VIDEO}\n\n-->"),
        format!("hidden <!--\n\n{VIDEO}"),
        format!("<!-- -->{VIDEO}"),
        format!("<details>\n\n{VIDEO}\n\n</details>"),
        format!("- {VIDEO}"),
        format!("> {VIDEO}"),
        format!("| clip |\n|---|\n| {VIDEO} |"),
        format!("**{VIDEO}**"),
    ] {
        assert!(
            !blocks(&review(&raw))
                .iter()
                .any(|b| matches!(b, Block::WithVideos(_))),
            "{raw}"
        );
    }
}

#[test]
fn video_requires_an_exact_host_route_and_literal_file_extension() {
    for url in [
        "http://user-images.githubusercontent.com/42/demo.mp4",
        "https://github.com/demo.mp4",
        "https://github.com/o/r/blob/main/demo.mp4",
        "https://github.com/o/r/releases/download/v1/demo.mp4",
        "https://raw.githubusercontent.com/o/r/main/demo.mp4",
        "https://github.com/user-attachments/assets/12345678-1234-4234-8234-123456789011",
        "https://github.com/user-attachments/assets/dir/demo.mp4",
        "https://github.com/user-attachments/assets/../demo.mp4",
        "https://user-images.githubusercontent.com.evil.example/42/demo.mp4",
        "https://baduser-images.githubusercontent.com/42/demo.mp4",
        "https://user-images.githubusercontent.com@evil.example/42/demo.mp4",
        "https://user-images.githubusercontent.com:443/42/demo.mp4",
        "https://user-images.githubusercontent.com/o/r/demo.mp4",
        "https://user-images.githubusercontent.com/42/demo.mp4.exe",
        "https://user-images.githubusercontent.com/42/demo%2Emp4",
        "https://user-images.githubusercontent.com/42/demo.png?name=demo.mp4",
    ] {
        assert!(
            matches!(&blocks(&review(url))[..], [Block::Text(t)] if t == url),
            "{url}"
        );
    }
    let credentialed = VIDEO.replace("https://", "https://demo:invented@");
    assert!(!filter_media(&credentialed, |_| false).contains("invented"));
    for url in [
        credentialed,
        format!("{VIDEO}?jwt=DEMO"),
        format!("{VIDEO}#DEMO"),
        VIDEO.replace("sunset", "a%2Fb"),
        VIDEO.replace("sunset", "a\u{202e}b"),
        VIDEO.replace("sunset", "demo%20name"),
    ] {
        assert!(
            matches!(&blocks(&review(&url))[..], [Block::Text(t)] if t == "Video unavailable"),
            "{url}"
        );
    }
}

#[test]
fn withheld_uploads_consume_the_whole_token_but_not_prose_or_opaque_links() {
    for suffix in [
        "?",
        "?raw=1&name=preview!",
        "?a=1&amp;b=sample...",
        "#chapter;",
        "!",
        ")",
        "?jwt=sample!",
    ] {
        let raw = format!("One\r\n  {VIDEO}{suffix}\t\r\nTwo");
        let expected = "One\r\n  Video unavailable\t\r\nTwo";
        assert_eq!(filter_media(&raw, |_| false), expected);
        assert_eq!(filter_media_excerpt(&raw, |_| false), expected);
        assert!(matches!(&blocks(&review(&raw))[..], [Block::Text(t)] if t == expected));
    }
    for raw in [
        format!("See {VIDEO}?raw=1&name=preview!"),
        format!("{VIDEO}? More text."),
        format!("[clip]({VIDEO}?raw=1)"),
        "https://github.com/user-attachments/assets/opaque?name=demo.mp4!".into(),
    ] {
        assert_eq!(filter_media(&raw, |_| false), raw);
        assert!(matches!(&blocks(&review(&raw))[..], [Block::Text(t)] if t == &raw));
        assert_eq!(parsed_links(&raw).len(), 1);
    }
}

#[test]
fn video_tokens_do_not_depend_on_gfm_link_boundaries() {
    let private = VIDEO.replace("https://", "https://demo_name:DEMO_PRIVATE@");
    for gap in ["", "\u{a0}", "\u{2003}", "\u{202f}\t"] {
        for token in [
            &private,
            &format!("{private}!"),
            &format!("{private}?jwt=DEMO_SIGNED!"),
            &format!("{VIDEO}?raw=1"),
            &format!("{VIDEO}!"),
        ] {
            let raw = format!("Before\r\n{gap}{token}{gap}\r\nAfter");
            let expected = format!("Before\r\n{gap}Video unavailable{gap}\r\nAfter");
            assert!(filter_media(&raw, |_| false) == expected);
            assert!(filter_media_excerpt(&raw, |_| false) == expected);
            assert!(matches!(&blocks(&review(&raw))[..], [Block::Text(t)] if t == &expected));
        }
        for raw in [format!("{gap}{VIDEO}"), format!("{VIDEO}{gap}")] {
            assert!(match &blocks(&review(&raw))[..] {
                [Block::WithVideos(p)] =>
                    matches!(&p[..], [Passage::Video {name, ..}] if name == "sunset.mp4"),
                [Block::Text(t)] => t.trim() == "Video unavailable",
                _ => false,
            });
        }
    }
}

#[test]
fn decorated_uploads_are_inert_even_without_a_complete_autolink() {
    let private = VIDEO.replace("https://", "https://demo_name:DEMO_PRIVATE@");
    for (i, token) in [
        format!("{VIDEO}<"),
        format!("{VIDEO}?raw=1<"),
        format!("{VIDEO}?name=a&nbsp;b"),
        format!("{VIDEO}?name=a&#32;b"),
        format!("{private}?jwt=a&#32;b"),
        format!("{VIDEO}&nbsp;"),
        format!("&#160;{VIDEO}&#x2003;"),
        format!("{private}<&nbsp;"),
        format!("&ensp;{private}&#60;"),
        format!("&#xA0;{}?jwt=DEMO_SIGNED!", private.to_ascii_uppercase()),
        format!("{private}…"),
        format!("{private}&nbsp;!"),
        format!("&lt;{private}&gt;"),
        format!("&ZeroWidthSpace;{VIDEO}&#x200B;"),
        format!("&nbsp;{VIDEO}&nbsp;<"),
        private.replace("sunset.mp4", "opaque"),
        "HtTpS://demo_name:DEMO_PRIVATE@GitHub.Com/user-attachments/assets/clip.MOV<".into(),
        "HTTPS://PRIVATE-USER-IMAGES.GITHUBUSERCONTENT.COM/1/clip.WEBM#part".into(),
    ]
    .iter()
    .enumerate()
    {
        let raw = format!("Before\r\n  {token}\t\r\nAfter");
        let expected = "Before\r\n  Video unavailable\t\r\nAfter";
        assert!(
            filter_media(&raw, |_| false) == expected,
            "storage case {i}"
        );
        assert!(
            filter_media_excerpt(&raw, |_| false) == expected,
            "excerpt case {i}"
        );
        assert!(
            matches!(&blocks(&review(&raw))[..], [Block::Text(t)] if t == expected),
            "projection case {i}"
        );
    }
}

const AUTHOR_LINKS: &str = r"[Fix \[Image unavailable\]](https://example.org/help)

[Image unavailable]

[Image unavailable]: https://example.org/guide

[Guide](https://example.org/guide)";

#[test]
fn author_links_in_comments_survive_the_shared_markdown_preview() {
    let preview = super::super::visible_markdown(AUTHOR_LINKS);
    let tree = markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
    let doc = markup::Document::new(&tree);
    let targets: Vec<_> = doc
        .nodes
        .iter()
        .filter_map(|node| match node {
            Node::Link(l) => Some(&l.url),
            Node::LinkReference(l) => Some(&doc.definitions[l.identifier.as_str()].url),
            _ => None,
        })
        .collect();
    assert_eq!(
        targets,
        [
            "https://example.org/help",
            "https://example.org/guide",
            "https://example.org/guide"
        ]
    );
    assert_eq!(preview, AUTHOR_LINKS);
}

#[test]
fn author_links_survive_beside_a_withheld_description_image() {
    let url = "https://private-user-images.githubusercontent.com/1/shot.PNG?jwt=DEMO";
    for prefix in ["", url] {
        let raw = format!(
            "{prefix}\n\n{AUTHOR_LINKS}\n\n[See \\[Image unavailable\\] here](#nested)\n\n[Image unavailable][]"
        );
        let stored = filter_media(&raw, |url| url.contains("?jwt="));
        assert_eq!(
            parsed_links(&stored),
            [
                "https://example.org/help",
                "https://example.org/guide",
                "https://example.org/guide",
                "#nested",
                "https://example.org/guide"
            ]
        );
        assert!(super::super::visible_markdown(&stored).contains(AUTHOR_LINKS));
    }
    assert_eq!(
        parsed_links("[See [Image unavailable] here](#nested)"),
        ["#nested"]
    );
    assert_eq!(
        parsed_links("A [[[Image unavailable]](#first)](#second) and [Guide](#guide)."),
        ["#first", "#guide"]
    );
    assert_eq!(
        parsed_links(
            "A [Image unavailable] and [Guide][Image unavailable].\n\n[Image unavailable]: #guide"
        ),
        ["#guide", "#guide"]
    );
}

#[test]
fn withheld_upload_labels_stay_inert_in_new_and_saved_descriptions() {
    let address = "https://demo_name:DEMO@github.com/user-attachments/assets/shot.PnG";
    let raw = format!("{address}\n\n[Image unavailable]: https://example.org/guide");
    let stored = filter_media(&raw, |_| false);
    for body in [&stored, &raw] {
        let parts = blocks(&review(body));
        let [Block::Text(text)] = parts.as_slice() else {
            panic!("expected prose only")
        };
        let root = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        assert_eq!(root.to_string().trim(), "[Image unavailable]");
        assert!(parsed_links(body).is_empty());
    }
    assert_eq!(
        filter_media_excerpt(&raw, |_| false),
        raw.replace(address, UNAVAILABLE)
    );
}

#[test]
fn withheld_upload_labels_stay_literal_when_projection_exposes_a_definition() {
    let address = "https://private-user-images.githubusercontent.com/1/shot.PNG?jwt=DEMO";
    for (prose, expected, links) in [
        ("", "", vec![]),
        (
            "See [Guide][Image unavailable].",
            "See Guide.",
            vec!["Guide"],
        ),
        (
            "See [`[Image unavailable]`](#example).",
            "See [Image unavailable].",
            vec!["[Image unavailable]"],
        ),
        (
            "See [Guide](#guide) and [Image unavailable](#example).",
            "See Guide and Image unavailable.",
            vec!["Guide", "Image unavailable"],
        ),
    ] {
        let raw = format!("{address}\n\n{prose}\n\n<!-- note -->[Image unavailable]: #guide");
        let signed = |url: &str| url.contains("?jwt=");
        let plain = raw.replace(address, UNAVAILABLE);
        assert_eq!(filter_media_excerpt(&raw, signed), plain);
        let stored = filter_media(&raw, signed);
        assert!(!stored.contains("DEMO"));
        // Plain excerpts are never Markdown input. Both Markdown previews read
        // the stored body, including after a second pass through the filter.
        for body in [&stored, &filter_media(&stored, signed)] {
            let parts = blocks(&review(body));
            let [Block::Text(text)] = parts.as_slice() else {
                panic!("expected prose only")
            };
            for preview in [text.clone(), super::super::visible_markdown(body)] {
                let tree = markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
                let labels: Vec<_> = markup::Document::new(&tree)
                    .nodes
                    .into_iter()
                    .filter(|n| matches!(n, Node::Link(_) | Node::LinkReference(_)))
                    .map(Node::to_string)
                    .collect();
                assert_eq!(labels, links, "{preview}");
                assert_eq!(tree.to_string(), format!("{UNAVAILABLE}{expected}"));
            }
            let pair =
                "Before\n\n![A](https://example.org/a)\n\nAfter\n\n![B](https://example.org/b)";
            let pictures = images(&review(&format!("{pair}\n\n{body}")));
            assert_eq!(pictures.len(), 2);
            assert!(!pictures[0].paired_before);
        }
    }
}

#[test]
fn withheld_thumbnails_preserve_only_the_original_link_occurrences() {
    let image = "![Watch the demo](data:image/png,DEMO)";
    let demo = "https://example.com/demo";
    let raw = format!(
        "É {image} [{image}]({demo}) [**Watch** <!-- note -->{image}][demo]\n\n\
         [[{image}](data:image/png,DEMO)]({demo})\n\n[demo]: {demo}\n\n[Image unavailable]: #other"
    );
    let joined = format!("{image}<!-- gap -->[{image}]({demo})");
    for body in [&joined, &filter_media(&joined, |_| false)] {
        assert_eq!(parsed_links(body), [demo]);
    }
    let stored = filter_media(&raw, |_| false);
    for body in [&raw, &stored, &filter_media(&stored, |_| false)] {
        assert_eq!(parsed_links(body), [demo, demo]);
        let parts = blocks(&review(body));
        let [Block::Text(text)] = parts.as_slice() else {
            panic!()
        };
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        let labels: Vec<_> = markup::Document::new(&tree)
            .nodes
            .into_iter()
            .filter(|n| matches!(n, Node::Link(_)))
            .map(Node::to_string)
            .collect();
        assert_eq!(labels, [UNAVAILABLE, "Watch [Image unavailable]"]);
        assert!(!text.contains("DEMO"));
    }
}

#[test]
fn withheld_thumbnails_cannot_create_a_definition() {
    let raw = "[![Grid](data:image/png,DEMO)]: #other\n\n[Image unavailable]: #guide";
    for body in [raw, &filter_media(raw, |_| false)] {
        let parts = blocks(&review(body));
        let [Block::Text(text)] = parts.as_slice() else {
            panic!()
        };
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        assert_eq!(tree.to_string(), "[[Image unavailable]]: #other");
        assert_eq!(markup::Document::new(&tree).definitions.len(), 1);
    }
}

#[test]
fn withheld_thumbnails_do_not_promote_caption_addresses() {
    let video = "https://github.com/user-attachments/assets/demo.mp4";
    for address in [
        video.into(),
        video.replace("https", "HTTPS"),
        format!("<{video}>"),
        video.replace('h', "&#104;"),
        video.replace("://", "&colon;&sol;&sol;"),
    ] {
        for target in ["#here", "https://example.com/demo?jwt=DEMO"] {
            let raw =
                format!("[caption\n{address}\n![shot](signed.png?jwt=X)]({target})\n\n{video}");
            let stored = filter_media(&raw, |u| u.contains("?jwt="));
            assert!(!stored.contains("jwt="));
            assert_eq!(filter_media(&stored, |u| u.contains("?jwt=")), stored);
            let parts = blocks(&review(&stored));
            let [Block::WithVideos(p)] = parts.as_slice() else {
                panic!("{stored}")
            };
            let [Passage::Text(text), Passage::Video { offset, .. }] = p.as_slice() else {
                panic!("{stored}")
            };
            assert_eq!(*offset, stored.rfind(video).unwrap());
            let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
            let shown = if address.starts_with("HTTPS") {
                &address
            } else {
                video
            };
            let (tail, links) = if target == "#here" {
                ("", vec![target])
            } else {
                (" [Image unavailable]", vec![])
            };
            assert_eq!(
                tree.to_string(),
                format!("caption\n{shown}\n{UNAVAILABLE}{tail}")
            );
            assert_eq!(parsed_links(text), links);
        }
    }
}

#[test]
fn withheld_thumbnails_leave_literal_examples_in_captions_alone() {
    let raw = format!("[Example `start\n{VIDEO}\nend` ![Grid](data:image/png,DEMO)](#demo)");
    let expected = raw.replace("![Grid](data:image/png,DEMO)", UNAVAILABLE);
    assert_eq!(filter_media(&raw, |_| false), expected);
    assert!(matches!(&blocks(&review(&raw))[..], [Block::Text(t)] if t == &expected));
}

#[test]
fn withheld_upload_labels_keep_only_parsed_author_links() {
    let address = "https://private-user-images.githubusercontent.com/1/shot.PNG?jwt=DEMO";
    for (label, expected) in [
        (
            format!("See\n{address}\nhere"),
            "See\n[Image unavailable]\nhere",
        ),
        (format!("![Grid]({address})"), "[Image unavailable]"),
    ] {
        for target in [
            "(#preview)",
            "[preview]\n\n[preview]: #preview",
            "[preview]\n\n<!-- note -->[preview]: #preview",
        ] {
            let raw = format!("[Guide](#guide) and [{label}]{target}");
            let stored = filter_media(&raw, |url| url.contains("?jwt="));
            assert!(!stored.contains("DEMO"));
            // Removing a comment can expose a definition absent from the source tree.
            let targets = if target.contains("<!--") {
                vec!["#guide"]
            } else {
                vec!["#guide", "#preview"]
            };
            let preview = super::super::visible_markdown(&stored);
            let tree = markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
            assert_eq!(
                markup::Document::new(&tree)
                    .nodes
                    .into_iter()
                    .filter(|n| matches!(n, Node::Link(_) | Node::LinkReference(_)))
                    .count(),
                targets.len(),
                "{preview}"
            );
            assert_eq!(parsed_links(&stored), targets);
            let parts = blocks(&review(&stored));
            let [Block::Text(text)] = parts.as_slice() else {
                panic!()
            };
            let root = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
            assert_eq!(root.to_string(), format!("Guide and {expected}"));
        }
    }
}

fn filtered_previews(raw: &str, excerpt: &str) -> [String; 2] {
    let signed = |url: &str| url.contains("?jwt=");
    assert_eq!(filter_media_excerpt(raw, signed), excerpt);
    let stored = filter_media(raw, signed);
    assert!(!stored.contains("DEMO"));
    assert_eq!(filter_media(&stored, signed), stored);
    let parts = blocks(&review(&stored));
    let [Block::Text(text)] = parts.as_slice() else {
        panic!("expected prose only: {stored}")
    };
    [text.clone(), super::super::visible_markdown(&stored)]
}

fn preview_destinations(tree: &Node) -> Vec<&str> {
    let doc = markup::Document::new(tree);
    doc.nodes
        .into_iter()
        .filter_map(|node| match node {
            Node::Link(link) => Some(link.url.as_str()),
            Node::LinkReference(link) => {
                Some(doc.definitions[link.identifier.as_str()].url.as_str())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn withheld_references_keep_the_original_definition_when_comments_disappear() {
    let guide = "https://example.org/guide";
    let other = "[guide]: https://example.org/other";
    for (id, competing, title) in [
        (
            "guide",
            format!("<!-- comment -->{other}"),
            " \"Guide <!--version-->\"",
        ),
        ("guide", format!("<!-- comment -->{other}"), ""),
        ("guide<!--r-->", other.to_owned(), ""),
        (
            "guide",
            format!("<!-- comment -->{other}"),
            " \"Guide <!--[note]: old-->\"",
        ),
    ] {
        let image = "![Still](https://example.org/preview.png?jwt=X)";
        let raw = format!("[{image}][{id}]\n\n{competing}\n\n[{id}]: {guide}{title}");
        let stored = filter_media(&raw, |url| url.contains("?jwt="));
        assert_eq!(stored, raw.replace(image, UNAVAILABLE));
        assert_eq!(filter_media(&stored, |url| url.contains("?jwt=")), stored);
        let parts = blocks(&review(&stored));
        let [Block::Text(panel)] = parts.as_slice() else {
            panic!()
        };
        for text in [&stored, panel, &super::super::visible_markdown(&stored)] {
            let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
            assert_eq!(preview_destinations(&tree), [guide], "{text}");
            if text != &stored {
                assert_eq!(tree.to_string(), UNAVAILABLE);
            }
        }
    }
}

#[test]
fn withheld_references_survive_a_video_between_label_and_definition() {
    let guide = "https://example.org/guide";
    let raw = format!(
        "[![Still](https://example.org/preview.png?jwt=X)][guide]\n\n{VIDEO}\n\n[guide]: {guide} \"Guide <!--version-->\""
    );
    let stored = filter_media(&raw, |url| url.contains("?jwt="));
    let snapshot = review(&stored);
    let parts = blocks(&snapshot);
    let [Block::WithVideos(passages)] = parts.as_slice() else {
        panic!()
    };
    let [
        Passage::Text(label),
        Passage::Video { offset, source, .. },
        Passage::Text(tail),
    ] = passages.as_slice()
    else {
        panic!()
    };
    assert_eq!(*offset, stored.find(VIDEO).unwrap());
    assert_eq!(source.offset(), *offset);
    assert_eq!(source.number(), 1);
    assert_eq!(source.address(&snapshot), Some(VIDEO));
    let parse = |s| markdown::to_mdast(s, &markdown::ParseOptions::gfm()).unwrap();
    let tree = parse(label);
    assert_eq!(preview_destinations(&tree), [guide]);
    assert_eq!(tree.to_string(), UNAVAILABLE);
    assert!(preview_destinations(&parse(tail)).is_empty());
    assert_eq!(
        preview_destinations(&parse(&super::super::visible_markdown(&stored))),
        [guide, VIDEO]
    );
}

#[test]
fn withheld_references_never_expose_a_hidden_definition_or_choose_a_replacement() {
    let raw = "[![Still](data:image/png,DEMO)][guide]\n\nStart <!-- hidden\n\n[guide]: https://example.org/secret\n\n-->\n\n[guide]: https://example.org/other";
    let stored = filter_media(raw, |_| false);
    let parts = blocks(&review(&stored));
    let [Block::Text(panel)] = parts.as_slice() else {
        panic!()
    };
    for text in [panel, &super::super::visible_markdown(&stored)] {
        assert!(!text.contains("secret"));
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        assert!(preview_destinations(&tree).is_empty(), "{text}");
    }
}

#[test]
fn withheld_references_cannot_copy_a_comment_parsed_as_an_angle_destination() {
    let raw = "[![Still](data:image/png,DEMO)][guide]\n\n[guide]: <!--not-a-target-->";
    let stored = filter_media(raw, |_| false);
    let parts = blocks(&review(&stored));
    let [Block::Text(panel)] = parts.as_slice() else {
        panic!()
    };
    for text in [panel, &super::super::visible_markdown(&stored)] {
        assert!(!text.contains("not-a-target"), "{text}");
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        assert!(preview_destinations(&tree).is_empty());
    }
}

#[test]
fn withheld_reference_expansion_is_bounded_in_both_previews() {
    let raw = format!(
        "{}\n\n[g]: https://example.org/{} \"Guide <!--version-->\"",
        "[![Still](data:image/png,DEMO)][g] ".repeat(60),
        "a".repeat(3000)
    );
    let stored = filter_media(&raw, |_| false);
    assert!(stored.len() < raw.len());
    let parts = blocks(&review(&stored));
    let [Block::Text(panel)] = parts.as_slice() else {
        panic!()
    };
    for text in [panel, &super::super::visible_markdown(&stored)] {
        assert_eq!(text.as_str(), "Markdown preview unavailable");
    }
    let oversized = format!(
        "[[Image unavailable]][g]\n\n<!-- note -->[g]: #other\n\n[g]: https://example.org/{}",
        "a".repeat(MAX_MARKUP)
    );
    let parts = blocks(&review(&oversized));
    let [Block::Text(panel)] = parts.as_slice() else {
        panic!()
    };
    for text in [panel, &super::super::visible_markdown(&oversized)] {
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        assert!(preview_destinations(&tree).is_empty());
        assert_eq!(tree.to_string(), UNAVAILABLE);
    }
}

#[test]
fn withheld_autolinks_identify_signed_wrappers_before_substitution() {
    let image = "https://private-user-images.githubusercontent.com/1/thumb.png?jwt=X";
    let demo = "https://example.com/demo";
    let notes = "https://example.com/notes?jwt=term";
    for (source, label) in [
        (format!("Watch <{image}>"), format!("Watch {UNAVAILABLE}")),
        (
            format!("Watch {image} here"),
            format!("Watch {UNAVAILABLE} here"),
        ),
        (format!("Watch `{image}`"), format!("Watch {UNAVAILABLE}")),
        (
            "Watch\n<https://example.org/thumb.png?jwt=X>".into(),
            format!("Watch\n{UNAVAILABLE}"),
        ),
    ] {
        let signed = format!("{demo}?jwt=DEMO_WRAP");
        let raw = format!(
            "[{source}]({signed}) and [{source}][private]\n\n\
             [{source}]({demo}) and [{source}][public] and [Notes]({notes})\n\n\
             [private]: {signed}\n[public]: {demo}"
        );
        let excerpt = format!(
            "{label} {UNAVAILABLE} and {label} {UNAVAILABLE}\n\n\
             [{label}]({demo}) and [{label}][public] and [Notes]({notes})\n\n\n[public]: {demo}"
        );
        for preview in filtered_previews(&raw, &excerpt) {
            let tree = markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
            assert_eq!(
                preview_destinations(&tree),
                [demo, demo, notes],
                "{preview}"
            );
            assert!(!preview.contains("jwt=X"));
        }
    }
}

#[test]
fn withheld_caption_filenames_stay_literal_in_both_previews() {
    let guide = "https://example.com/guide";
    let image = "![Still](https://example.org/preview.png?jwt=X)";
    for name in [
        "_demo_.mp4",
        "__part__-2.MOV",
        "_été_.webm",
        "~clip~.mp4",
        "*take*.mov",
    ] {
        let url = format!("https://github.com/user-attachments/assets/{name}");
        for address in [format!("<{url}>"), url.clone(), url.replace(':', "&colon;")] {
            let label = format!("Caption\n{address}\n{UNAVAILABLE}");
            for (target, excerpt, tail, links) in [
                (guide, format!("[{label}]({guide})"), "", vec![guide]),
                (
                    "https://example.com/guide?jwt=DEMO",
                    format!("{label} {UNAVAILABLE}"),
                    " [Image unavailable]",
                    vec![],
                ),
            ] {
                let raw = format!("[Caption\n{address}\n{image}]({target})");
                for preview in filtered_previews(&raw, &excerpt) {
                    let tree =
                        markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
                    assert_eq!(
                        tree.to_string(),
                        format!("Caption\n{url}\n{UNAVAILABLE}{tail}")
                    );
                    assert_eq!(preview_destinations(&tree), links);
                }
            }
        }
    }
}

#[test]
fn withheld_wrapper_keeps_adjacent_prose_out_of_reference_definitions() {
    let shot = "https://private-user-images.githubusercontent.com/1/shot.PNG?jwt=DEMO";
    let image = "![Grid](https://private-user-images.githubusercontent.com/1/grid.png?jwt=DEMO)";
    let grid = format!("[{image}](#grid)");
    let guide = "https://example.org/guide";
    for (suffix, labels) in [
        (format!(": {guide}"), vec![UNAVAILABLE, guide, "Guide"]),
        ("(#other)".into(), vec![UNAVAILABLE, "Guide"]),
    ] {
        for paragraphs in [
            format!("{shot}\n\n{grid}{suffix}"),
            format!("{grid}{suffix}\n\n{shot}"),
        ] {
            let raw = format!("Screenshot:\n\n{paragraphs}\n\n[Guide]({guide})\n");
            let excerpt = raw.replace(shot, UNAVAILABLE).replace(image, UNAVAILABLE);
            for preview in filtered_previews(&raw, &excerpt) {
                let root = markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
                let doc = markup::Document::new(&root);
                assert!(doc.definitions.is_empty(), "{preview}");
                assert_eq!(root.to_string().matches(UNAVAILABLE).count(), 2);
                assert!(root.to_string().contains(&format!("{UNAVAILABLE}{suffix}")));
                // The bare guide URL after the colon was already an autolink.
                let links: Vec<_> = doc
                    .nodes
                    .into_iter()
                    .filter(|n| matches!(n, Node::Link(_) | Node::LinkReference(_)))
                    .map(Node::to_string)
                    .collect();
                assert_eq!(links, labels);
            }
        }
    }
    let pair = "Before\n\n![A](https://example.org/a)\n\nAfter\n\n![B](https://example.org/b)";
    let stored = filter_media(&format!("{pair}\n\n{grid}"), |url| url.contains("?jwt="));
    let pictures = images(&review(&stored));
    assert_eq!(pictures.len(), 2);
    assert!(!pictures[0].paired_before);
}

#[test]
fn withheld_wrapper_keeps_enclosed_video_lines_in_prose() {
    let video = "https://github.com/user-attachments/assets/demo.mp4";
    let shot = "https://private-user-images.githubusercontent.com/1/shot.PNG?jwt=DEMO";
    for label in [
        format!("{video}\n{shot}\ncaption"),
        format!("caption\n{shot}\n{video}"),
        format!("caption\n{video}\n{shot}\nend"),
    ] {
        let raw = format!("[{label}](#here)\n\n[Guide](https://example.org/guide)\n");
        for preview in filtered_previews(&raw, &raw.replace(shot, UNAVAILABLE)) {
            let root = markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
            assert_eq!(
                root.to_string(),
                format!("{}Guide", label.replace(shot, UNAVAILABLE))
            );
            assert_eq!(
                parsed_links(&preview),
                ["#here", "https://example.org/guide"]
            );
        }
        let stored = filter_media(&format!("{raw}\n{video}"), |url| url.contains("?jwt="));
        let parts = blocks(&review(&stored));
        let [Block::WithVideos(passages)] = parts.as_slice() else {
            panic!("expected the standalone video")
        };
        assert!(
            matches!(passages.as_slice(), [Passage::Text(_), Passage::Video { offset, .. }] if *offset == stored.rfind(video).unwrap())
        );
    }
}

#[test]
fn withheld_upload_labels_in_legacy_prose_preserve_other_links() {
    let raw = "[See\nhttps://demo:DEMO@github.com/user-attachments/assets/shot.png\nhere](#preview) and [Fix \\[Image unavailable\\]](#help)";
    assert_eq!(parsed_links(raw), ["#preview", "#help"]);
    let embedded = "[![Grid](data:image/png,DEMO)](#preview) and [Guide][Image unavailable]\n\n<!-- note -->[Image unavailable]: #help";
    let parts = blocks(&review(embedded));
    let [Block::Text(text)] = parts.as_slice() else {
        panic!()
    };
    let root = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
    assert_eq!(root.to_string(), "[Image unavailable] and Guide");
}

#[test]
fn withheld_upload_labels_in_deep_wrappers_keep_unrelated_prose() {
    let raw = format!(
        "[Guide](#guide)\n\n{}![Grid](data:image/png,DEMO){}\n\nEnd.",
        "[".repeat(12),
        "](#wrapper)".repeat(12)
    );
    let stored = filter_media(&raw, |_| false);
    assert!(stored.ends_with("End."));
    assert_eq!(parsed_links(&stored), ["#guide", "#wrapper"]);
    let removed = raw.replacen("#wrapper", "data:image/png,DEMO", 1);
    let stored = filter_media(&removed, |_| false);
    assert!(stored.ends_with("End."));
    assert!(!stored.contains("DEMO"));
    assert_eq!(parsed_links(&stored), ["#guide"]);
}

#[test]
fn withheld_upload_labels_do_not_activate_an_outer_link_when_unwrapped() {
    for (raw, targets, expected) in [
        (
            "A [[![Grid](data:image/png,DEMO)](#first)](#second) and [Guide](#guide).",
            vec!["#first", "#guide"],
            "A [[Image unavailable]](#second) and Guide.",
        ),
        (
            "A ![Grid](data:image/png,DEMO) and [Guide][Image unavailable].\n\n[Image unavailable]: #guide",
            vec!["#guide"],
            "A [Image unavailable] and Guide.",
        ),
    ] {
        let stored = filter_media(raw, |_| false);
        assert_eq!(parsed_links(&stored), targets);
        let parts = blocks(&review(&stored));
        let [Block::Text(text)] = parts.as_slice() else {
            panic!()
        };
        let tree = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
        assert_eq!(tree.to_string(), expected);
    }
}

#[test]
fn withheld_upload_labels_do_not_capture_adjacent_links_or_the_withheld_label() {
    let raw = "[Note]<!-- a -->![Grid](data:image/png,DEMO)<!-- b -->[Guide](#guide).\n\n[Image unavailable](data:image/png,DEMO) (example).\n\n<!-- note -->[Image unavailable]: #other";
    let stored = filter_media(raw, |_| false);
    assert!(!stored.contains("DEMO"));
    assert_eq!(parsed_links(&stored), ["#guide"]);
    let parts = blocks(&review(&stored));
    let [Block::Text(text)] = parts.as_slice() else {
        panic!()
    };
    let root = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
    assert_eq!(
        root.to_string(),
        "[Note] [Image unavailable] Guide.Image unavailable [Image unavailable] (example)."
    );
}

#[test]
fn withheld_upload_labels_count_competing_images_but_not_videos_in_evidence() {
    let pair = "Before\n\n![A](https://example.org/a)\n\nAfter\n\n![B](https://example.org/b)";
    for (name, paired) in [
        ("shot.png", false),
        ("clip.mp4", true),
        ("opaque", true),
        ("export.png-", true),
        ("export.jpg_", true),
    ] {
        let body =
            format!("{pair}\n\nhttps://user-images.githubusercontent.com/42/{name}?sig=DEMO!");
        let stored = filter_media(&body, |url| url.contains("?sig="));
        let pictures = images(&review(&stored));
        assert_eq!(pictures.len(), 2);
        assert_eq!(pictures[0].paired_before, paired, "{name}");
    }
}

#[test]
fn withheld_upload_labels_keep_credentialed_opaque_names_out_of_image_pairs() {
    let pair = "Before\n\n![A](https://example.org/a)\n\nAfter\n\n![B](https://example.org/b)";
    for path in [
        "github.com/user-attachments/assets/export.png-",
        "user-images.githubusercontent.com/42/export.jpg_",
        "private-user-images.githubusercontent.com/42/export.JpG_!",
    ] {
        let raw = format!("https://demo:DEMO@{path}");
        let stored = filter_media(&raw, |_| false);
        for body in [&raw, &stored] {
            assert!(
                matches!(&blocks(&review(body))[..], [Block::Text(t)] if t == "Video unavailable")
            );
            let pictures = images(&review(&format!("{pair}\n\n{body}")));
            assert_eq!(pictures.len(), 2);
            assert!(pictures[0].paired_before, "{path}");
        }
    }
}

#[test]
fn upload_filter_preserves_author_markup_and_unrelated_tokens() {
    for (i, raw) in [
        format!("Read&nbsp;{VIDEO} now."),
        format!("{VIDEO}?name=a&nbsp;b is an example."),
        format!("[watch]({VIDEO}?name=a&#32;b)"),
        format!("`{VIDEO}?name=a&nbsp;b`"),
        format!("{VIDEO}&nbsp;is&nbsp;an&nbsp;example"),
        format!("<{VIDEO}?raw=1>"),
        format!("[watch]({VIDEO}?raw=1)"),
        format!("[watch\n{VIDEO}<\nhere](https://example.org/)"),
        format!("{VIDEO}<br>"),
        format!("{VIDEO}<span>example</span>"),
        format!("{VIDEO}<a href='guide'>example</a>"),
        format!("<details>\n\n{VIDEO}<\n\n</details>"),
        format!("<pre>\n&nbsp;{VIDEO}\n</pre>"),
        format!("`{VIDEO}<`"),
        format!("```\n{VIDEO}<\n```"),
        format!("{VIDEO}.txt"),
        "https://user-images.githubusercontent.com/42/photo.png?raw=1<".into(),
        "https://github.com/user-attachments/assets/opaque&nbsp;".into(),
        "https://github.com/owner/repo/clip.mp4<".into(),
        "https://demo_name:example@user-images.githubusercontent.com.example/42/file.mp4<".into(),
        "https://example.org/?redirect=https://github.com/user-attachments/assets/clip.mp4<".into(),
    ]
    .iter()
    .enumerate()
    {
        assert!(filter_media(raw, |_| false) == *raw, "storage case {i}");
        assert!(
            filter_media_excerpt(raw, |_| false) == *raw,
            "excerpt case {i}"
        );
        assert!(
            matches!(&blocks(&review(raw))[..], [Block::Text(t)] if t == raw),
            "projection case {i}"
        );
    }
    let refs = format!("[watch][clip]\n\n[clip]: {VIDEO}?raw=1");
    assert_eq!(filter_media(&refs, |_| false), refs);
    assert_eq!(parsed_links(&refs), [format!("{VIDEO}?raw=1")]);
}

#[test]
fn video_admission_respects_original_html_code_and_prose() {
    let clip = format!("{VIDEO}?raw=1");
    for example in [
        format!("<pre>\n{clip}\n</pre>"),
        format!("<details>\n\n{clip}\n\n</details>"),
        format!("<a href='guide'>\n{clip}\n</a>"),
        format!("```md\n{clip}\n```"),
        format!("    {clip}"),
        format!("`example\n{clip}\nend`"),
        format!("See\u{a0}{clip}\u{a0}here."),
        format!("[demo]({clip})"),
        format!("[demo\n{clip}\nlabel](https://example.org/guide)"),
        format!(
            "```text\n{}\n```",
            clip.replace("https://", "https://example_name:test@")
        ),
    ] {
        let raw = format!("Intro\n\n{example}\n\n{VIDEO}\n\nFinal.");
        assert_eq!(filter_media(&raw, |_| false), raw);
        assert_eq!(filter_media_excerpt(&raw, |_| false), raw);
        let parts = blocks(&review(&raw));
        assert!(
            matches!(&parts[..], [Block::WithVideos(p)] if matches!(&p[..], [Passage::Text(a), Passage::Video { .. }, Passage::Text(b)] if a.contains(&example) && b.contains("Final.")))
        );
    }
}

#[test]
fn video_continuations_cannot_become_definitions_fences_or_new_resources() {
    for start in [
        "[Ticket]: https://example.org/issue/55",
        "    ```not a fence",
        "\t~~~",
        "    # Not a title",
        "2. Not a list",
    ] {
        let raw = format!(
            "Before [guide][n]\n{VIDEO}\n{start}\nRead [Ticket] and ![Slide][Ticket] with [guide][n].\n\nFinal **notes**.\n\n[n]: https://example.org/guide"
        );
        let parts = blocks(&review(&raw));
        let [Block::WithVideos(p)] = &parts[..] else {
            panic!()
        };
        let [Passage::Text(a), Passage::Video { .. }, Passage::Text(b)] = &p[..] else {
            panic!()
        };
        assert!(a.contains("[guide](https://example.org/guide)"));
        let root = markdown::to_mdast(b, &markdown::ParseOptions::gfm()).unwrap();
        assert!(
            matches!(root.children().unwrap().first(), Some(Node::Paragraph(_))),
            "{start}"
        );
        assert!(root.to_string().contains(start.trim()), "{start}");
        assert!(
            root.to_string()
                .contains("Read [Ticket] and ![Slide][Ticket]")
        );
        assert!(b.contains("[guide](https://example.org/guide)"));
        assert!(b.contains("Final **notes**."));
        assert!(
            !markup::Document::new(&root)
                .nodes
                .iter()
                .any(|n| matches!(n, Node::Code(_) | Node::Image(_) | Node::ImageReference(_)))
        );
    }
}

#[test]
fn video_in_mixed_prose_preserves_literal_inline_and_block_code() {
    let raw = format!(
        "Read **this**.\n{VIDEO}\n    ```inline ![still](x)``` and [notes](guide).\n\n```md\n![example](y)\n{VIDEO}?raw=1\n```\n\nLast."
    );
    assert!(filter_media(&raw, |_| false) == raw);
    let parts = blocks(&review(&raw));
    let [Block::WithVideos(p)] = &parts[..] else {
        panic!()
    };
    let [Passage::Text(_), Passage::Video { .. }, Passage::Text(b)] = &p[..] else {
        panic!()
    };
    let tree = markdown::to_mdast(b, &markdown::ParseOptions::gfm()).unwrap();
    let doc = markup::Document::new(&tree);
    assert!(
        doc.nodes
            .iter()
            .any(|n| matches!(n, Node::InlineCode(c) if c.value == "inline ![still](x)"))
    );
    assert!(
        doc.nodes.iter().any(
            |n| matches!(n, Node::Code(c) if c.value == format!("![example](y)\n{VIDEO}?raw=1"))
        )
    );
    assert!(
        doc.nodes
            .iter()
            .any(|n| matches!(n, Node::Link(l) if l.url == "guide"))
    );
    assert!(tree.to_string().ends_with("Last."));
}

#[test]
fn video_budget_spans_image_slots_without_spending_image_indices() {
    let line = "https://github.com/user-attachments/assets/a.mp4\nA **note**.\n\n";
    let raw = format!("{}\n", line.repeat(1000));
    assert_eq!(raw.len(), 62_001);
    let parts = blocks(&review(&raw));
    let [Block::WithVideos(p)] = &parts[..] else {
        panic!()
    };
    assert_eq!(p.len(), 64);
    let Some(Passage::Text(tail)) = p.last() else {
        panic!()
    };
    assert_eq!(tail.matches("Video unavailable").count(), 968);
    assert_eq!(tail.matches("A **note**.").count(), 969);
    assert!(!tail.contains("https://"));
    let mixed = format!("{}![demo](https://example.org/a)\n\n", line.repeat(2)).repeat(32);
    let parts = blocks(&review(&mixed));
    assert_eq!(parts.len(), 64);
    for (i, pair) in parts.as_chunks::<2>().0.iter().enumerate() {
        assert!(matches!(pair[1], Block::Image(_)));
        if i < 16 {
            assert!(matches!(&pair[0], Block::WithVideos(p) if p.len() == 4));
        } else {
            assert!(
                matches!(&pair[0], Block::Text(t) if t.matches("Video unavailable").count() == 2)
            );
        }
    }
}

#[test]
fn splitting_a_video_preserves_paragraph_continuations_and_real_code() {
    for indent in ["    ", "\t", "      "] {
        let raw = format!(
            "Title\r\n{VIDEO}  \r\n{indent}See [notes][n] for **details**.\n\n    literal\n\n[n]: https://example.org/notes"
        );
        let parts = blocks(&review(&raw));
        let [Block::WithVideos(passages)] = parts.as_slice() else {
            panic!()
        };
        let [
            Passage::Text(_),
            Passage::Video { .. },
            Passage::Text(after),
        ] = passages.as_slice()
        else {
            panic!()
        };
        let root = markdown::to_mdast(after, &markdown::ParseOptions::gfm()).unwrap();
        let doc = markup::Document::new(&root);
        assert!(
            doc.nodes
                .iter()
                .any(|n| matches!(n, Node::Link(l) if l.url == "https://example.org/notes"))
        );
        assert!(doc.nodes.iter().any(|n| matches!(n, Node::Strong(_))));
        assert!(
            doc.nodes
                .iter()
                .any(|n| matches!(n, Node::Code(c) if c.value == "literal"))
        );
    }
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
fn only_adjacent_matching_source_labels_pair() {
    let a = "![screen](https://example.org/same)";
    let b = "![Before](https://example.org/same)";
    let c = "![After](https://example.org/same)";
    for raw in [
        format!("# Demo\n\n## Before\n\n{a}\n\n## After\n\n{a}"),
        format!("**Before:**\n\n{a}\n\n**After:**\n\n{a}"),
        format!("**Before**:\n\n{a}\n\n**After**:\n\n{a}"),
        format!("before:\n\n{a}\n\nafter:\n\n{a}"),
        format!("{b}\n\n{c}"),
    ] {
        let pictures = images(&review(&raw));
        assert_eq!(pictures.len(), 2);
        assert!(pictures[0].paired_before, "{raw}");
        assert!(!pictures[1].paired_before);
    }
    for raw in [
        format!("## Before\n\n{a}"),
        format!("## Before\n\n{a}\n\n### After\n\n{a}"),
        format!("## Before\n\n{a}\n\n# Elsewhere\n\n## After\n\n{a}"),
        format!("## Before\n\n{a}\n\n{a}\n\n## After\n\n{a}"),
        format!("## Before\n\n{a}\n\n## After\n\n{a}\n\n{a}"),
        format!("## Before\n\n{c}\n\n## After\n\n{a}"),
        format!("## Before\n\n{a}\n\n## Before\n\n{a}\n\n## After\n\n{a}"),
        format!("## Before\n\n{a}\n\n## After\n\n{a}\n\n## After\n\n{a}"),
        format!("{b}\n\n{b}\n\n{c}"),
        format!("{b}\n\n{c}\n\n{c}"),
        format!("{b}\n\n<!-- break -->\n\n{c}"),
        format!("{a}\n\n{c}"),
        format!("{a}\n\n{a}"),
        "![x](https://example.org/before.png)\n\n![y](https://example.org/after.png)".into(),
    ] {
        assert!(
            !images(&review(&raw)).iter().any(|p| p.paired_before),
            "{raw}"
        );
    }
}

#[test]
fn captions_survive_missing_or_ambiguous_partners() {
    let image = "![](https://example.org/a)";
    for (raw, expected) in [
        (format!("## Before\n\n{image}"), Some("Before")),
        (format!("**After:**\n\n{image}"), Some("After")),
        (format!("## Before\n\n{image}\n\n{image}"), Some("Before")),
        (format!("## Before\n\n<!-- gap -->\n\n{image}"), None),
        (format!("**After:**:\n\n{image}"), None),
        ("![after:](https://example.org/a)".into(), Some("After")),
    ] {
        let pictures = images(&review(&raw));
        assert_eq!(pictures[0].caption, expected);
        assert!(!pictures[0].paired_before);
    }
}

#[test]
fn competing_captions_across_styles_and_double_colons_never_pair() {
    let image = "![Screen](https://example.org/a)";
    let before = "![Before](https://example.org/a)";
    let after = "![After](https://example.org/b)";
    for raw in [
        format!("{before}\n\n{after}\n\n**After**\n\n{image}"),
        format!("## Before\n\n{image}\n\n{before}\n\n{after}"),
        format!("{before}\n\n**Before**\n\n{image}\n\n**After**\n\n{image}"),
        format!("**Before:**:\n\n{image}\n\n**After:**:\n\n{image}"),
        format!("## Before\n\n{image}\n\n## After\n\n{image}\n\nAfter:\n\n{image}"),
    ] {
        assert!(
            !images(&review(&raw)).iter().any(|p| p.paired_before),
            "{raw}"
        );
    }
}

#[test]
fn ambiguity_uses_root_nodes_on_both_sides_of_the_image_limit() {
    let image = "![Screen](https://example.org/a)";
    let before = "![Before](https://example.org/a)";
    let after = "![After](https://example.org/b)";
    for count in [MAX_IMAGES - 2, 0] {
        let prefix = format!("{image}\n\n").repeat(count);
        let heading = format!("## Before\n\n{image}\n\n## After\n\n{image}");
        let alts = format!("{before}\n\n{after}");
        for (pair, tail, expected) in [
            (&heading, format!("\n\n{image}"), false),
            (
                &heading,
                format!("\n\nNotes.\n\n<!-- gap -->\n\n{image}"),
                false,
            ),
            (&heading, "\n\n![Other](relative.png)".into(), false),
            (&heading, format!("\n\n## Elsewhere\n\n{image}"), true),
            (&heading, format!("\n\n```\n{image}\n```"), true),
            (&alts, format!("\n\n{after}"), false),
            (&alts, format!("\n\nAfter:\n\n{image}"), false),
            (&alts, format!("\n\n## Elsewhere\n\n{after}"), true),
        ] {
            let raw = format!("{prefix}{pair}{tail}");
            let pictures = images(&review(&raw));
            assert!(pictures.len() <= MAX_IMAGES);
            assert_eq!(
                pictures[count].paired_before, expected,
                "{count}: {pair}{tail}"
            );
        }
    }
    let prefix = format!("{image}\n\n").repeat(MAX_IMAGES - 1);
    let pictures = images(&review(&format!("{prefix}{before}\n\n{after}")));
    assert_eq!(pictures.len(), MAX_IMAGES);
    assert!(!pictures.last().unwrap().paired_before);
}

#[test]
fn competing_captions_in_containers_count_like_root_captions_even_at_the_limit() {
    let image = "![Screen](https://example.org/c)";
    let pair = "![Before](https://example.org/a)\n\n![After](https://example.org/b)";
    for count in [0, MAX_IMAGES - 2] {
        let prefix = format!("{image}\n\n").repeat(count);
        for side in ["Before", "After"] {
            for (extra, admitted) in [
                (format!("**{side}**\n\n{image}"), 1),
                (format!("- **{side}**\n\n  {image}"), 0),
                (format!("> {side}:\n>\n> {image}"), 0),
                (format!("> - ## {side}\n>\n>   {image}"), 0),
                (format!("| **{side}** |\n| --- |\n| {image} |"), 0),
            ] {
                let body = if side == "Before" {
                    format!("{extra}\n\n{pair}")
                } else {
                    format!("{pair}\n\n{extra}")
                };
                let pictures = images(&review(&format!("{prefix}{body}")));
                assert_eq!(pictures.len(), (count + 2 + admitted).min(MAX_IMAGES));
                assert!(!pictures.iter().any(|p| p.paired_before), "{count}: {body}");
            }
        }
        for extra in ["- After lunch", "> `After`", "## Notes\n\n- **After**"] {
            let pictures = images(&review(&format!("{prefix}{pair}\n\n{extra}")));
            assert!(pictures[count].paired_before, "{extra}");
        }
    }
}

#[test]
fn descendants_and_suppressed_images_compete_without_joining_the_projection() {
    let image = "![Screen](https://example.org/a)";
    let before = "![Before](https://example.org/b)";
    let after = "![After](https://example.org/c)";
    let heading = format!("## Before\n\n{image}\n\n## After\n\n{image}");
    let alts = format!("{before}\n\n{after}");
    for count in [0, MAX_IMAGES - 2] {
        let prefix = format!("{image}\n\n").repeat(count);
        for body in [
            format!("{heading}\n\n[{after}](https://example.org)"),
            format!("{heading}\n\n- {image}"),
            format!("{heading}\n\n> **{image}**"),
            format!("{heading}\n\n| Notes |\n| --- |\n| {image} |"),
            format!("{heading}\n\n![Screen](https://example.org/a.svg)"),
            format!("{heading}\n\n<IMG src='relative.png'>"),
            format!("{heading}\n\n{UNAVAILABLE}"),
            format!("{alts}\n\n- {image}\n- {after}"),
            format!("{alts}\n\n![After][ref]\n\n[ref]: relative.png"),
            format!("{image} [{before}](https://example.org)\n\n{alts}"),
        ] {
            let pictures = images(&review(&format!("{prefix}{body}")));
            assert_eq!(pictures.len(), count + 2, "{body}");
            assert!(!pictures[count].paired_before, "{body}");
        }
        for tail in [
            format!("## More\n\n- {after}"),
            format!("`{after}`"),
            format!("<!-- {after} -->"),
        ] {
            let pictures = images(&review(&format!("{prefix}{heading}\n\n{tail}")));
            assert!(pictures[count].paired_before, "{tail}");
        }
    }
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

fn parsed_links(raw: &str) -> Vec<String> {
    let mut links = Vec::new();
    for block in blocks(&review(raw)) {
        let Block::Text(text) = block else { continue };
        let tree = markdown::to_mdast(&text, &markdown::ParseOptions::gfm()).unwrap();
        let mut stack = vec![&tree];
        while let Some(node) = stack.pop() {
            match node {
                Node::Link(link) => links.push(link.url.clone()),
                Node::LinkReference(_) => panic!("unresolved fallback: {text}"),
                Node::Image(_) | Node::ImageReference(_) => panic!("image resource: {text}"),
                Node::Html(h) => assert!(!h.value.to_ascii_lowercase().contains("<img"), "{text}"),
                _ => (),
            }
            if let Some(children) = node.children() {
                stack.extend(children.iter().rev());
            }
        }
    }
    links
}

#[test]
fn resolve_references_before_splitting_and_parse_the_actual_links() {
    let raw = "[**Guide**][docs]\n\n| Name |\n| --- |\n| ![Grid][grid] |\n\n![a](https://example.org/a.png)\n\n[docs]: https://example.org/help\n[grid]: https://example.org/grid.png";
    assert_eq!(images(&review(raw)).len(), 1);
    assert_eq!(
        parsed_links(raw),
        ["https://example.org/help", "https://example.org/grid.png"]
    );
    let raw = "[Grid]: https://example.org/grid.png 'One'\n[Grid]: https://example.org/wrong\n\n![a](https://example.org/a.png)\n\nInline ![Grid][] or ![Grid], [Grid][] and [Grid].";
    assert_eq!(parsed_links(raw), ["https://example.org/grid.png"; 4]);
}

#[test]
fn table_html_queries_and_fallback_labels_cannot_create_resources() {
    let raw = "| Name |\n| --- |\n| <img alt='Grid' src='https://example.org/grid.png?size=2&amp;raw=true'> |\n\nInline <IMG alt='a > b' SRC = 'https://example.org/other.png'> and ![alt](https://example.org/a(b).png \"Title\").";
    assert_eq!(
        parsed_links(raw),
        [
            "https://example.org/grid.png?size=2&raw=true",
            "https://example.org/other.png",
            "https://example.org/a(b).png"
        ]
    );
    let raw = "Inline ![Grid][g] and <img src='data:image/png;base64,DEMO'>.\n\n[g]: data:image/png;base64,DEMO";
    assert!(parsed_links(raw).is_empty());
    let parts = blocks(&review(raw));
    let [Block::Text(t)] = parts.as_slice() else {
        panic!()
    };
    assert_eq!(
        t.trim(),
        "Inline [Image unavailable] and [Image unavailable]."
    );
    assert_eq!(
        parsed_links("`metadata:,value` [notes](data:text/plain,hello)"),
        ["data:text/plain,hello"]
    );
    let joined = "<i<!-- -->mg src='https://example.org/a'>\n\n!<!-- -->[x](https://example.org/a)\n\n`![code](demo)`";
    // GFM recognizes the first URL (including the trailing quote and angle)
    // as a bare link in the original prose, not as an HTML attribute.
    assert_eq!(
        parsed_links(joined),
        ["https://example.org/a'>", "https://example.org/a"]
    );
    assert!(images(&review(joined)).is_empty());
    assert_eq!(
        parsed_links("[![alt](https://example.org/image)](https://example.org/guide)"),
        ["https://example.org/guide"]
    );
}

#[test]
fn hidden_definitions_and_alt_comments_stay_hidden() {
    let raw = "Start <!-- hidden\n\n[docs]: https://example.org/secret\n\n-->\n\n[Guide][docs] ![Grid][docs] and ![a <!-- secret -->b](https://example.org/a)";
    assert_eq!(parsed_links(raw), ["https://example.org/a"]);
    let parts = blocks(&review(raw));
    let [Block::Text(text)] = parts.as_slice() else {
        panic!()
    };
    assert!(!text.contains("secret"));
}

#[test]
fn unavailable_occurrences_are_inert_after_ingest_and_projection() {
    let raw = "First ![Poster](https://example.org/author's.png?sig=demo \"title\") and <img src='data:image/png;base64,DEMO'> and ![Grid].\n\n[Grid]: data:image/svg+xml,(x)DEMO\n\n[Image unavailable]: https://example.org/not-an-image";
    let stored = filter_media(raw, |url| url.ends_with("?sig=demo"));
    assert!(parsed_links(&stored).is_empty());
    assert!(images(&review(&stored)).is_empty());
    let parts = blocks(&review(&stored));
    let [Block::Text(text)] = parts.as_slice() else {
        panic!()
    };
    let root = markdown::to_mdast(text, &markdown::ParseOptions::gfm()).unwrap();
    assert_eq!(
        root.to_string().trim(),
        "First [Image unavailable] and [Image unavailable] and [Image unavailable]."
    );
}

#[test]
fn hidden_comments_do_not_join_placeholders_to_links_in_either_preview() {
    for (raw, expected, expected_links) in [
        (
            "![Grid](data:image/png,DEMO)<!-- draft -->(now).",
            "[Image unavailable] (now).",
            vec![],
        ),
        (
            "Wait!<!-- a -->![Grid](data:image/png,DEMO)<!-- b --><!-- c -->(now).",
            "Wait! [Image unavailable] (now).",
            vec![],
        ),
        (
            "[Note]<!-- a -->![Grid](data:image/png,DEMO)<!-- b -->[info](guide).",
            "[Note] [Image unavailable] [info](guide).",
            vec!["guide"],
        ),
    ] {
        let stored = filter_media(raw, |_| false);
        let parts = blocks(&review(&stored));
        let [Block::Text(text)] = parts.as_slice() else {
            panic!()
        };
        for preview in [super::super::visible_markdown(&stored), text.clone()] {
            let tree = markdown::to_mdast(&preview, &markdown::ParseOptions::gfm()).unwrap();
            let links: Vec<_> = markup::Document::new(&tree)
                .nodes
                .into_iter()
                .filter_map(|node| match node {
                    Node::Link(l) => Some(l.url.as_str()),
                    Node::LinkReference(_) | Node::Image(_) | Node::ImageReference(_) => {
                        panic!("unexpected resource")
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(links, expected_links);
            assert_eq!(preview, expected);
            assert_eq!(tree.to_string(), expected.replace("[info](guide)", "info"));
        }
    }
}

#[test]
fn nested_images_never_grant_a_read_or_hide_sensitive_destinations() {
    let stable = "![Toolbar ![Grid](a.png)](https://example.org/grid.png)";
    assert_eq!(filter_media(stable, |_| false), stable);
    assert!(images(&review(stable)).is_empty());
    assert_eq!(parsed_links(stable), ["https://example.org/grid.png"]);
    let nested = "![A ![B ![C](data:image/png,DEMO)](b) ![D](https://example.org/d?sig=demo)](https://example.org/a)";
    let safe = filter_media(nested, |u| u.ends_with("?sig=demo"));
    assert_eq!(
        safe,
        "![A ![B [Image unavailable]](b) [Image unavailable]](https://example.org/a)"
    );
    assert!(images(&review(&safe)).is_empty());
    let reference = "![![Preview][grid]](a.png)\n\n[grid]: https://example.org/full?sig=demo";
    assert_eq!(
        filter_media(reference, |u| u.ends_with("?sig=demo")),
        "![[Image unavailable]](a.png)\n\n"
    );
    let example = "![Toolbar `![example](data:image/png,example)`](https://example.org/a)";
    assert_eq!(filter_media(example, |_| false), example);
}

#[test]
fn hidden_image_examples_also_withhold_nested_data() {
    let raw = "<!-- ![A ![B](data:image/png,DEMO)](a) -->";
    assert_eq!(
        filter_media(raw, |_| false),
        "<!-- ![A [Image unavailable]](a) -->"
    );
}

#[test]
fn repeated_incomplete_attributes_do_not_rescan_the_body() {
    use std::time::{Duration, Instant};

    let body = "<a/x=".repeat(13_107);
    let start = Instant::now();
    assert_eq!(super::super::visible_markdown(&body), body);
    let preview = start.elapsed();

    let start = Instant::now();
    assert!(html::tags(&body, 0, &[]).is_empty());
    let tags = start.elapsed();

    let start = Instant::now();
    assert!(html::containers(&body, &[], &[]).is_empty());
    let containers = start.elapsed();

    // Allow slow debug builds plenty of room without allowing a full
    // suffix scan at each of the 13,107 openers.
    assert!(
        preview.max(tags).max(containers) < Duration::from_secs(2),
        "preview: {preview:?}, tags: {tags:?}, containers: {containers:?}"
    );
}

#[test]
fn malformed_attributes_leave_adjacent_markup_intact() {
    let raw =
        "<a/x=é<!-- hidden --><a href=notes title='<!--'>Read</a><img src=data:image/png,DEMO>";
    assert_eq!(
        super::super::visible_markdown(raw),
        "<a/x=é<a href=notes title='<!--'>Read</a>[image]"
    );
    assert_eq!(
        filter_media(raw, |_| false),
        "<a/x=é<!-- hidden --><a href=notes title='<!--'>Read</a>[Image unavailable]"
    );
    let containers = html::containers(raw, &[], &[]);
    assert_eq!(containers.len(), 1);
    assert_eq!(
        &raw[containers[0].clone()],
        "<a href=notes title='<!--'>Read</a>"
    );
}

#[test]
fn deep_image_and_html_nesting_stays_text_only() {
    let raw = format!(
        "{}![Grid](data:image/png,DEMO){}",
        "![outer ".repeat(256),
        "](https://example.org/grid.png)".repeat(256)
    );
    let stored = filter_media(&raw, |_| false);
    assert!(!stored.contains("DEMO"));
    assert!(images(&review(&stored)).is_empty());
    let signed = raw.replace("data:image/png,DEMO", "https://example.org/a?sig=DEMO");
    assert!(!filter_media(&signed, |u| u.contains("?sig=")).contains("DEMO"));
    let stable = raw.replace("data:image/png,DEMO", "preview.png?size=2");
    assert!(filter_media(&stable, |_| false) == stable);
    let wrapped = format!(
        "{}\n\n![Grid](https://example.org/a)\n\n{}",
        "<aside>".repeat(4096),
        "</aside>".repeat(4096)
    );
    assert!(images(&review(&wrapped)).is_empty());
}

#[test]
fn punctuation_stays_prose_through_both_description_projections() {
    let hidden = filter_media(
        "Wait!<!-- hidden -->![grid](data:image/png,DEMO)(later)",
        |_| false,
    );
    assert_eq!(
        super::super::visible_markdown(&hidden),
        "Wait! [Image unavailable] (later)"
    );
    assert!(parsed_links(&hidden).is_empty());
    for (raw, expected) in [
        (
            "Wait!![x](data:image/png,DEMO)(later).",
            "Wait! [Image unavailable] (later).",
        ),
        (
            "Wait!<img src='data:image/png,DEMO'>[later].",
            "Wait! [Image unavailable] [later].",
        ),
        (
            "[Note]![x](data:image/png,DEMO).",
            "[Note] [Image unavailable].",
        ),
    ] {
        let stored = filter_media(raw, |_| false);
        assert_eq!(stored, expected);
        assert_eq!(super::super::visible_markdown(&stored), expected);
        assert!(matches!(&blocks(&review(&stored))[..], [Block::Text(t)] if t == expected));
        assert!(parsed_links(&stored).is_empty());
    }
}

#[test]
fn mixed_markup_never_grants_reads_or_unhides_comments() {
    for raw in [
        "<picture><source srcset='data:image/png,DEMO'><img width='2' height='3' src='https://example.org/thumb'></picture>",
        "<picture>\n\n<source srcset='data:image/png,DEMO'>\n\n<img width='2' height='3' src='https://example.org/thumb'>\n\n</picture>",
        "<a href='data:image/png,DEMO'>\n\n![thumb](https://example.org/thumb)\n\n</a>",
        "<p align='center'>\n\n![thumb](https://example.org/thumb)\n\n</p>",
        "<a href='data:image/png,DEMO'><img width='2' height='3' src='https://example.org/thumb'></a>",
        "[![grid](https://example.org/thumb)](data:image/png,DEMO)",
        "<p>![grid](https://example.org/thumb)</p>",
        "<img alt='<!--' src='https://example.org/thumb'>\n\n<!-- hidden\n\n![grid](https://example.org/thumb)",
    ] {
        let stored = filter_media(raw, |_| false);
        assert!(!stored.contains("DEMO"));
        assert!(images(&review(&stored)).is_empty());
        assert!(!super::super::visible_markdown(&stored).contains("hidden"));
        parsed_links(&stored);
    }
}

#[test]
fn old_embedded_link_destinations_do_not_erase_labels_in_projected_text() {
    for raw in [
        "See [**Guide**](data:image/png,DEMO).",
        "See [**Guide**][full].\n\n[full]: data:image/png,DEMO",
    ] {
        let parts = blocks(&review(raw));
        let [Block::Text(text)] = parts.as_slice() else {
            panic!()
        };
        assert!(text.contains("**Guide**"));
        assert!(!text.contains("DEMO"));
        assert!(parsed_links(raw).is_empty());
    }
}

#[test]
fn repeated_references_cannot_expand_beyond_the_projection_budget() {
    let raw = format!(
        "{}\n\n[g]: https://example.org/{}",
        "![g] ".repeat(1000),
        "a".repeat(3000)
    );
    let parts = blocks(&review(&raw));
    assert!(matches!(parts.as_slice(), [Block::Text(s)] if s == "Markdown preview unavailable"));
}

#[test]
fn bounded_body_markup_and_occurrences() {
    let many = "![a](https://example.org/a)\n\n".repeat(MAX_IMAGES + 1);
    assert_eq!(images(&review(&many)).len(), MAX_IMAGES);
    let mixed = format!("![a](https://example.org/a)\n\nSee notes.\n\n{VIDEO}\n\nMore notes.\n\n")
        .repeat(MAX_IMAGES);
    let parts = blocks(&review(&mixed));
    assert_eq!(parts.len(), 2 * MAX_IMAGES);
    for pair in parts.as_chunks::<2>().0 {
        assert!(matches!(pair, [Block::Image(_), Block::WithVideos(_)]));
    }
    assert!(images(&review(&(many + &"x".repeat(MAX_BODY)))).is_empty());
    assert!(
        images(&review(&format!(
            "![a](https://example.org/{})",
            "x".repeat(MAX_MARKUP)
        )))
        .is_empty()
    );
}

#[test]
fn artifact_image_provenance_binds_weakly_to_snapshot_and_revision_body() {
    let snap = review("Description text without images");
    let other_snap = review("Description text without images");
    let md = "![Walkthrough](https://github.com/user-attachments/assets/2b73adb5-237f-4bbe-86a2-92e0720cc09a)";
    let body: Arc<str> = Arc::from(md);
    let duplicate_body: Arc<str> = Arc::from(md);

    let parsed = blocks_for_artifact(&snap, &body);
    let picture = parsed
        .into_iter()
        .find_map(|b| match b {
            Block::Image(p) => Some(p),
            _ => None,
        })
        .expect("artifact picture extracted");

    // Weak provenance does not retain the artifact body or snapshot.
    assert_eq!(Arc::strong_count(&body), 1);
    assert_eq!(Arc::strong_count(&snap), 1);

    // Resolves only for the exact (snapshot, body) pair.
    assert_eq!(
        picture.source.artifact_address(&snap, &body),
        Some("https://github.com/user-attachments/assets/2b73adb5-237f-4bbe-86a2-92e0720cc09a")
    );
    assert!(picture.source.address(&snap).is_none());
    assert!(
        picture
            .source
            .artifact_address(&other_snap, &body)
            .is_none()
    );
    assert!(
        picture
            .source
            .artifact_address(&snap, &duplicate_body)
            .is_none()
    );

    // Description sources never resolve through artifact_address.
    let desc_snap = review(md);
    let desc_pic = images(&desc_snap).into_iter().next().unwrap();
    assert!(desc_pic.source.address(&desc_snap).is_some());
    assert!(
        desc_pic
            .source
            .artifact_address(&desc_snap, &body)
            .is_none()
    );
}
