use super::*;
impl Workbench {
    pub(super) fn draw_relationships(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use std::collections::BTreeSet;
        let key = self.lenses.page;
        let mut groups = self.lenses.comparisons.iter().filter(|r| r.lens == key);
        let changes = groups.next()?.result.as_ref().ok()?;
        if groups.next().is_some() || changes.len() > 12 || changes.is_empty() {
            return None;
        }
        let mut names = BTreeSet::new();
        let mut edges = Vec::new();
        for (i, c) in changes.iter().enumerate() {
            let before = c.old.as_ref().map(|e| &e.links);
            let after = c.new.as_ref().map(|e| &e.links);
            let all: BTreeSet<_> = before
                .into_iter()
                .chain(after)
                .flat_map(|m| m.iter())
                .collect();
            for (k, id) in all {
                let left = before.is_some_and(|l| l.get(k) == Some(id));
                let right = after.is_some_and(|l| l.get(k) == Some(id));
                names.insert(id.clone());
                edges.push((id.clone(), i, left, right));
            }
        }
        let standalone = names.is_empty();
        if (standalone && key != "schema") || names.len() > 12 || edges.len() > 32 {
            return None;
        }
        if key == "workflow"
            && let Some(dag) = self.workflow_map(changes, &edges, width, cx)
        {
            return Some(dag);
        }
        let skin = self.skin();
        let selected = self.lenses.selected;
        let mut sources = div().v_flex().w(relative(0.31)).min_w_0().justify_around();
        let mut targets = div()
            .v_flex()
            .w(relative(if standalone { 1.0 } else { 0.51 }))
            .min_w_0()
            .justify_around();
        let height = px(54. * names.len().max(changes.len()) as f32);
        for id in &names {
            let name = id.strip_prefix("path:").unwrap_or(id);
            let current = edges.iter().any(|(p, i, _, _)| p == id && *i == selected);
            sources = sources.child(
                div()
                    .h(px(36.))
                    .rounded_md()
                    .border_1()
                    .border_color(if current { skin.accent } else { skin.border })
                    .px_2()
                    .h_flex()
                    .child(div().truncate().child(name.to_owned())),
            );
        }
        for (i, c) in changes.iter().enumerate() {
            let state = if c.new.is_none() {
                "− Removed"
            } else if c.old.is_none() {
                "+ Added"
            } else {
                "~ Changed"
            };
            let versions = |e: Option<&diffz_core::lens::model::Entity>| {
                e.and_then(|e| e.fields.get("version").or(e.fields.get("versions")))
                    .cloned()
                    .unwrap_or_default()
            };
            let a = versions(c.old.as_ref());
            let b = versions(c.new.as_ref());
            let detail = if key == "workflow" {
                let needs = c
                    .item()
                    .links
                    .values()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                if needs.is_empty() {
                    state.to_owned()
                } else {
                    format!("{state} · Needs {needs}")
                }
            } else if key == "schema" {
                let count = field_changes::field_changes(c).len();
                format!(
                    "{state} · {}",
                    diffz_core::plural::count(count, "field", "fields")
                )
            } else if !a.is_empty() && !b.is_empty() {
                format!("{state}    {a} → {b}")
            } else {
                format!("{state}    {a}{b}")
            };
            targets = targets.child(
                div().h(px(54.)).justify_center().v_flex().child(
                    list_row(("lens-node", i), c.item().label.clone(), skin)
                        .current(selected == i)
                        .detail(detail)
                        .on_click(
                            cx.listener(move |a, _, _, cx| a.select_result(i, false, None, cx)),
                        ),
                ),
            );
        }
        let count = changes.len();
        let links = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for (name, i, old, new) in &edges {
                    let index = names.iter().position(|n| n == name).unwrap();
                    let y = bounds.top()
                        + bounds.size.height * ((index as f32 + 0.5) / names.len() as f32);
                    let to = bounds.top() + bounds.size.height * ((*i as f32 + 0.5) / count as f32);
                    draw_edge(
                        window,
                        bounds,
                        y,
                        to,
                        Edge {
                            old: *old,
                            new: *new,
                            active: *i == selected,
                        },
                        skin,
                    );
                }
            },
        )
        .flex_1()
        .h_full();
        let map = div()
            .h_flex()
            .items_stretch()
            .flex_shrink_0()
            .h(height)
            .when(!standalone, |el| el.child(sources).child(links))
            .child(targets);
        let mut block = div().v_flex().flex_shrink_0().gap_1().child(map);
        if key == "schema"
            && let Some(change) = changes.get(selected)
        {
            let fields = field_changes::field_changes(change);
            let remaining = fields.len().saturating_sub(32);
            for (name, before, after) in fields.into_iter().take(32) {
                let cell = |value: Option<&str>, color| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(color)
                        .child(value.unwrap_or("—").to_owned())
                };
                block = block.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(cell(Some(name), skin.text))
                        .child(cell(before, skin.negative))
                        .child("→")
                        .child(cell(after, skin.positive)),
                );
            }
            if remaining > 0 {
                block = block.child(format!("Open File to see {remaining} more field changes."));
            }
        }
        Some(block.into_any_element())
    }
}

impl Workbench {
    fn workflow_map(
        &self,
        changes: &[diffz_core::lens::model::Change],
        edges: &[(String, usize, bool, bool)],
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut ids: Vec<&str> = changes.iter().map(|c| c.item().id.as_str()).collect();
        let mut indexed = Vec::new();
        for (name, i, _, _) in edges {
            let n = ids.iter().position(|&id| id == name).unwrap_or_else(|| {
                ids.push(name);
                ids.len() - 1
            });
            indexed.push((n, *i));
        }
        let columns = layers::layers(ids.len(), &indexed)?;
        if width < columns.len() as f32 * 144. {
            return None;
        }
        let mut pos = vec![(0, 0.0); ids.len()];
        for (col, nodes) in columns.iter().enumerate() {
            for (row, &node) in nodes.iter().enumerate() {
                pos[node] = (col, (row as f32 + 0.5) / nodes.len() as f32);
            }
        }
        if indexed.iter().any(|&(a, b)| pos[a].0 + 1 != pos[b].0) {
            return None;
        }
        let skin = self.skin();
        let selected = self.lenses.selected;
        let height = px(60. * columns.iter().map(Vec::len).max()? as f32);
        let mut map = div().h_flex().items_stretch().flex_shrink_0().h(height);
        for (col, nodes) in columns.iter().enumerate() {
            if col > 0 {
                let curves: Vec<_> = indexed
                    .iter()
                    .zip(edges)
                    .filter(|((_, b), _)| pos[*b].0 == col)
                    .map(|(&(a, b), &(_, _, old, new))| {
                        (pos[a].1, pos[b].1, old, new, a == selected || b == selected)
                    })
                    .collect();
                map = map.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            for &(a, b, old, new, active) in &curves {
                                let y = bounds.top() + bounds.size.height * a;
                                let to = bounds.top() + bounds.size.height * b;
                                draw_edge(window, bounds, y, to, Edge { old, new, active }, skin);
                            }
                        },
                    )
                    .w(px(42.))
                    .h_full(),
                );
            }
            let mut column = div().v_flex().flex_1().min_w_0().justify_around();
            for &i in nodes {
                let title = ids[i].to_owned();
                if let Some(c) = changes.get(i) {
                    let detail = if c.old.is_none() {
                        "+ Added"
                    } else if c.new.is_none() {
                        "− Removed"
                    } else {
                        "~ Changed"
                    };
                    column = column.child(
                        list_row(("workflow-job", i), title, skin)
                            .detail(detail)
                            .current(selected == i)
                            .on_click(
                                cx.listener(move |a, _, _, cx| a.select_result(i, false, None, cx)),
                            ),
                    );
                } else {
                    column = column.child(
                        div()
                            .rounded_md()
                            .border_1()
                            .border_color(skin.border)
                            .p_2()
                            .truncate()
                            .child(title),
                    );
                }
            }
            map = map.child(column);
        }
        Some(map.into_any_element())
    }
}

struct Edge {
    old: bool,
    new: bool,
    active: bool,
}
fn draw_edge(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    y: Pixels,
    to: Pixels,
    edge: Edge,
    skin: crate::theme::Skin,
) {
    let x = bounds.left();
    let end = bounds.right();
    let mid = x + bounds.size.width * 0.5;
    let color = if !edge.new {
        skin.negative
    } else if !edge.old {
        skin.positive
    } else if edge.active {
        skin.accent
    } else {
        skin.muted
    };
    let mut p = PathBuilder::stroke(px(if edge.active { 2. } else { 1.2 }));
    if !edge.new {
        p = p.dash_array(&[px(4.), px(3.)]);
    }
    p.move_to(point(x, y));
    p.cubic_bezier_to(point(end - px(2.), to), point(mid, y), point(mid, to));
    p.move_to(point(end - px(7.), to - px(4.)));
    p.line_to(point(end - px(2.), to));
    p.line_to(point(end - px(7.), to + px(4.)));
    if let Ok(path) = p.build() {
        window.paint_path(path, color)
    }
}
