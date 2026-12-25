use super::results::{comparison_order, entity_version};
use super::*;
use crate::design::{CONTROL_HEIGHT, SCHEMA_MAP_MIN_WIDTH, SPACE_4, SPACE_8, arrow};
use crate::theme::{Ground, Ink, Skin as ThemeSkin, Tone};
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

#[derive(Clone)]
struct LinkEntry {
    key: String,
    value: String,
    old: bool,
    new: bool,
    target: (Side, u32, u32),
}

impl LinkEntry {
    fn state(&self) -> &'static str {
        match (self.old, self.new) {
            (true, false) => "Removed",
            (false, true) => "Added",
            _ => "Unchanged",
        }
    }
}

fn line_label(side: Side, line: u32) -> String {
    format!("{} {line}", if side == Side::Left { "Old" } else { "New" })
}

fn link_entries(change: &Change) -> Vec<LinkEntry> {
    let mut state: BTreeMap<(String, String), (bool, bool)> = BTreeMap::new();
    for (entity, is_new) in [(&change.old, false), (&change.new, true)] {
        let Some(entity) = entity.as_ref() else {
            continue;
        };
        for (key, value) in &entity.links {
            let entry = state
                .entry((key.clone(), value.clone()))
                .or_insert((false, false));
            if is_new {
                entry.1 = true;
            } else {
                entry.0 = true;
            }
        }
    }
    state
        .into_iter()
        .map(|((key, value), (old, new))| {
            let target = if old && !new {
                let line = change
                    .old
                    .as_ref()
                    .and_then(|entity| entity.evidence.get(&key))
                    .copied()
                    .unwrap_or_else(|| {
                        change
                            .old
                            .as_ref()
                            .map(|entity| entity.line)
                            .unwrap_or(change.line)
                    });
                (Side::Left, line, line)
            } else if new && !old {
                let line = change
                    .new
                    .as_ref()
                    .and_then(|entity| entity.evidence.get(&key))
                    .copied()
                    .unwrap_or_else(|| {
                        change
                            .new
                            .as_ref()
                            .map(|entity| entity.line)
                            .unwrap_or(change.line)
                    });
                (Side::Right, line, line)
            } else if let Some(line) = change
                .new
                .as_ref()
                .and_then(|entity| entity.evidence.get(&key))
                .copied()
            {
                (Side::Right, line, line)
            } else if let Some(line) = change
                .old
                .as_ref()
                .and_then(|entity| entity.evidence.get(&key))
                .copied()
            {
                (Side::Left, line, line)
            } else {
                (change.side, change.line, change.end)
            };
            LinkEntry {
                key,
                value,
                old,
                new,
                target,
            }
        })
        .collect()
}

fn schema_field_target(change: &Change, name: &str, after: Option<&str>) -> (Side, u32, u32) {
    if after.is_none()
        && let Some(old) = change.old.as_ref()
    {
        let line = old.evidence.get(name).copied().unwrap_or(old.line);
        return (Side::Left, line, line);
    }
    if let Some(new) = change.new.as_ref() {
        let line = new
            .evidence
            .get(name)
            .copied()
            .or_else(|| {
                change
                    .old
                    .as_ref()
                    .and_then(|old| old.evidence.get(name))
                    .copied()
            })
            .unwrap_or(new.line);
        return (Side::Right, line, line);
    }
    (change.side, change.line, change.end)
}

struct LinkView<'a> {
    from: &'a str,
    to: &'a str,
    state: &'static str,
    detail: String,
    selected: bool,
}

fn clickable_link(
    id: impl Into<ElementId>,
    view: LinkView<'_>,
    skin: ThemeSkin,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let fill = if view.selected {
        skin.tint(Tone::Accent, Ground::Surface)
    } else {
        skin.control(Ground::Surface)
    };
    let hover_fill = if view.selected {
        skin.tint_hover(Tone::Accent, Ground::Surface)
    } else {
        skin.control_hover(Ground::Surface)
    };
    let ink = skin.ink(Ink::Text, fill);
    let muted = skin.ink(Ink::Muted, fill);
    div()
        .id(id)
        .test_support()
        .role(gpui_kit::Role::Button)
        .aria_label(format!("{} {} {}", view.from, view.to, view.state))
        .aria_description(view.detail)
        .h_flex()
        .items_center()
        .gap(SPACE_4)
        .h(CONTROL_HEIGHT)
        .px(SPACE_8)
        .rounded(RADIUS_MD)
        .border_1()
        .border_color(if view.selected {
            skin.accent
        } else {
            skin.border
        })
        .bg(fill)
        .ty(Ty::Control)
        .text_color(ink)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_fill))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(on_click)
        .child(div().text_color(ink).child(view.from.to_owned()))
        .child(arrow(muted).flex_shrink_0().test_alt_text("→"))
        .child(div().text_color(ink).child(view.to.to_owned()))
        .child(div().ty(Ty::Caption).text_color(muted).child(view.state))
        .into_any_element()
}

/// Spread edges sharing an endpoint around that node's center so fan-in and fan-out curves
/// stay distinct. Source edges order by target, target edges by source, keeping curves untangled.
fn edge_endpoint_offsets(names: &BTreeSet<String>, edges: &[EdgeLink]) -> (Vec<f32>, Vec<f32>) {
    let sources: Vec<usize> = edges
        .iter()
        .map(|edge| {
            names
                .iter()
                .position(|name| name == &edge.target)
                .expect("edge target in names")
        })
        .collect();
    let mut from: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut into: HashMap<usize, Vec<usize>> = HashMap::new();
    for (edge_idx, edge) in edges.iter().enumerate() {
        from.entry(sources[edge_idx]).or_default().push(edge_idx);
        into.entry(edge.change).or_default().push(edge_idx);
    }
    fn spread<F>(
        groups: HashMap<usize, Vec<usize>>,
        len: usize,
        step: f32,
        max_total: f32,
        key: F,
    ) -> Vec<f32>
    where
        F: Fn(usize) -> (usize, usize),
    {
        let mut offsets = vec![0.0; len];
        for mut group in groups.into_values() {
            group.sort_by_key(|&edge_idx| key(edge_idx));
            let count = group.len();
            if count <= 1 {
                continue;
            }
            let step = step.min(max_total / (count - 1) as f32);
            let center = (count - 1) as f32 * 0.5;
            for (rank, edge_idx) in group.into_iter().enumerate() {
                offsets[edge_idx] = (rank as f32 - center) * step;
            }
        }
        offsets
    }
    let source_offsets = spread(from, edges.len(), 5.0, 18.0, |edge_idx| {
        (edges[edge_idx].change, edge_idx)
    });
    let target_offsets = spread(into, edges.len(), 6.0, 24.0, |edge_idx| {
        (sources[edge_idx], edge_idx)
    });
    (source_offsets, target_offsets)
}

impl Workbench {
    pub(super) fn draw_relationships(
        &self,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = self.lenses.page;
        if key == "schema" && width < f32::from(SCHEMA_MAP_MIN_WIDTH) {
            return None;
        }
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
        } else if matches!(key, "workflow" | "schema") {
            let ok_count = self
                .lenses
                .comparisons
                .iter()
                .filter(|r| r.lens == key && r.result.is_ok())
                .count();
            let files = self.comparison_files(key);
            if files.is_empty() {
                return None;
            }
            // Multiple reports for the same file keep the plain list fallback.
            if ok_count > 1 && files.len() <= 1 {
                return None;
            }
            let requested = if key == "workflow" {
                self.lenses.workflow_file
            } else {
                self.lenses.schema_file
            };
            let active = requested.min(files.len() - 1);
            let (index, _) = files.get(active)?;
            let report = self.lenses.comparisons.get(*index)?;
            if report.result.is_err() {
                return None;
            }
            (*index, report)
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
            let fill = if current {
                skin.tint(Tone::Accent, Ground::Surface)
            } else {
                skin.ground(Ground::Surface)
            };
            sources = sources.child(
                div()
                    .h(px(36.))
                    .rounded(RADIUS_MD)
                    .border_1()
                    .border_color(if current { skin.accent } else { skin.border })
                    .bg(fill)
                    .text_color(skin.ink(Ink::Text, fill))
                    .px(SPACE_8)
                    .h_flex()
                    .gap(SPACE_4)
                    .child(div().min_w_0().truncate().child(name.to_owned()))
                    .when(also_changed, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .ty(Ty::Caption)
                                .text_color(skin.ink(Ink::Muted, fill))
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
                        .selected_in(selected == i, &self.lenses.focus_handle(cx))
                        .detail(detail)
                        .tooltip(tooltip)
                        .on_click(cx.listener(move |a, _, _, cx| {
                            a.select_result(offset + i, false, None, cx)
                        })),
                ),
            );
        }
        let count = changes.len();
        let (source_offsets, target_offsets) = edge_endpoint_offsets(&names, &edges);
        let links = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                for ((edge, source_offset), target_offset) in
                    edges.iter().zip(&source_offsets).zip(&target_offsets)
                {
                    let index = names.iter().position(|n| n == &edge.target).unwrap();
                    let y = bounds.top()
                        + bounds.size.height * ((index as f32 + 0.5) / names.len() as f32)
                        + px(*source_offset);
                    let to = bounds.top()
                        + bounds.size.height * ((edge.change as f32 + 0.5) / count as f32)
                        + px(*target_offset);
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
            .gap(SPACE_4);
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
        Some(block.into_any_element())
    }
}

impl Workbench {
    pub(super) fn workflow_links(
        &self,
        skin: crate::theme::Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let selected = self.selected_change("workflow")?;
        let entries = link_entries(selected.change);
        if entries.is_empty() {
            return None;
        }
        let job = selected.change.item().id.clone();
        let row_index = selected.row;
        let mut block = div()
            .id("workflow-links")
            .test_support()
            .v_flex()
            .gap(SPACE_4);
        for (index, entry) in entries.into_iter().enumerate() {
            let state = entry.state();
            let (side, line, end) = entry.target;
            let label = format!("{} {job}", entry.value);
            let current = self
                .lenses
                .workflow_target
                .as_ref()
                .is_some_and(|(s, l, _, name)| *s == side && *l == line && name == &label);
            let detail = format!("{state} · {}", line_label(side, line));
            let target = (side, line, end, label);
            let value = entry.value.clone();
            block = block.child(clickable_link(
                ("workflow-link", index),
                LinkView {
                    from: &value,
                    to: &job,
                    state,
                    detail,
                    selected: current,
                },
                skin,
                cx.listener(move |a, _, _, cx| {
                    a.select_workflow_link(row_index, target.clone(), cx)
                }),
            ));
        }
        Some(block.into_any_element())
    }

    pub(super) fn schema_detail(
        &self,
        skin: crate::theme::Skin,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let selected = self.selected_change("schema")?;
        let change = selected.change;
        let row_index = selected.row;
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
        let mut block = div()
            .id("schema-detail")
            .test_support()
            .v_flex()
            .gap(SPACE_4)
            .flex_shrink_0();
        let relations = link_entries(change);
        if !relations.is_empty() {
            block = block.child(
                div()
                    .ty(Ty::Caption)
                    .text_color(skin.muted)
                    .child("Relations"),
            );
            for (index, relation) in relations.into_iter().enumerate() {
                let state = relation.state();
                let (side, line, end) = relation.target;
                let label = format!("{} {}", relation.key, relation.value);
                let current = self
                    .lenses
                    .schema_target
                    .as_ref()
                    .is_some_and(|(s, l, _, name)| *s == side && *l == line && name == &label);
                let detail = format!("{state} · {}", line_label(side, line));
                let target = (side, line, end, label);
                let key = relation.key.clone();
                let value = relation.value.clone();
                block = block.child(clickable_link(
                    ("schema-relation", index),
                    LinkView {
                        from: &key,
                        to: &value,
                        state,
                        detail,
                        selected: current,
                    },
                    skin,
                    cx.listener(move |a, _, _, cx| {
                        a.select_schema_target(row_index, target.clone(), cx)
                    }),
                ));
            }
        }
        let key_fill = skin.ground(Ground::Surface);
        let key_muted = skin.ink(Ink::Muted, key_fill);
        for (name, value) in keys {
            let label = format!("{name} (key)");
            block = block.child(
                div()
                    .h_flex()
                    .gap(SPACE_8)
                    .px(SPACE_2)
                    .py(SPACE_2)
                    .child(cell(Some(&label), key_muted))
                    .child(cell(Some(value), key_muted))
                    .child(
                        div()
                            .ty(Ty::Caption)
                            .text_color(key_muted)
                            .child("unchanged"),
                    ),
            );
        }
        let remaining = fields.len().saturating_sub(32);
        for (index, (name, before, after)) in fields.into_iter().take(32).enumerate() {
            let (side, line, end) = schema_field_target(change, name, after);
            let current = self
                .lenses
                .schema_target
                .as_ref()
                .is_some_and(|(s, l, _, target)| *s == side && *l == line && target == name);
            let fill = if current {
                skin.tint(Tone::Accent, Ground::Surface)
            } else {
                skin.ground(Ground::Surface)
            };
            let hover = skin.control_hover(Ground::Surface);
            let text = skin.ink(Ink::Text, fill);
            let muted = skin.ink(Ink::Muted, fill);
            let negative = skin.tone_ink(Tone::Danger, fill);
            let positive = skin.tone_ink(Tone::Ok, fill);
            let label = format!(
                "{name}: {} to {}",
                before.unwrap_or("—"),
                after.unwrap_or("—")
            );
            let detail = line_label(side, line);
            let target = (side, line, end, name.to_string());
            let row = div()
                .id(("schema-field", index))
                .test_support()
                .role(gpui_kit::Role::Button)
                .aria_label(label)
                .aria_description(detail)
                .h_flex()
                .items_center()
                .gap(SPACE_8)
                .px(SPACE_2)
                .py(SPACE_2)
                .rounded(RADIUS_MD)
                .cursor_pointer()
                .text_color(text)
                .when(current, |d| d.bg(fill).border_1().border_color(skin.accent))
                .when(!current, |d| d.hover(move |s| s.bg(hover)))
                .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                .on_click(cx.listener(move |a, _, _, cx| {
                    a.select_schema_target(row_index, target.clone(), cx)
                }))
                .child(cell(Some(name), text))
                .child(cell(before, negative))
                .child(arrow(muted).flex_shrink_0().test_alt_text("→"))
                .child(cell(after, positive));
            block = block.child(row);
        }
        if remaining > 0 {
            block = block.child(format!("Open File to see {remaining} more field changes."));
        }
        Some(block.into_any_element())
    }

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
                            .selected_in(selected == i, &self.lenses.focus_handle(cx))
                            .on_click(cx.listener(move |a, _, _, cx| {
                                a.select_result(offset + i, false, None, cx)
                            })),
                    );
                } else {
                    column = column.child(
                        div()
                            .rounded(RADIUS_MD)
                            .border_1()
                            .border_color(skin.border)
                            .p(SPACE_8)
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

#[cfg(test)]
mod tests {
    use super::{EdgeLink, edge_endpoint_offsets};
    use std::collections::BTreeSet;

    fn edge(target: &str, change: usize, old: bool, new: bool) -> EdgeLink {
        EdgeLink {
            target: target.into(),
            change,
            old,
            new,
        }
    }

    #[test]
    fn edge_endpoint_offsets_fan_in_fan_out_and_parallel_edges() {
        let names = BTreeSet::from(["a".to_string(), "b".to_string()]);

        // Two sources into one target split the target anchor in source order.
        let fan_in = [edge("a", 0, true, true), edge("b", 0, true, true)];
        let (source, target) = edge_endpoint_offsets(&names, &fan_in);
        assert_eq!(source, vec![0.0, 0.0]);
        assert!(target[0] < target[1], "{target:?}");

        // One source to two targets splits the source anchor in target order.
        let one_source = BTreeSet::from(["a".to_string()]);
        let fan_out = [edge("a", 0, true, true), edge("a", 1, true, true)];
        let (source, target) = edge_endpoint_offsets(&one_source, &fan_out);
        assert!(source[0] < source[1], "{source:?}");
        assert_eq!(target, vec![0.0, 0.0]);

        // Parallel edges between the same pair stay distinct at both endpoints.
        let parallel = [edge("a", 0, true, true), edge("a", 0, true, false)];
        let (source, target) = edge_endpoint_offsets(&one_source, &parallel);
        assert!(source[0] < source[1], "{source:?}");
        assert!(target[0] < target[1], "{target:?}");
    }
}
