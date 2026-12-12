use super::*;

#[test]
fn invisible_padding_withholds_plain_and_split_uploads() {
    let private = VIDEO.replace("https://", "https://demo_name:DEMO_PRIVATE@");
    for (left, right) in [
        ("\u{feff}", ""),
        ("\u{200b}", ""),
        ("\u{feff}", "&nbsp;"),
        ("\u{200b}", "&nbsp;"),
        ("&nbsp; ", " &#x200b;"),
        ("", "\u{2060} \t&nbsp;"),
        ("&#32; \u{2003} &ZeroWidthSpace; ", " &#160; \u{feff}"),
        (
            "\u{ad}\u{34f}\u{61c}\u{180e}",
            "\u{200c}\u{200d}\u{200e}\u{200f}",
        ),
        ("&lrm; \u{202e}\u{2066}", "\u{2069} &Tab; &#xFEFF;"),
        ("\u{fe0f}\u{e0100}", "\u{2063}"),
        ("&NewLine; \u{2060}", "\u{3164}"),
    ] {
        for url in [VIDEO, &private] {
            for suffix in ["", "?name=a&#32;b"] {
                let raw = format!("{left}{url}{suffix}{right}");
                assert!(parsed_links(&raw).is_empty(), "{left:?} / {right:?}");
                assert!(
                    matches!(&blocks(&review(&raw))[..], [Block::Text(t)] if t == "Video unavailable")
                );
                assert_eq!(filter_media(&raw, |_| false), "Video unavailable");
                assert_eq!(filter_media_excerpt(&raw, |_| false), "Video unavailable");
            }
        }
    }
}

#[test]
fn padding_does_not_turn_other_content_into_standalone_uploads() {
    let padded = format!("\u{200b} &nbsp; {VIDEO} &#32;");
    for raw in [
        format!("See {padded}"),
        format!("{padded} for details."),
        format!("{VIDEO}?name=a&nbsp;b \u{200b} now."),
        format!("{VIDEO}\u{a0}is a clip."),
        format!("&star; {VIDEO}"),
        format!("\u{feff}[clip]({VIDEO})"),
        format!("\u{feff}<{VIDEO}>"),
        format!("\u{feff}    {VIDEO}"),
        format!("\u{200b}{VIDEO}&nbsp;is&nbsp;a&nbsp;clip"),
        format!("[first\n{padded}\nlast](https://example.org/)"),
        format!("<details>\n\n{padded}\n\n</details>"),
        format!("\u{200b}{VIDEO}<br>"),
        format!("    {padded}"),
        format!("`example\n{padded}\nend`"),
        format!("```md\n{padded}\n```"),
        "\u{feff}<p>Notes about <em>spacing</em>.</p>".into(),
        "\u{200b} &nbsp; https://github.com/owner/project/clip.mp4 &#32;".into(),
        "\u{feff}https://github.com/user-attachments/assets/opaque &nbsp;".into(),
        "\u{feff}https://user-images.githubusercontent.com/1/image.png &nbsp;".into(),
    ] {
        assert_eq!(filter_media(&raw, |_| false), raw);
        assert_eq!(filter_media_excerpt(&raw, |_| false), raw);
        assert!(
            matches!(&blocks(&review(&raw))[..], [Block::Text(t)] if t == &raw),
            "{raw:?}"
        );
    }
}

#[test]
fn padded_lines_keep_paragraphs_and_original_image_and_card_offsets() {
    let image = "![Lake](https://example.org/lake.png)";
    let raw =
        format!("{image}\n\nÉté.\r\n\u{200b} &nbsp; {VIDEO} &#32;\r\nAfter.\r\n{VIDEO}\n\n{image}");
    let snapshot = review(&raw);
    let parts = blocks(&snapshot);
    let [
        Block::Image(first),
        Block::WithVideos(prose),
        Block::Image(last),
    ] = &parts[..]
    else {
        panic!("expected two pictures with prose between them")
    };
    assert!(
        matches!(&prose[..], [Passage::Text(t), Passage::Video { offset, name }]
        if t == "\n\nÉté.\r\nVideo unavailable\r\nAfter.\r\n"
            && *offset == raw.rfind(VIDEO).unwrap() && name == "sunset.mp4")
    );
    assert_ne!(first.source, last.source);
    for (picture, start) in [(first, 0), (last, raw.rfind(image).unwrap())] {
        assert_eq!(picture.span, start..start + image.len());
        assert_eq!(
            picture.source.address(&snapshot),
            Some("https://example.org/lake.png")
        );
    }
}
