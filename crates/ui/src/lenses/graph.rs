use super::results::{comparison_order, entity_version};
use super::*;
use crate::design::arrow;
use diffz_core::lens::model::{Change, Entity};
use gpui_kit::base::TestTextExt as _;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone)]
struct EdgeLink {
    target: String,
    change: usize,
    old: bool,
    new: bool,
}

fn relation_label(kind: &str, key: &str, value: &str) -> String {
    match kind {
        "workflow" => value.to_owned(),
        "schema" => format!("{key} → {value}"),
        _ => value.strip_prefix("path:").unwrap_or(value).to_owned(),
    }
}

fn relation_items(change: &Change, kind: &str) -> Vec<(String, bool, bool)> {
    let mut items: BTreeMap<String, (bool, bool)> = BTreeMap::new();
    for (entity, is_new) in [(&change.old, false), (&change.new, true)] {
        if let Some(e) = entity.as_ref() {
            for (key, value) in &e.links {
                let entry = items.entry(relation_label(kind, key, value)).or_default();
                if is_new {
                    entry.1 = true
                } else {
                    entry.0 = true
                }
            }
        }
    }
    items
        .into_iter()
        .map(|(label, (old, new))| (label, old, new))
        .collect()
}

fn format_relations(items: &[(String, bool, bool)]) -> String {
    items
        .iter()
        .map(|(label, old, new)| match (old, new) {
            (true, false) => format!("−{label}"),
            (false, true) => format!("+{label}"),
            _ => label.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn schema_key_field(name: &str, value: &str) -> bool {
    name == "id"
        || name.starts_with("@@id")
        || value
            .split_whitespace()
            .any(|part| part == "@id" || part.starts_with("@id("))
}

impl Workbench {
    pub(super) fn draw_relationships(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = self.lenses.page;
        let (comparison_index, report) = if key == "dependencies" {
            let ok_count = self
                .lenses
                .comparisons
                .iter()
                .filter(|r| r.lens == key && r.result.is_ok())
                .count();
            let ok_files: HashSet<_> = self
                .lenses
                .comparisons
                .iter()
                .filter(|r| r.lens == key && r.result.is_ok())
                .map(|r| &r.file)
                .collect();
            let files = self.dependency_lockfiles();
            // Multiple reports for the same file keep the plain list fallback.
            if ok_count > 1 && ok_files.len() <= 1 {
                return None;
            }
            let active = self.lenses.dep_file.min(files.len().saturating_sub(1));
            let (comparison_index, _) = files.get(active)?;
            let report = self.lenses.comparisons.get(*comparison_index)?;
            if report.result.is_err() {
                return None;
            }
            (*comparison_index, report)
        } else {
            let mut groups = self
                .lenses
                .comparisons
                .iter()
                .enumerate()
                .filter(|(_, r)| r.lens == key);
            let (index, report) = groups.next()?;
            if groups.next().is_some() {
                return None;
            }
            (index, report)
        };
        let changes = report.result.as_ref().ok()?;
        if changes.len() > 12 || changes.is_empty() {
            return None;
        }
        let offset = self.comparison_row_offset(key, comparison_index);
        let order = comparison_order(key, changes);
        let mut names = BTreeSet::new();
        let mut edges = Vec::new();
        for (i, &change_index) in order.iter().enumerate() {
            let c = &changes[change_index];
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
                edges.push(EdgeLink {
                    target: id.clone(),
                    change: i,
                    old: left,
                    new: right,
                });
            }
        }
        let standalone = names.is_empty();
        if (standalone && key != "schema") || names.len() > 12 || edges.len() > 32 {
            return None;
        }
        if key == "workflow"
            && let Some(dag) = self.workflow_map(changes, &edges, width, offset, cx)
        {
            return Some(dag);
        }
        let skin = self.skin();
        let selected = self
            .lenses
            .selected
            .checked_sub(offset)
            .unwrap_or(usize::MAX);
        let changed_ids: BTreeSet<&str> = changes.iter().map(|c| c.item().id.as_str()).collect();
        let mut sources = div().v_flex().w(relative(0.31)).min_w_0().justify_around();
        let mut targets = div()
            .v_flex()
            .w(relative(if standalone { 1.0 } else { 0.51 }))
            .min_w_0()
            .justify_around();
        let height = px(54. * names.len().max(changes.len()) as f32);
        for id in &names {
            let name = id.strip_prefix("path:").unwrap_or(id);
            let current = edges
                .iter()
                .any(|edge| edge.target == *id && edge.change == selected);
            let also_changed = changed_ids.contains(id.as_str());
            sources = sources.child(
                div()
                    .h(px(36.))
                    .rounded_md()
                    .border_1()
                    .border_color(if current { skin.accent } else { skin.border })
                    .px_2()
                    .h_flex()
                    .gap_1()
                    .child(div().min_w_0().truncate().child(name.to_owned()))
                    .when(also_changed, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .ty(Ty::Caption)
                                .text_color(skin.muted)
                                .child("changed"),
                        )
                    }),
            );
        }
        for (i, &change_index) in order.iter().enumerate() {
            let c = &changes[change_index];
            let state = if c.new.is_none() {
                "− Removed"
            } else if c.old.is_none() {
                "+ Added"
            } else {
                "~ Changed"
            };
            let versions = |e: Option<&Entity>| {
                e.and_then(|e| {
                    e.fields
                        .get("version")
                        .or(e.fields.get("versions"))
                        .cloned()
                        .or_else(|| entity_version(e))
                })
                .unwrap_or_default()
            };
            let a = versions(c.old.as_ref());
            let b = versions(c.new.as_ref());
            let detail = if key == "workflow" {
                let needs = format_relations(&relation_items(c, key));
                if needs.is_empty() {
                    state.to_owned()
                } else {
                    format!("{state} · Needs {needs}")
                }
            } else if key == "schema" {
                let count = field_changes::field_changes(c).len();
                let mut detail = format!(
                    "{state} · {}",
                    diffz_core::plural::count(count, "field", "fields")
                );
                let relations = format_relations(&relation_items(c, key));
                if !relations.is_empty() {
                    detail.push_str(" · ");
                    detail.push_str(&relations);
                }
                detail
            } else if !a.is_empty() && !b.is_empty() {
                format!("{state}    {a} → {b}")
            } else {
                format!("{state}    {a}{b}")
            };
            let tooltip = detail.clone();
            targets = targets.child(
                div().h(px(54.)).justify_center().v_flex().child(
                    list_row(("lens-node", i), c.item().label.clone(), skin)
                        .current(selected == i)
                        .cursor(selected == i)
                        .detail(detail)
                        .tooltip(tooltip)
                        .on_click(cx.listener(move |a, _, _, cx| {
                            a.select_result(offset + i, false, None, cx)
                        })),
                ),
            );
        }
        let count = changes.len();
        // Distinct schema relations between the same pair of models share a node centre;
        // offset parallel edges so both stay visible instead of painting on top of each other.
        let mut parallel: HashMap<(&str, usize), (usize, usize)> = HashMap::new();
        for edge in &edges {
            parallel
                .entry((edge.target.as_str(), edge.change))
                .or_insert((0, 0))
                .1 += 1;
        }
        let offsets: Vec<f32> = edges
            .iter()
            .map(|edge| {
                let entry = parallel
                    .get_mut(&(edge.target.as_str(), edge.change))
                    .expect("edge counted");
                let rank = entry.0;
                entry.0 += 1;
                if entry.1 > 1 {
                    (rank as f32 - (entry.1 as f32 - 1.) * 0.5) * 6.
                } else {
                    0.
                }
            })
            .collect();
        let links = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for (edge, offset) in edges.iter().zip(&offsets) {
                    let index = names.iter().position(|n| n == &edge.target).unwrap();
                    let y = bounds.top()
                        + bounds.size.height * ((index as f32 + 0.5) / names.len() as f32)
                        + px(*offset);
                    let to = bounds.top()
                        + bounds.size.height * ((edge.change as f32 + 0.5) / count as f32)
                        + px(*offset);
                    draw_edge(
                        window,
                        bounds,
                        y,
                        to,
                        Edge {
                            old: edge.old,
                            new: edge.new,
                            active: edge.change == selected,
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
        let mut block = div()
            .id("lens-map")
            .test_support()
            .v_flex()
            .flex_shrink_0()
            .gap_1();
        if key == "dependencies" && !standalone {
            block = block.child(
                div()
                    .h_flex()
                    .ty(Ty::Caption)
                    .text_color(skin.muted)
                    .child(div().w(relative(0.31)).child("Path packages"))
                    .child(div().flex_1())
                    .child(div().w(relative(0.51)).child("Crates")),
            );
        }
        block = block.child(map);
        if key == "dependencies"
            && let Some(change) = order.get(selected).and_then(|&i| changes.get(i))
            && change.item().kind != "path"
        {
            let items = relation_items(change, key);
            let text = if items.is_empty() {
                "No path package references this crate.".to_owned()
            } else {
                format!("Used by: {}", format_relations(&items))
            };
            block = block.child(div().ty(Ty::Caption).text_color(skin.muted).child(text));
        }
        if key == "schema"
            && let Some(change) = changes.get(selected)
        {
            let fields = field_changes::field_changes(change);
            let changed: BTreeSet<&str> = fields.iter().map(|(name, _, _)| *name).collect();
            let entity = change.new.as_ref().or(change.old.as_ref());
            let keys: Vec<(&str, &str)> = entity
                .into_iter()
                .flat_map(|e| e.fields.iter())
                .filter(|(name, value)| {
                    !changed.contains(name.as_str()) && schema_key_field(name, value)
                })
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect();
            let cell = |value: Option<&str>, color| {
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(color)
                    .child(value.unwrap_or("—").to_owned())
            };
            let relations = relation_items(change, key);
            if !relations.is_empty() {
                block = block.child(
                    div()
                        .ty(Ty::Caption)
                        .text_color(skin.muted)
                        .child(format!("Relations: {}", format_relations(&relations))),
                );
            }
            for (name, value) in keys {
                let label = format!("{name} (key)");
                block = block.child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(cell(Some(&label), skin.muted))
                        .child(cell(Some(value), skin.muted))
                        .child(
                            div()
                                .ty(Ty::Caption)
                                .text_color(skin.muted)
                                .child("unchanged"),
                        ),
                );
            }
            let remaining = fields.len().saturating_sub(32);
            for (name, before, after) in fields.into_iter().take(32) {
                block = block.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(cell(Some(name), skin.text))
                        .child(cell(before, skin.negative))
                        .child(arrow(skin.muted).flex_shrink_0().test_alt_text("→"))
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
        changes: &[Change],
        edges: &[EdgeLink],
        width: f32,
        offset: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut ids: Vec<&str> = changes.iter().map(|c| c.item().id.as_str()).collect();
        let mut indexed = Vec::new();
        for edge in edges {
            let n = ids
                .iter()
                .position(|&id| id == edge.target.as_str())
                .unwrap_or_else(|| {
                    ids.push(edge.target.as_str());
                    ids.len() - 1
                });
            indexed.push((n, edge.change));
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
        let selected = self
            .lenses
            .selected
            .checked_sub(offset)
            .unwrap_or(usize::MAX);
        let height = px(60. * columns.iter().map(Vec::len).max()? as f32);
        let mut map = div().h_flex().items_stretch().flex_shrink_0().h(height);
        for (col, nodes) in columns.iter().enumerate() {
            if col > 0 {
                let curves: Vec<_> = indexed
                    .iter()
                    .zip(edges)
                    .filter(|((_, b), _)| pos[*b].0 == col)
                    .map(|(&(a, b), edge)| {
                        (
                            pos[a].1,
                            pos[b].1,
                            edge.old,
                            edge.new,
                            a == selected || b == selected,
                        )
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
                    let state = if c.old.is_none() {
                        "+ Added"
                    } else if c.new.is_none() {
                        "− Removed"
                    } else {
                        "~ Changed"
                    };
                    let needs = format_relations(&relation_items(c, "workflow"));
                    let detail = if needs.is_empty() {
                        state.to_owned()
                    } else {
                        format!("{state} · Needs {needs}")
                    };
                    let tooltip = detail.clone();
                    column = column.child(
                        list_row(("workflow-job", i), title, skin)
                            .detail(detail)
                            .tooltip(tooltip)
                            .current(selected == i)
                            .cursor(selected == i)
                            .on_click(cx.listener(move |a, _, _, cx| {
                                a.select_result(offset + i, false, None, cx)
                            })),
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
    let added = edge.new && !edge.old;
    let width = if added {
        if edge.active { 2.4 } else { 2. }
    } else if !edge.new {
        if edge.active { 1.8 } else { 1.4 }
    } else if edge.active {
        2.
    } else {
        1.
    };
    let mut p = PathBuilder::stroke(px(width));
    if !edge.new {
        p = p.dash_array(&[px(4.), px(3.)]);
    }
    p.move_to(point(x, y));
    p.cubic_bezier_to(point(end - px(2.), to), point(mid, y), point(mid, to));
    p.move_to(point(end - px(7.), to - px(4.)));
    p.line_to(point(end - px(2.), to));
    p.line_to(point(end - px(7.), to + px(4.)));
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
    if added {
        // A `+` at the curve midpoint keeps an added edge distinct without relying on colour.
        let cx = mid;
        let cy = y + (to - y) * 0.5;
        let mut mark = PathBuilder::stroke(px(1.6));
        mark.move_to(point(cx - px(3.5), cy));
        mark.line_to(point(cx + px(3.5), cy));
        mark.move_to(point(cx, cy - px(3.5)));
        mark.line_to(point(cx, cy + px(3.5)));
        if let Ok(path) = mark.build() {
            window.paint_path(path, color);
        }
    }
}
