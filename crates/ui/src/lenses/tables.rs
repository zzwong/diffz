use super::results::{comparison_order, entity_source, entity_version};
use super::*;
use crate::design::{CONTROL_HEIGHT, row_colors, with_pointer_tooltip};
use crate::theme::{Ground, Tone};
use diffz_core::lens::model::Entity;
use std::collections::{BTreeMap, HashSet};

impl Workbench {
    pub(super) fn lens_table(&self, rows: &[Row], cx: &mut Context<Self>) -> Option<AnyElement> {
        // More rows than this use the virtualised list in `lens_body`; returning `Some`
        // here would replace that list instead of complementing it. Dependencies tables
        // show only the active lockfile, so they cap on that file's changes instead.
        if rows.is_empty() {
            return None;
        }
        if self.lenses.page != "dependencies" && rows.len() > 16 {
            return None;
        }
        let skin = self.skin();
        let mut table = div()
            .id("lens-table")
            .test_support()
            .v_flex()
            .gap(SPACE_4)
            .flex_shrink_0();
        let cell = |label: String| div().flex_1().min_w_0().truncate().child(label);
        if self.lenses.page == "provenance" {
            let commits = &self
                .active
                .as_ref()?
                .snapshot
                .overview
                .commits
                .as_ref()?
                .commits;
            // The matrix fits up to 16 files and 6 commits. Returning a caption here would
            // hide the list view `lens_body` renders when `lens_table` returns `None`.
            if commits.len() > 6 {
                return None;
            }
            let marks = &self
                .lens_reports
                .iter()
                .find(|r| r.spec.id == "provenance")?
                .marks;
            let mut headings = div()
                .id("provenance-matrix-headings")
                .test_support()
                .h_flex()
                .ty(Ty::Caption)
                .text_color(skin.muted)
                .child(div().w(relative(0.38)).child("File"));
            for c in commits {
                headings = headings.child(cell(c.short_sha().to_owned()));
            }
            let mut body = div()
                .id("provenance-matrix-body")
                .test_support()
                .v_flex()
                .gap(SPACE_4)
                .max_h(px(220.))
                .overflow_y_scroll()
                .track_scroll(&self.lenses.matrix_scroll);
            let selected_col = self
                .lenses
                .selected_col
                .map(|col| col.min(commits.len().saturating_sub(1)));
            for (i, m) in marks.iter().enumerate() {
                let Mark::Touch(id, hits) = m else { continue };
                let path = self.active.as_ref()?.snapshot.file(id)?.display_path();
                let selected = self.lenses.selected == i;
                let colors = row_colors(selected, selected, true, Ty::Body, skin, Ground::Surface);
                let mut line = div()
                    .id(("matrix-row", i))
                    .aria_selected(selected)
                    .h_flex()
                    .rounded(RADIUS_MD)
                    .text_color(colors.title)
                    .map(|d| colors.apply_weight(d))
                    .when_some(colors.fill, |d, fill| d.bg(fill))
                    .when_some(colors.hover, |d, hover| d.hover(move |s| s.bg(hover)))
                    .child(
                        div().w(relative(0.38)).min_w_0().child(
                            button(("matrix-file", i), path, skin)
                                .style(crate::design::ButtonStyle::Quiet)
                                .selected(selected)
                                .on_click(cx.listener(move |a, _, window, cx| {
                                    a.lenses.selected_col = Some(selected_col.unwrap_or(0));
                                    a.lenses.focus_handle(cx).focus(window, cx);
                                    a.select_result(i, false, None, cx);
                                })),
                        ),
                    );
                for (j, c) in commits.iter().enumerate() {
                    let active = self.lenses.selected == i && selected_col == Some(j);
                    let mut column = div()
                        .flex_1()
                        .min_w_0()
                        .h(CONTROL_HEIGHT)
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(RADIUS_MD)
                        .border_1()
                        .border_color(if active { skin.accent } else { skin.surface })
                        .when(active, |d| d.bg(skin.tint(Tone::Accent, Ground::Surface)));
                    if hits.contains(&j) {
                        let label = if c.chips().is_empty() { "○" } else { "■" };
                        let text = format!(
                            "{} · {} · {}",
                            c.short_sha(),
                            c.subject,
                            if c.chips().is_empty() {
                                "No trailer".into()
                            } else {
                                c.chips().join(", ")
                            }
                        );
                        column = column.child(
                            button(("matrix-touch", i * 6 + j), label, skin)
                                .style(crate::design::ButtonStyle::Quiet)
                                .a11y_label(text.clone())
                                .tooltip(text.clone())
                                .on_click(cx.listener(move |a, _, window, cx| {
                                    a.lenses.selected_col = Some(j);
                                    a.select_result(i, false, None, cx);
                                    a.status = text.clone();
                                    a.lenses.focus_handle(cx).focus(window, cx);
                                    cx.notify();
                                })),
                        );
                    }
                    line = line.child(column);
                }
                body = body.child(line);
            }
            table = table.child(headings).child(body);
            if let Some(row) = rows.get(self.lenses.selected) {
                table = table.child(div().ty(Ty::Caption).child(row.detail.clone()));
            }
        } else if self.lenses.page == "dependencies" && self.lenses.tables.contains("dependencies")
        {
            let ok_count = self
                .lenses
                .comparisons
                .iter()
                .filter(|c| c.lens == "dependencies" && c.result.is_ok())
                .count();
            let ok_files: HashSet<_> = self
                .lenses
                .comparisons
                .iter()
                .filter(|c| c.lens == "dependencies" && c.result.is_ok())
                .map(|c| &c.file)
                .collect();
            let files = self.dependency_lockfiles();
            if files.is_empty() || (ok_count > 1 && ok_files.len() <= 1) {
                return None;
            }
            let active = self.lenses.dep_file.min(files.len() - 1);
            let (comparison_index, _) = files[active];
            let report = self.lenses.comparisons.get(comparison_index)?;
            if report.result.is_err() {
                return None;
            }
            let changes = report.result.as_ref().ok()?;
            if changes.len() > 16 {
                return None;
            }
            let offset = self.comparison_row_offset("dependencies", comparison_index);
            table = table.child(
                div()
                    .h_flex()
                    .gap(px(4.))
                    .px(px(4.))
                    .ty(Ty::Caption)
                    .text_color(skin.muted)
                    .child(div().w(relative(0.36)).child("Crate"))
                    .children(["Before", "After", "Used by"].map(|s| cell(s.to_owned()))),
            );
            let version =
                |e: Option<&Entity>| e.and_then(entity_version).unwrap_or_else(|| "—".into());
            let source = |e: Option<&Entity>| e.map(entity_source).unwrap_or_default();
            let order = comparison_order("dependencies", changes);
            let mut path_heading = false;
            for (sorted_index, i) in order.into_iter().enumerate() {
                let c = &changes[i];
                let row_index = offset + sorted_index;
                if c.item().kind == "path" && !path_heading {
                    path_heading = true;
                    table = table.child(
                        div()
                            .ty(Ty::Caption)
                            .text_color(skin.muted)
                            .px(px(4.))
                            .child("Path packages"),
                    );
                }
                let sign = if c.old.is_none() {
                    "+ Added"
                } else if c.new.is_none() {
                    "− Removed"
                } else {
                    "~ Changed"
                };
                let old_version = version(c.old.as_ref());
                let new_version = version(c.new.as_ref());
                let old_source = source(c.old.as_ref());
                let new_source = source(c.new.as_ref());
                let show_source = old_source != new_source;
                let same_version = old_version == new_version;
                let value = |present: bool, version: String, source: &str| {
                    if !present {
                        return "—".to_owned();
                    }
                    if !show_source {
                        return version;
                    }
                    if same_version && !source.is_empty() {
                        return source.to_owned();
                    }
                    let source = if source.is_empty() {
                        "no source"
                    } else {
                        source
                    };
                    format!("{version}  {source}")
                };
                let old_value = value(c.old.is_some(), old_version, &old_source);
                let new_value = value(c.new.is_some(), new_version, &new_source);
                let mut refs: BTreeMap<String, (bool, bool)> = BTreeMap::new();
                for (entity, is_new) in [(&c.old, false), (&c.new, true)] {
                    if let Some(e) = entity.as_ref() {
                        for id in e.links.values() {
                            let name = id.strip_prefix("path:").unwrap_or(id).to_owned();
                            let entry = refs.entry(name).or_default();
                            if is_new {
                                entry.1 = true
                            } else {
                                entry.0 = true
                            }
                        }
                    }
                }
                let links = refs
                    .into_iter()
                    .map(|(name, (old, new))| match (old, new) {
                        (true, false) => format!("−{name}"),
                        (false, true) => format!("+{name}"),
                        _ => name,
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let selected = row_index == self.lenses.selected;
                let colors = row_colors(selected, selected, true, Ty::Body, skin, Ground::Surface);
                let label = format!("{sign}   {}", c.item().label);
                let row = div()
                    .id(("table-crate", row_index))
                    .test_support()
                    .role(gpui_kit::Role::ListItem)
                    .aria_selected(selected)
                    .aria_label(label.clone())
                    .aria_description(rows[row_index].detail.clone())
                    .h_flex()
                    .h(px(38.))
                    .gap(px(4.))
                    .px(px(4.))
                    .rounded(RADIUS_MD)
                    .cursor_pointer()
                    .text_color(colors.title)
                    .map(|d| colors.apply_weight(d))
                    .when_some(colors.fill, |d, fill| d.bg(fill))
                    .when_some(colors.hover, |d, hover| d.hover(move |s| s.bg(hover)))
                    .on_click(
                        cx.listener(move |a, _, _, cx| a.select_result(row_index, false, None, cx)),
                    )
                    .child(div().w(relative(0.36)).min_w_0().truncate().child(label))
                    .child(cell(old_value))
                    .child(cell(new_value))
                    .child(cell(links));
                table = table.child(with_pointer_tooltip(
                    row,
                    rows[row_index].detail.clone().into(),
                    skin,
                ));
            }
        } else {
            return None;
        }
        Some(table.into_any_element())
    }
}
