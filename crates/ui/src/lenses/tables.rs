use super::*;
use crate::design::{row_colors, with_pointer_tooltip};
use crate::theme::Ground;
use diffz_core::lens::model::Entity;
use std::collections::BTreeMap;

impl Workbench {
    pub(super) fn lens_table(&self, rows: &[Row], cx: &mut Context<Self>) -> Option<AnyElement> {
        // More rows than this use the virtualised list in `lens_body`; returning `Some`
        // here would replace that list instead of complementing it.
        if rows.is_empty() || rows.len() > 16 {
            return None;
        }
        let skin = self.skin();
        let mut table = div().v_flex().gap_1().flex_shrink_0();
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
                .h_flex()
                .ty(Ty::Caption)
                .text_color(skin.muted)
                .child(div().w(relative(0.38)).child("File"));
            for c in commits {
                headings = headings.child(cell(c.short_sha().to_owned()));
            }
            table = table.child(headings);
            for (i, m) in marks.iter().enumerate() {
                let Mark::Touch(id, hits) = m else { continue };
                let path = self.active.as_ref()?.snapshot.file(id)?.display_path();
                let selected = self.lenses.selected == i;
                let colors = row_colors(false, selected, true, Ty::Body, skin, Ground::Surface);
                let mut line = div()
                    .id(("matrix-row", i))
                    .aria_selected(selected)
                    .h_flex()
                    .rounded_md()
                    .text_color(colors.title)
                    .font_weight(colors.weight)
                    .when_some(colors.fill, |d, fill| d.bg(fill))
                    .when_some(colors.hover, |d, hover| d.hover(move |s| s.bg(hover)))
                    .child(
                        div().w(relative(0.38)).min_w_0().child(
                            button(("matrix-file", i), path, skin)
                                .style(crate::design::ButtonStyle::Quiet)
                                .selected(selected)
                                .on_click(cx.listener(move |a, _, _, cx| {
                                    a.select_result(i, false, None, cx)
                                })),
                        ),
                    );
                for (j, c) in commits.iter().enumerate() {
                    let mut column = div().flex_1().min_w_0();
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
                                .on_click(cx.listener(move |a, _, _, cx| {
                                    a.select_result(i, false, None, cx);
                                    a.status = text.clone();
                                })),
                        );
                    }
                    line = line.child(column);
                }
                table = table.child(line);
            }
            if let Some(row) = rows.get(self.lenses.selected) {
                table = table.child(div().ty(Ty::Caption).child(row.detail.clone()));
            }
        } else if self.lenses.page == "dependencies" && self.lenses.tables.contains("dependencies")
        {
            let mut reports = self
                .lenses
                .comparisons
                .iter()
                .filter(|c| c.lens == "dependencies");
            let changes = reports.next()?.result.as_ref().ok()?;
            // Multiple lockfiles use the plain list fallback, not a table that hides it.
            if reports.next().is_some() {
                return None;
            }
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
            let version = |e: Option<&Entity>| {
                e.and_then(|e| e.fields.get("version"))
                    .cloned()
                    .unwrap_or_else(|| "—".into())
            };
            let source = |e: Option<&Entity>| {
                e.and_then(|e| e.fields.get("source"))
                    .cloned()
                    .unwrap_or_default()
            };
            let mut order: Vec<usize> = (0..changes.len()).collect();
            order.sort_by_key(|&i| {
                let c = &changes[i];
                if c.item().kind == "path" {
                    2
                } else if c.old.iter().chain(&c.new).any(|e| !e.links.is_empty()) {
                    0
                } else {
                    1
                }
            });
            let mut path_heading = false;
            for i in order {
                let c = &changes[i];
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
                let selected = i == self.lenses.selected;
                let colors = row_colors(false, selected, true, Ty::Body, skin, Ground::Surface);
                let label = format!("{sign}   {}", c.item().label);
                let row = div()
                    .id(("table-crate", i))
                    .role(gpui_kit::Role::ListItem)
                    .aria_selected(selected)
                    .aria_label(label.clone())
                    .aria_description(rows[i].detail.clone())
                    .h_flex()
                    .h(px(38.))
                    .gap(px(4.))
                    .px(px(4.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(colors.title)
                    .font_weight(colors.weight)
                    .when_some(colors.fill, |d, fill| d.bg(fill))
                    .when_some(colors.hover, |d, hover| d.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |a, _, _, cx| a.select_result(i, false, None, cx)))
                    .child(div().w(relative(0.36)).min_w_0().truncate().child(label))
                    .child(cell(old_value))
                    .child(cell(new_value))
                    .child(cell(links));
                table = table.child(with_pointer_tooltip(
                    row,
                    rows[i].detail.clone().into(),
                    skin,
                ));
            }
        } else {
            return None;
        }
        Some(table.into_any_element())
    }
}
