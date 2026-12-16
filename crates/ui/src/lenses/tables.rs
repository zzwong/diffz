use super::*;

impl Workbench {
    pub(super) fn lens_table(&self, rows: &[Row], cx: &mut Context<Self>) -> Option<AnyElement> {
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
                let mut line = div()
                    .h_flex()
                    .rounded_md()
                    .when(selected, |d| d.bg(skin.selection))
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
            if reports.next().is_some() {
                return None;
            }
            table = table.child(
                div()
                    .h_flex()
                    .ty(Ty::Caption)
                    .text_color(skin.muted)
                    .child(div().w(relative(0.36)).child("Crate"))
                    .children(["Before", "After", "Used by"].map(|s| cell(s.to_owned()))),
            );
            for (i, c) in changes.iter().enumerate() {
                let item = c.item();
                let sign = if c.old.is_none() {
                    "+ Added"
                } else if c.new.is_none() {
                    "− Removed"
                } else {
                    "~ Changed"
                };
                let version = |e: Option<&diffz_core::lens::model::Entity>| {
                    e.and_then(|e| e.fields.get("version"))
                        .cloned()
                        .unwrap_or_else(|| "—".into())
                };
                let label = format!("{sign}   {}", item.label);
                let links = c
                    .old
                    .iter()
                    .chain(&c.new)
                    .flat_map(|e| e.links.values())
                    .map(|id| id.strip_prefix("path:").unwrap_or(id))
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect::<Vec<_>>()
                    .join(", ");
                let selected = i == self.lenses.selected;
                table = table.child(
                    div()
                        .h_flex()
                        .h(px(38.))
                        .rounded_md()
                        .when(selected, |d| d.bg(skin.selection))
                        .child(
                            div().w(relative(0.36)).min_w_0().child(
                                button(("table-crate", i), label, skin)
                                    .style(crate::design::ButtonStyle::Quiet)
                                    .selected(selected)
                                    .tooltip(rows[i].detail.clone())
                                    .on_click(cx.listener(move |a, _, _, cx| {
                                        a.select_result(i, false, None, cx)
                                    })),
                            ),
                        )
                        .child(cell(version(c.old.as_ref())))
                        .child(cell(version(c.new.as_ref())))
                        .child(cell(links)),
                );
            }
        } else {
            return None;
        }
        Some(table.into_any_element())
    }
}
