//! Pull request artifacts inspector tab.
//!
//! Renders Markdown artifacts and revision history natively via the guarded prose
//! and media pipeline, offers bounded textual comparison between revisions, and
//! opens interactive HTML artifacts on GitHub in the system browser.

use super::PanelList;
use crate::{
    app::{Workbench, artifacts::ActiveRevision, conversation::Load},
    design::{
        ButtonStyle, DescriptionImage, ImageMat, NoticeTone, RADIUS_SM, Role as Ty, SPACE_4,
        SPACE_8, SPACE_12, Shown, TypeStyle as _, button, card, chip, list_row, note, notice,
        panel_empty, panel_label, panel_loading, prose, section_heading,
    },
    media::{ImageKey, ImageState, Occurrence, Part, Section, format_bytes},
    theme::{Ground, Ink, Tone},
};
use diffz_core::{
    pr_artifacts::{
        ArtifactKind, ArtifactSummary, CommitMatch, DiffLineKind, MAX_DIFF_SIDE_LINES,
        commit_match, compare_revisions, github_artifact_url, short_oid,
    },
    review_details::{description::Access, short_timestamp},
};
use gpui_kit::base::text::TextView;
use gpui_kit::{prelude::*, *};
use std::sync::Arc;

fn commit_tone(m: CommitMatch) -> Option<Tone> {
    match m {
        CommitMatch::Current => Some(Tone::Ok),
        CommitMatch::Other => Some(Tone::Warn),
        CommitMatch::Unassociated => None,
    }
}

fn format_artifact_meta(summary: &ArtifactSummary, head_oid: &str) -> String {
    let mut parts = vec![summary.kind.label().to_string()];
    if let Some(author) = summary.updated_by.as_deref().or(summary.creator.as_deref()) {
        parts.push(author.to_string());
    }
    let ts = if summary.updated_at.is_empty() {
        &summary.created_at
    } else {
        &summary.updated_at
    };
    let short = short_timestamp(ts);
    if !short.is_empty() {
        parts.push(short);
    }
    let m = commit_match(summary.commit_oid.as_deref(), head_oid);
    parts.push(m.label().to_string());
    parts.join(" · ")
}

impl Workbench {
    pub(crate) fn artifacts_tab(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let skin = self.skin();
        let on = Ground::Surface;
        let Some(active) = &self.active else {
            return Vec::new();
        };
        let list = &active.artifacts_list;
        let head_oid = active
            .snapshot
            .remote
            .as_ref()
            .map(|r| r.head.as_str())
            .unwrap_or("");
        let mut items: Vec<AnyElement> = Vec::new();

        let mut heading =
            section_heading("artifacts-heading", "Pull request artifacts", skin).first();
        if !matches!(self.artifacts.list, Load::Loading) {
            heading = heading.action(
                button(
                    "artifacts-reload",
                    match self.artifacts.list {
                        Load::NotLoaded => "Load",
                        Load::Failed(_) => "Try Again",
                        _ => "Reload",
                    },
                    skin,
                )
                .style(ButtonStyle::Quiet)
                .on(on)
                .on_click(cx.listener(|a, _, _, cx| a.load_artifacts(true, cx))),
            );
        }
        items.push(
            list.item("artifacts-header", heading)
                .focus_list_when_hidden()
                .into_any_element(),
        );

        match &self.artifacts.list {
            Load::NotLoaded => {
                items.push(
                    panel_empty(
                        "artifacts-status",
                        "Pull request artifacts load on demand.",
                        skin,
                        on,
                    )
                    .into_any_element(),
                );
                return items;
            }
            Load::Loading => {
                items.push(
                    panel_loading(
                        "artifacts-status",
                        "Reading pull request artifacts…",
                        skin,
                        on,
                    )
                    .into_any_element(),
                );
                return items;
            }
            Load::Failed(message) => {
                items.push(
                    notice(
                        "artifacts-status",
                        NoticeTone::Warning,
                        message.clone(),
                        skin,
                    )
                    .test_support()
                    .into_any_element(),
                );
                return items;
            }
            Load::Loaded(artifact_list) => {
                if artifact_list.items.is_empty() {
                    items.push(
                        panel_empty(
                            "artifacts-empty",
                            "This pull request has no artifacts.",
                            skin,
                            on,
                        )
                        .into_any_element(),
                    );
                    return items;
                }
                if artifact_list.truncated {
                    items.push(
                        notice(
                            "artifacts-truncated-list",
                            NoticeTone::Warning,
                            format!(
                                "Showing the first {} artifacts on this pull request.",
                                artifact_list.items.len()
                            ),
                            skin,
                        )
                        .into_any_element(),
                    );
                }

                let detail_focus = window
                    .use_keyed_state("artifact-detail-focus", cx, |_, cx| cx.focus_handle())
                    .read(cx)
                    .clone();
                let detail_index = items.len() + 1;
                let mut rows = div()
                    .flex()
                    .flex_col()
                    .gap(SPACE_4)
                    .w_full()
                    .flex_shrink_0();
                for summary in &artifact_list.items {
                    let selected = self.artifacts.selected_number == Some(summary.number);
                    let number = summary.number;
                    let scroll = list.scroll.clone();
                    let focus = detail_focus.clone();
                    let meta = format_artifact_meta(summary, head_oid);
                    let row = list_row(("artifact-row", number), summary.name.clone(), skin)
                        .code(format!("#{number}"))
                        .tooltip(format!("#{} {} · {meta}", number, summary.name))
                        .detail(meta)
                        .current(selected)
                        .on_click(cx.listener(move |a, _, window, cx| {
                            a.select_artifact(number, cx);
                            // The selected artifact can already be open, a page below the list.
                            focus.focus(window, cx);
                            scroll.scroll_to_top_of_item(detail_index);
                            cx.notify();
                        }));
                    rows = rows.child(list.item(("artifact-row-item", number), row));
                }
                items.push(rows.into_any_element());
                if let Some(rev) = self.artifacts.active_revision(head_oid) {
                    items.push(
                        self.artifact_detail_section(rev, head_oid, list, window, cx)
                            .test_support()
                            .track_focus(&detail_focus)
                            .into_any_element(),
                    );
                }
            }
        }

        items
    }

    fn artifact_detail_section(
        &self,
        rev: ActiveRevision<'_>,
        head_oid: &str,
        list: &PanelList,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let skin = self.skin();
        let on = Ground::Surface;
        let fill = skin.ground(on);
        let commit_state = commit_match(rev.commit_oid, head_oid);
        let target = self
            .active
            .as_ref()
            .and_then(|a| a.snapshot.remote.as_ref());
        let github_url = target.and_then(|t| github_artifact_url(t, rev.number));

        let title = format!("#{} {}", rev.number, rev.name);
        let mut section = div()
            .id(("artifact-detail", rev.number))
            .role(Role::Group)
            .aria_label(title.clone())
            .flex()
            .flex_col()
            .gap(SPACE_8)
            .w_full()
            .flex_shrink_0()
            .pt(SPACE_8)
            .border_t_1()
            .border_color(skin.border);

        // Title + chips row
        let mut chips = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(SPACE_4)
            .child(chip(
                ("artifact-kind-chip", rev.number),
                rev.kind.label().to_string(),
                None,
                skin,
                on,
            ))
            .child(chip(
                ("artifact-commit-chip", rev.number),
                commit_state.label(),
                commit_tone(commit_state),
                skin,
                on,
            ));
        if let Some(ver) = rev.version {
            chips = chips.child(chip(
                ("artifact-version-chip", ver),
                format!("v{ver}"),
                None,
                skin,
                on,
            ));
        }
        if let Some(oid) = rev.commit_oid {
            chips = chips.child(chip(
                ("artifact-sha-chip", rev.number),
                short_oid(oid).to_string(),
                None,
                skin,
                on,
            ));
        }

        let mut meta_parts = Vec::new();
        if let Some(actor) = rev.actor {
            meta_parts.push(actor.to_string());
        }
        let short = short_timestamp(rev.timestamp);
        if !short.is_empty() {
            meta_parts.push(short);
        }
        if rev.body_bytes > 0 {
            meta_parts.push(format_bytes(rev.body_bytes as u64));
        }

        section = section
            .child(
                div()
                    .ty(Ty::Heading)
                    .text_color(skin.ink(Ink::Text, fill))
                    .child(title),
            )
            .child(chips);
        if !meta_parts.is_empty() {
            section = section.child(note(
                ("artifact-meta", rev.number),
                meta_parts.join(" · "),
                skin,
                on,
            ));
        }

        // Revision history selector
        section =
            section.child(self.artifact_versions_bar(rev.number, rev.version, head_oid, list, cx));

        // Body area by artifact kind
        match rev.kind {
            ArtifactKind::Generic => {
                section = section.child(self.artifact_markdown_body(
                    &rev,
                    github_url.as_deref(),
                    list,
                    window,
                    cx,
                ));
            }
            ArtifactKind::EmbeddedHtml => {
                section =
                    section.child(self.artifact_html_body(&rev, github_url.as_deref(), list, cx));
            }
            ArtifactKind::Unknown(kind) => {
                let mut box_el = div()
                    .flex()
                    .flex_col()
                    .gap(SPACE_8)
                    .w_full()
                    .flex_shrink_0();
                box_el = box_el.child(note(
                    ("artifact-unknown-note", rev.number),
                    format!(
                        "Artifact type \"{}\" cannot be rendered inline.",
                        if kind.is_empty() { "unknown" } else { kind }
                    ),
                    skin,
                    on,
                ));
                if let Some(url) = github_url {
                    box_el = box_el.child(
                        list.item(
                            ("artifact-unknown-open", rev.number),
                            button("artifact-open-github", "Open on GitHub", skin)
                                .style(ButtonStyle::Primary)
                                .on(on)
                                .on_click(cx.listener(move |a, _, _, cx| {
                                    a.open_external_url(&url, cx);
                                })),
                        ),
                    );
                }
                section = section.child(box_el);
            }
        }

        section
    }

    fn artifact_versions_bar(
        &self,
        number: u64,
        active_version: Option<u64>,
        head_oid: &str,
        list: &PanelList,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Surface;
        match &self.artifacts.detail {
            Load::NotLoaded => div().into_any_element(),
            Load::Loading => panel_loading(
                ("artifact-history-loading", number),
                "Reading revision history…",
                skin,
                on,
            )
            .into_any_element(),
            Load::Failed(err) => div()
                .flex()
                .flex_col()
                .gap(SPACE_4)
                .child(notice(
                    ("artifact-history-error", number),
                    NoticeTone::Warning,
                    err.clone(),
                    skin,
                ))
                .child(
                    list.item(
                        ("artifact-history-retry", number),
                        button("artifact-history-retry-btn", "Retry History", skin)
                            .style(ButtonStyle::Quiet)
                            .on(on)
                            .on_click(cx.listener(move |a, _, _, cx| {
                                a.load_artifact_detail(number, true, cx);
                            })),
                    ),
                )
                .into_any_element(),
            Load::Loaded(detail) if detail.number == number => {
                if detail.versions.len() <= 1 && !detail.has_next_page {
                    return div().into_any_element();
                }
                let mut bar = div()
                    .flex()
                    .flex_col()
                    .gap(SPACE_4)
                    .w_full()
                    .flex_shrink_0()
                    .child(panel_label(
                        ("artifact-revisions-label", number),
                        format!("Revisions ({})", detail.versions.len()),
                        skin,
                        on,
                    ));
                // When every revision shares a commit, the heading already identifies it.
                let shared_commit = detail
                    .versions
                    .windows(2)
                    .all(|pair| pair[0].commit_oid == pair[1].commit_oid);
                let mut pills = div().flex().flex_wrap().gap(SPACE_4).w_full();
                for v in &detail.versions {
                    let ver = v.version;
                    let selected = active_version == Some(ver);
                    let m = commit_match(v.commit_oid.as_deref(), head_oid);
                    let mut label = format!("v{ver}");
                    if let Some(oid) = &v.commit_oid {
                        label.push_str(" · ");
                        label.push_str(short_oid(oid));
                    }
                    if m == CommitMatch::Current {
                        label.push_str(" · Current");
                    }
                    let text = if shared_commit {
                        format!("v{ver}")
                    } else {
                        label.clone()
                    };
                    pills = pills.child(
                        list.item(
                            ("artifact-rev-btn", ver),
                            button(("artifact-version-btn", ver), text, skin)
                                .tooltip(label.clone())
                                .a11y_label(label)
                                .style(ButtonStyle::Quiet)
                                .selected(selected)
                                .on(on)
                                .on_click(cx.listener(move |a, _, _, cx| {
                                    a.select_artifact_version(ver, cx);
                                })),
                        ),
                    );
                }
                bar = bar.child(pills);

                if detail.loading_more {
                    bar = bar.child(panel_loading(
                        ("artifact-more-loading", number),
                        "Loading older revisions…",
                        skin,
                        on,
                    ));
                } else if detail.has_next_page {
                    bar = bar.child(
                        list.item(
                            ("artifact-load-more", number),
                            button("artifact-load-more-btn", "Load Older Revisions", skin)
                                .style(ButtonStyle::Quiet)
                                .on(on)
                                .on_click(cx.listener(|a, _, _, cx| {
                                    a.load_more_artifact_versions(cx);
                                })),
                        ),
                    );
                }
                if let Some(err) = &detail.load_more_error {
                    bar = bar.child(notice(
                        ("artifact-more-error", number),
                        NoticeTone::Warning,
                        err.clone(),
                        skin,
                    ));
                }
                bar.into_any_element()
            }
            Load::Loaded(_) => div().into_any_element(),
        }
    }

    fn artifact_markdown_body(
        &self,
        rev: &ActiveRevision<'_>,
        github_url: Option<&str>,
        list: &PanelList,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Surface;
        let mut container = div()
            .flex()
            .flex_col()
            .gap(SPACE_8)
            .w_full()
            .flex_shrink_0();

        let prev = rev
            .version
            .and_then(|v| self.artifacts.previous_version(v))
            .filter(|p| p.body.is_some() && rev.body.is_some());

        if let Some(prev_rev) = prev {
            let prev_ver = prev_rev.version;
            let comparing = self.artifacts.compare_previous;
            let label = if comparing {
                format!("Show Rendered v{}", rev.version.unwrap_or(0))
            } else {
                format!("Compare with v{prev_ver}")
            };
            container = container.child(
                div().flex().items_center().gap(SPACE_8).child(
                    list.item(
                        ("artifact-compare-toggle", rev.number),
                        button("artifact-compare-btn", label, skin)
                            .style(ButtonStyle::Quiet)
                            .on(on)
                            .on_click(cx.listener(|a, _, _, cx| {
                                a.toggle_artifact_compare(cx);
                            })),
                    ),
                ),
            );

            if comparing
                && let (Some(old_body), Some(new_body)) = (prev_rev.body.as_ref(), rev.body)
            {
                container = container.child(self.artifact_revision_diff(
                    prev_ver,
                    rev.version.unwrap_or(0),
                    old_body,
                    new_body,
                ));
                return container.into_any_element();
            }
        }

        if rev.body_truncated {
            container = container.child(notice(
                ("artifact-md-truncated", rev.number),
                NoticeTone::Warning,
                format!(
                    "This Markdown artifact ({}) exceeds the inline preview limit.",
                    format_bytes(rev.body_bytes as u64)
                ),
                skin,
            ));
            if let Some(url) = github_url {
                let url = url.to_string();
                container = container.child(
                    list.item(
                        ("artifact-md-open", rev.number),
                        button("artifact-md-open-btn", "Open on GitHub", skin)
                            .style(ButtonStyle::Primary)
                            .on(on)
                            .on_click(cx.listener(move |a, _, _, cx| {
                                a.open_external_url(&url, cx);
                            })),
                    ),
                );
            }
            return container.into_any_element();
        }

        let Some(body) = rev.body else {
            container = container.child(panel_empty(
                ("artifact-md-empty", rev.number),
                "This artifact revision has no text.",
                skin,
                on,
            ));
            return container.into_any_element();
        };

        // Render projected guarded Markdown + inline screenshots if projection is ready for this body.
        if let Some(media) = self
            .media
            .artifact_media
            .as_ref()
            .filter(|m| Arc::ptr_eq(&m.body, body))
        {
            container = container.child(self.artifact_projected_blocks(media, list, window, cx));
        } else {
            container = container.child(panel_loading(
                ("artifact-md-projecting", rev.number),
                "Preparing Markdown preview…",
                skin,
                on,
            ));
        }

        container.into_any_element()
    }

    fn artifact_revision_diff(
        &self,
        old_ver: u64,
        new_ver: u64,
        old_body: &str,
        new_body: &str,
    ) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Raised;
        let fill = skin.ground(on);
        let diff = compare_revisions(old_body, new_body);

        let mut box_el = div()
            .flex()
            .flex_col()
            .gap(SPACE_4)
            .w_full()
            .flex_shrink_0()
            .child(
                note(
                    ("artifact-diff-summary", new_ver),
                    format!(
                        "Comparing v{old_ver} to v{new_ver}: +{} / -{} lines",
                        diff.added, diff.removed
                    ),
                    skin,
                    Ground::Surface,
                )
                .test_support(),
            );

        if diff.lines.is_empty() {
            if diff.prefix_truncated {
                box_el = box_el.child(
                    notice(
                        ("artifact-diff-truncated-identical", new_ver),
                        NoticeTone::Warning,
                        format!(
                            "First {MAX_DIFF_SIDE_LINES} lines match; later lines were not compared."
                        ),
                        skin,
                    )
                    .test_support(),
                );
            } else {
                box_el = box_el.child(panel_empty(
                    ("artifact-diff-identical", new_ver),
                    "No textual differences between these revisions.",
                    skin,
                    Ground::Surface,
                ));
            }
            return box_el.into_any_element();
        }

        let mut code = div()
            .flex()
            .flex_col()
            .w_full()
            .p(SPACE_8)
            .rounded(RADIUS_SM)
            .bg(fill)
            .border_1()
            .border_color(skin.border);

        for (idx, line) in diff.lines.iter().enumerate() {
            let (prefix, color) = match line.kind {
                DiffLineKind::Added => ("+ ", skin.tone_ink(Tone::Ok, fill)),
                DiffLineKind::Removed => ("- ", skin.tone_ink(Tone::Danger, fill)),
                DiffLineKind::Context => ("  ", skin.ink(Ink::Muted, fill)),
            };
            code = code.child(
                div()
                    .id(("artifact-diff-line", idx))
                    .ty(Ty::Caption)
                    .font_family(self.font_family.clone())
                    .text_color(color)
                    .child(format!("{prefix}{}", line.text)),
            );
        }

        box_el = box_el.child(code);
        if diff.truncated {
            box_el = box_el.child(note(
                ("artifact-diff-truncated", new_ver),
                "Diff truncated to stay within the inline comparison budget.",
                skin,
                Ground::Surface,
            ));
        }
        box_el.into_any_element()
    }

    fn artifact_html_body(
        &self,
        rev: &ActiveRevision<'_>,
        github_url: Option<&str>,
        list: &PanelList,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let on = Ground::Surface;
        let fill = skin.ground(on);
        let is_historical = rev
            .version
            .zip(rev.latest_version)
            .is_some_and(|(cur, latest)| cur < latest);

        let mut container = div()
            .flex()
            .flex_col()
            .gap(SPACE_8)
            .w_full()
            .flex_shrink_0();

        let summary_text = format!(
            "Interactive HTML artifact ({}). Open on GitHub to view it in your browser's sandbox.",
            format_bytes(rev.body_bytes as u64)
        );
        let mut actions = div().flex().flex_wrap().items_center().gap(SPACE_8);
        if let Some(url) = github_url {
            let url = url.to_string();
            actions = actions.child(
                list.item(
                    ("artifact-html-open", rev.number),
                    button("artifact-open-github", "Open on GitHub", skin)
                        .style(ButtonStyle::Primary)
                        .on(Ground::Raised)
                        .on_click(cx.listener(move |a, _, _, cx| {
                            a.open_external_url(&url, cx);
                        })),
                ),
            );
        }
        if rev.body.is_some() {
            let label = if self.artifacts.show_html_source {
                "Hide Source"
            } else {
                "View Inert Source"
            };
            actions = actions.child(
                list.item(
                    ("artifact-html-source-toggle", rev.number),
                    button("artifact-html-source-btn", label, skin)
                        .style(ButtonStyle::Quiet)
                        .on(Ground::Raised)
                        .on_click(cx.listener(|a, _, _, cx| {
                            a.artifacts.show_html_source = !a.artifacts.show_html_source;
                            cx.notify();
                        })),
                ),
            );
        }

        let html_card = card(
            ("artifact-html-card", rev.number),
            format!("HTML artifact: {}", rev.name),
            skin,
        )
        .frame()
        .w_full()
        .flex_shrink_0()
        .p(SPACE_12)
        .gap(SPACE_8)
        .child(
            div()
                .ty(Ty::Body)
                .text_color(skin.ink(Ink::Text, skin.ground(Ground::Raised)))
                .child(summary_text),
        )
        .when(is_historical, |el| {
            el.child(
                note(
                    ("artifact-html-historical", rev.number),
                    "Opening on GitHub opens the artifact page at its latest revision.",
                    skin,
                    Ground::Raised,
                )
                .test_support(),
            )
        })
        .child(actions);

        container = container.child(html_card);

        if self.artifacts.show_html_source
            && let Some(source) = rev.body
        {
            if rev.body_truncated {
                container = container.child(note(
                    ("artifact-html-source-truncated", rev.number),
                    format!(
                        "Showing the first {} of {} as inert plain text.",
                        format_bytes(source.len() as u64),
                        format_bytes(rev.body_bytes as u64)
                    ),
                    skin,
                    on,
                ));
            }
            container = container.child(
                div()
                    .id(("artifact-html-source", rev.number))
                    .test_support()
                    .w_full()
                    .p(SPACE_8)
                    .rounded(RADIUS_SM)
                    .bg(skin.control(on))
                    .border_1()
                    .border_color(skin.border)
                    .ty(Ty::Caption)
                    .font_family(self.font_family.clone())
                    .text_color(skin.ink(Ink::Text, fill))
                    .child(source.to_string()),
            );
        }

        container.into_any_element()
    }

    fn artifact_image_mat(
        &self,
        epoch: u64,
        index: usize,
        p: &Occurrence,
        scroll: &ScrollHandle,
    ) -> ImageMat {
        if p.access == Access::Blocked {
            return ImageMat::Failed("This image source is blocked.".into());
        }
        if !p.allowed() {
            return ImageMat::Load(scroll.clone(), p.press.clone());
        }
        if let Some(preview) = self.media.artifact_picture_preview(epoch, index) {
            return ImageMat::Ready(preview);
        }
        match self.media.artifact_image_state(epoch, index) {
            None | Some(ImageState::Pending) => ImageMat::Pending,
            Some(ImageState::Failed(reason)) => ImageMat::Failed(reason.to_string()),
            Some(ImageState::Refused { error, .. }) => ImageMat::Failed(error.to_string()),
            Some(ImageState::Missing) => ImageMat::Failed("Image unavailable.".into()),
            Some(ImageState::DeviceRejected { .. }) => {
                ImageMat::Failed(crate::design::DEVICE_NOTICE.into())
            }
            Some(ImageState::Ready(_) | ImageState::Poster(_)) => ImageMat::Pending,
        }
    }

    fn artifact_projected_blocks(
        &self,
        media: &crate::media::ArtifactMedia,
        list: &PanelList,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let skin = self.skin();
        let epoch = media.epoch;
        let description = &media.description;
        let frame = self.artifact_frame(window);

        let shown = |focus: &FocusHandle| {
            if frame.is_some() && list.keyboard_focus(focus, window) {
                Shown::Focus
            } else {
                Shown::Live
            }
        };
        let current = move |app: &Self, window: &Window| {
            frame.is_some() && app.artifact_frame(window) == frame
        };
        let press = |focus: &FocusHandle| {
            let handle = focus.clone();
            cx.listener(move |app, _: &MouseDownEvent, window, _| {
                if current(app, window)
                    && let Some(m) = &mut app.media.artifact_media
                {
                    m.description.press(&handle);
                }
            })
        };
        let accepted =
            move |app: &mut Self, event: &ClickEvent, window: &Window, focus: &FocusHandle| {
                current(app, window)
                    && app
                        .media
                        .artifact_media
                        .as_mut()
                        .is_some_and(|m| m.description.accepts(event, focus))
            };

        let mut column = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(SPACE_8);
        let mut eligible = Vec::new();

        for (i, part) in description.parts.iter().enumerate() {
            match part {
                Part::Prose(sections) => {
                    let mut group = div()
                        .id(("artifact-prose-group", i))
                        .w_full()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap(SPACE_8);
                    for (idx, section) in sections.iter().enumerate() {
                        if let Section::Text(text) = section {
                            let view = prose(
                                TextView::markdown(
                                    SharedString::from(format!("artifact-prose-{epoch}-{i}-{idx}")),
                                    text.clone(),
                                ),
                                skin,
                                Ground::Surface,
                            );
                            group = group.child(div().w_full().flex_shrink_0().child(view));
                        }
                    }
                    column = column.child(group);
                }
                Part::Image(p) => {
                    let mat = self.artifact_image_mat(epoch, i, p, &list.scroll);
                    let texture = match &mat {
                        ImageMat::Ready(picture) => Some(picture.image.id),
                        _ => None,
                    };
                    let load = matches!(mat, ImageMat::Load(..));
                    let title = p.name().to_owned();
                    let image = DescriptionImage {
                        index: i,
                        name: &title,
                        identity: None,
                        dimensions: p.picture.dimensions.or(p.natural),
                        host: match &p.access {
                            Access::Load { host, .. } => Some(host),
                            _ => None,
                        },
                        mat,
                        focus: Some(&p.focus),
                        shown: shown(&p.focus),
                        on: Ground::Surface,
                    };
                    let handle = p.focus.clone();
                    let click = cx.listener(move |app, event, window, cx| {
                        if accepted(app, event, window, &handle)
                            && texture.is_none_or(|id| {
                                matches!(
                                    app.media.artifact_image_state(epoch, i),
                                    Some(ImageState::Ready(r)) if r.image.id == id
                                )
                            })
                        {
                            app.activate_artifact_picture(epoch, i, load, window, cx);
                        }
                    });
                    let mut block = image
                        .draw(skin, click)
                        .on_mouse_down(MouseButton::Left, press(&p.focus));
                    if p.allowed() {
                        let slot = crate::design::AnchorSlot::new();
                        block = block.relative().child(slot.probe());
                        eligible.push((slot, i));
                    }
                    let block = match texture {
                        Some(id) => block
                            .id(("artifact-picture-texture", id.0))
                            .into_any_element(),
                        None => block.into_any_element(),
                    };
                    column = column.child(
                        list.item(("artifact-img-item", i), block)
                            .guarded_by_child(),
                    );
                }
            }
        }

        if frame.is_none() || eligible.is_empty() {
            return column
                .on_key_down(cx.listener(move |app, event, window, _| {
                    if current(app, window)
                        && let Some(m) = &mut app.media.artifact_media
                        && m.description.action_focused(window)
                    {
                        m.description.keys.arm(event, window);
                    }
                }))
                .into_any_element();
        }

        let previous = description.visible.clone();
        let retry = self.media.store.as_ref().is_some_and(|store| {
            previous.iter().any(|&i| {
                let key = ImageKey::Artifact(epoch, i);
                store.state(&key).is_none() || store.can_retry(&key)
            })
        });
        let this = cx.weak_entity();
        column
            .on_key_down(cx.listener(move |app, event, window, _| {
                if current(app, window)
                    && let Some(m) = &mut app.media.artifact_media
                    && m.description.action_focused(window)
                {
                    m.description.keys.arm(event, window);
                }
            }))
            .on_children_prepainted(move |_, window, cx| {
                let clip = window.content_mask().bounds;
                let visible: Vec<usize> = eligible
                    .iter()
                    .filter_map(|(slot, index)| slot.bounds()?.intersects(&clip).then_some(*index))
                    .collect();
                if visible == previous && !retry {
                    return;
                }
                let this = this.clone();
                window.defer(cx, move |window, cx| {
                    let _ = this.update(cx, |app, cx| {
                        if !current(app, window) {
                            return;
                        }
                        let Some(snapshot) = app.active.as_ref().map(|a| a.snapshot.clone()) else {
                            return;
                        };
                        let jobs = app.media.artifact_panel_jobs(epoch, visible);
                        app.run_media_jobs(&snapshot, jobs, cx);
                        cx.notify();
                    });
                });
            })
            .into_any_element()
    }
}
