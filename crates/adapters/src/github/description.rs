//! Filter new GitHub descriptions before they enter the snapshot or Home excerpt.
use diffz_core::review_details::description::{filter_media, filter_media_excerpt};

// Refuse ambiguous queries at the network boundary without erasing unsigned markup.
pub(super) fn sensitive_url(raw: &str) -> bool {
    query_matches(raw, true)
}

fn signed(raw: &str) -> bool {
    query_matches(raw, false)
}

fn query_matches(raw: &str, for_access: bool) -> bool {
    let address = raw.split('#').next().unwrap_or_default();
    let Some((base, query)) = address.split_once('?') else {
        return false;
    };
    let lower = base.to_ascii_lowercase();
    let Some((scheme, _)) = lower.split_once("//") else {
        return false;
    };
    if !matches!(scheme, "" | "http:" | "https:") {
        return false;
    }
    url::form_urlencoded::parse(query.as_bytes()).any(|(name, value)| {
        let key = name.to_ascii_lowercase();
        if for_access
            && (matches!(
                key.as_str(),
                "policy" | "key-pair-id" | "awsaccesskeyid" | "googleaccessid" | "auth" | "signed"
            ) || key.starts_with("x-amz-")
                || key.starts_with("x-goog-"))
        {
            return true;
        }
        (for_access || !value.is_empty())
            && matches!(
                key.as_str(),
                "sig"
                    | "signature"
                    | "jwt"
                    | "token"
                    | "access_token"
                    | "auth_key"
                    | "auth_token"
                    | "access-token"
                    | "signaturev4"
                    | "x-amz-signature"
                    | "x-goog-signature"
                    | "x-signature"
            )
    })
}

pub(crate) fn for_storage(body: &str) -> String {
    filter_media(body, signed)
}

pub(crate) fn for_home(body: &str) -> String {
    filter_media_excerpt(body, signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_markdown_and_prose_are_byte_identical() {
        let raw = "Héllo\r\n\r\nData: text. [Query](https://example.org/?q=token)\r\n\r\n![A](https://example.org/a.png?size=2&raw=true)\r\n\r\n<img width='3' height='4' src='https://example.org/a'>\r\n\r\n`code`<!-- hidden -->";
        assert_eq!(for_storage(raw), raw);
        let prose = "The metadata:key,value pair follows the data:field,value pair.";
        assert_eq!(for_storage(prose), prose);
        for body in [
            "[retention](https://docs.example.org/settings?policy=retention)",
            "![policy](https://example.org/chart.png?policy=public)",
            "![preview](https://private-user-images.githubusercontent.com/a?size=2)",
            "[notes](https://docs.example.org/fields?signature=&token#names)",
            "A literal `data:image/png;base64,example` and metadata:,value.",
            "[notes](https://docs.example.org/#example?signature=example)",
            "![alt](https://example.org/photo.png?unsigned=true&policy=public)",
            "![attrs](https://example.org/chart.png?x-amz-meta-note=demo&key-pair-id=2)",
            "Replace `metadata:,value` with metadata:image/png or DATA:,value.",
            "[notes](data:text/plain,hello) and `data:;base64,hello`",
            "```md\r\n![example](data:image/png;base64,example)\r\n```",
            "`![example](https://example.org/author's-chart.png?signature=example)`",
            "<img title='data:image/png;base64,example' src='https://example.org/a'>",
            "Read [notes][id].\n\n[id]: data:text/plain,hello",
            "An escaped \\![note](data:text/plain,hello) is not an image.",
        ] {
            assert_eq!(for_storage(body), body);
        }
    }

    #[test]
    fn ordinary_links_are_not_media_even_with_signing_parameter_names() {
        for raw in [
            "See [comma](https://docs.example.org/grammar?token=comma).",
            "See [`https://docs.example.org/?token=comma`](https://docs.example.org/?sig=term).",
            "`https://docs.example.org/grammar?token=comma`",
            "Example: `https://docs.example.org/grammar?%74oken=comma`.",
            "First `https://example.org/x?%74oken=DEMO` Last",
            "`<source srcset='https://example.org/a.png?sig=example'>`",
            "[Grid](https://docs.example.org/?token=grid) ![Grid](https://example.org/a.png)",
            "See [**comma**][c] or [c].\n\n[c]: https://docs.example.org/grammar?signature=comma",
            "<a href='https://docs.example.org/?jwt=term'>Read the guide</a>",
            "<https://docs.example.org/?sig=term> and https://docs.example.org/?token=term",
            "[c]: https://docs.example.org/grammar?token=comma",
            "<img alt='![sample](data:image/png,example)' src='good.png'>",
        ] {
            assert_eq!(for_storage(raw), raw);
        }
    }

    #[test]
    fn video_filter_keeps_ordinary_links_and_the_text_around_withheld_addresses() {
        let video = "https://user-images.githubusercontent.com/42/demo.mp4";
        let inline = format!("See {video}?raw=1&name=preview! Or [the clip]({video}#t=3).");
        let opaque = "https://github.com/user-attachments/assets/opaque?name=demo.mp4";
        let raw = format!(
            "{inline}\n\n{opaque}\n\n{video}#DEMO\n\nSee {video}?jwt=DEMO and [**notes**][n].\n\n[n]: {video}?token=DEMO"
        );
        let expected = format!(
            "{inline}\n\n{opaque}\n\nVideo unavailable\n\nSee Video unavailable and **notes** Video unavailable.\n\n"
        );
        assert_eq!(for_storage(&raw), expected);
        assert_eq!(for_home(&raw), expected);
    }

    #[test]
    fn withheld_upload_labels_follow_the_image_name_in_storage_and_home() {
        for address in [
            "https://private-user-images.githubusercontent.com/12345/shot.png?jwt=DEMO",
            "https://user-images.githubusercontent.com/7/shot.JpEg?token=DEMO!",
            "https://github.com/user-attachments/assets/shot.webp?sig=DEMO",
            "&lt;HtTpS://demo_name:DEMO@GitHub.Com/user-attachments/assets/shot.GIF&gt;",
            "&#160;https://demo:DEMO@user-images.githubusercontent.com/1/shot.svg…&nbsp;",
            "&#104;ttps://github.com/user-attachments/assets/shot.avif?jwt=a&#32;b",
            "https://demo:DEMO@github.com/user-attachments/assets/shot.jpg!",
        ] {
            let raw = format!("Preview\n\n{address}");
            let pr = serde_json::json!({"number":7,"title":"Layout","body":raw});
            let briefing = crate::home::parse_github_pr_briefing(&pr, None, "acme/demo").unwrap();
            assert_eq!(briefing.body_excerpt, "Preview\n\n[Image unavailable]");
            assert_eq!(for_storage(&raw), "Preview\n\n[Image unavailable]");
        }
    }

    #[test]
    fn withheld_upload_labels_keep_filename_suffixes_in_storage_and_home() {
        let raw = "https://github.com/user-attachments/assets/export.png-?sig=DEMO\n\n\
                   https://user-images.githubusercontent.com/42/export.jpg_?jwt=DEMO\n\n\
                   https://demo:DEMO@github.com/user-attachments/assets/export.gif!#preview\n\n\
                   https://private-user-images.githubusercontent.com/1/shot.PNG?jwt=DEMO!";
        let expected =
            "Video unavailable\n\nVideo unavailable\n\nVideo unavailable\n\n[Image unavailable]";
        let pr = serde_json::json!({"number":7,"title":"Layout","body":raw});
        let briefing = crate::home::parse_github_pr_briefing(&pr, None, "acme/demo").unwrap();
        assert_eq!(briefing.body_excerpt, expected);
        assert_eq!(for_storage(raw), expected);
    }

    #[test]
    fn withheld_upload_labels_keep_opaque_suffixes_without_a_query() {
        for address in [
            "https://demo:DEMO@github.com/user-attachments/assets/export.png-",
            "https://demo:DEMO@user-images.githubusercontent.com/42/export.jpg_",
            "https://demo:DEMO@private-user-images.githubusercontent.com/42/export.JpG_!",
        ] {
            let pr = serde_json::json!({"number":7,"title":"Layout","body":address});
            let briefing = crate::home::parse_github_pr_briefing(&pr, None, "acme/demo").unwrap();
            assert_eq!(briefing.body_excerpt, "Video unavailable");
            assert_eq!(for_storage(address), "Video unavailable");
        }
    }

    #[test]
    fn withheld_upload_labels_win_over_overlapping_autolinks_in_long_descriptions() {
        let prefix = "https://github.com/user-attachments/assets";
        let raw = format!(
            "{prefix}/opaque?jwt=DEMO.png\n\n{prefix}/shot.png?sig=DEMO.mp4\n\n{prefix}/clip.MOV?token=DEMO\n\n"
        )
        .repeat(40);
        let expected =
            "Video unavailable\n\n[Image unavailable]\n\nVideo unavailable\n\n".repeat(40);
        assert_eq!(for_storage(&raw), expected);
        assert_eq!(for_home(&raw), expected);
    }

    #[test]
    fn code_labels_do_not_repeat_withheld_addresses() {
        let image = "https://private-user-images.githubusercontent.com/a.png?jwt=DEMO";
        for link in [
            format!("[`{image}`]({image})"),
            format!("[`{image}`][grid]\n\n[grid]: {image}"),
        ] {
            assert_eq!(for_storage(&link).trim(), "[Image unavailable]");
        }
        let body = format!("[See `{image}` or `Grid`]({image})");
        assert_eq!(
            for_storage(&body),
            "See [Image unavailable] or `Grid` [Image unavailable]"
        );
        let docs = "`https://docs.example.org/grammar?%74oken=comma`";
        assert_eq!(
            for_storage(&format!("[{docs}]({image})")),
            format!("{docs} [Image unavailable]")
        );
    }

    #[test]
    fn withheld_links_keep_the_author_label_and_never_expose_the_destination() {
        for link in [
            "[**Full** view](data:image/png;base64,DEMO)",
            "[**Full** view](https://example.org/full.jpg?sig=DEMO)",
            "[**Full** view][ref]\n\n[ref]: data:image/png;base64,DEMO",
            "[**Full** view][ref] ![thumb][ref]\n\n[ref]: https://example.org/full?token=DEMO",
            "[**Full** view ![thumb](thumb.png)](https://example.org/full?token=DEMO)",
            "[**Full** view <img src='thumb.png'>][ref]\n\n[ref]: https://example.org/full?token=DEMO",
            "<a href='data:image/png,DEMO'>**Full** view</a>",
        ] {
            let stored = for_storage(link);
            assert!(!stored.contains("DEMO"));
            assert!(stored.contains("**Full** view"));
            assert!(stored.contains("[Image unavailable]"));
        }
    }

    #[test]
    fn mixed_html_media_is_filtered_without_matching_attributes_as_prose() {
        for raw in [
            "<picture>\n  <SOURCE media='(a > b)' SRCSET='day.png 1x, night.png 2x, https://example.org/night?sig=DEMO 3x'>\n  <img src='day.png'>\n</picture>",
            "<picture><source srcset='data:image/png;base64,DEMO 1x, day.png 2x'></picture>",
            "<picture>\n <source srcset=https://example.org/full?sig=DEMO>\n</picture>",
            "<div>\n<img src=https://example.org/full?sig=DEMO />\n</div>",
            "<a href='https://example.org/full?sig=DEMO'><img src='thumb.png'>",
            "Before <a title='a > b' href='https://example.org/full?token=DEMO'><img src='small.png'></a> after.",
            "<p align='center'><a href='https://example.org/full?token=DEMO'>![grid](small.png)</a></p>",
            "<p align='center'>![grid](data:image/png;base64,DEMO)</p>",
            "<div>![grid](https://example.org/grid?token=DEMO)</div>",
            "<div>![grid][ref]</div>\n\n[ref]: https://example.org/full?token=DEMO",
            "<p><!-- ![grid](data:image/png;base64,DEMO) --></p>",
        ] {
            let stored = for_storage(raw);
            assert!(!stored.contains("DEMO"));
            assert!(stored.contains("[Image unavailable]"));
        }
    }

    #[test]
    fn replace_only_complete_image_occurrences_in_original_bytes() {
        for image in [
            "![a](https://example.org/author's-chart.png?signature=DEMO)",
            "![a](data:image/svg+xml,%3Csvg%3E(x)DEMO%3C/svg%3E)",
            "![a [nested]](<data:image/svg+xml,(x) DEMO> 'title')",
            "![a](https://example.org/a?x=1&amp;sig=DEMO \"Caption\")",
            "<IMG SRC = 'https://example.org/a?x=1&#38;sig=DEMO' alt='a > b'>",
            "<img src=\"data:image/svg+xml,<svg>(x)DEMO</svg>\" alt='Poster'>",
            "<img src='https://example.org/a' srcset='https://example.org/b?sig=DEMO 2x'>",
        ] {
            let body = format!("é\r\nBefore {image} after.\r\n");
            assert_eq!(
                for_storage(&body),
                "é\r\nBefore [Image unavailable] after.\r\n"
            );
        }
        let body = "![Grid][] and ![Grid] and ![alt][GRID].\r\n\r\n[Grid]: data:image/png;base64,DEMO\r\n\r\nDone.";
        assert_eq!(
            for_storage(body),
            "[Image unavailable] and [Image unavailable] and [Image unavailable].\r\n\r\n\r\n\r\nDone."
        );
    }
    #[test]
    fn briefing_filters_the_full_destination_before_truncating() {
        let txt = format!(
            "First ![a](https://example.org/{}?sig=DEMO) Last",
            "a".repeat(2000)
        );
        let pr = serde_json::json!({"number":7,"title":"Preview","body": txt});
        let briefing = crate::home::parse_github_pr_briefing(&pr, None, "acme/demo").unwrap();
        assert_eq!(briefing.body_excerpt, "First [Image unavailable] Last");
    }

    #[test]
    fn sensitive_destinations_are_removed_even_outside_supported_blocks() {
        for token in [
            "![a](https://example.org/a?X-Amz-Signature=DEMO)",
            "<img src='https://example.org/x?size=2&amp;sig=DEMO'>",
            "`https://example.org/x.png?%74oken=DEMO`",
            "`https://user-images.githubusercontent.com/x?%74oken=DEMO`",
            "![Grid](https://example.org/x?%74oken=DEMO)",
            "[ref]: https://private-user-images.githubusercontent.com/a?jwt=DEMO",
            "<!-- ![a](data:image/jpeg;base64,DEMO) -->",
            "<img src=\"DATA:image/svg+xml,<svg>DEMO</svg>\">",
            "<img src='data:image/png;base64,AAAA\nDEMO'>",
            "| ![a](data:;base64,DEMO) |",
            "![a](data:image/svg+xml,<svg>DEMO</svg>)",
            "![a](data:image/png;base64,AAA\nDEMO)",
            "![a](data:application/octet-stream,DEMO)",
            "<img src='https://example.org/a?auth_token=DEMO'>",
            "![a](https://example.org/a?X-Amz-Credential=DEMO&X-Amz-Signature=x)",
        ] {
            let raw = format!("First {token} Last");
            let safe = for_storage(&raw);
            assert!(safe.starts_with("First ") && safe.ends_with(" Last"));
            assert!(safe.contains("[Image unavailable]"));
            assert!(!safe.contains("DEMO"));
        }
    }
}
