use super::*;

/// Comparison-backed lenses whose rows are ordered independently of model order.
pub(super) fn comparison_order(
    key: &str,
    changes: &[diffz_core::lens::model::Change],
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..changes.len()).collect();
    if key == "dependencies" {
        order.sort_by_key(|&i| {
            let change = &changes[i];
            if change.item().kind == "path" {
                2
            } else if change
                .old
                .iter()
                .chain(&change.new)
                .any(|entity| !entity.links.is_empty())
            {
                0
            } else {
                1
            }
        });
    }
    order
}

pub(super) fn entity_version(entity: &diffz_core::lens::model::Entity) -> Option<String> {
    if let Some(version) = entity.fields.get("version") {
        return Some(version.clone());
    }
    let mut versions: Vec<&str> = entity
        .fields
        .keys()
        .filter_map(|key| {
            key.strip_prefix("version ")
                .map(str::trim)
                .filter(|version| !version.is_empty())
        })
        .collect();
    versions.sort_by(|a, b| {
        diffz_core::lens::dependencies::compare_version_str(a, b).then_with(|| a.cmp(b))
    });
    (!versions.is_empty()).then(|| versions.join(", "))
}

pub(super) fn entity_source(entity: &diffz_core::lens::model::Entity) -> String {
    if let Some(source) = entity.fields.get("source") {
        return source.clone();
    }
    let mut sources: Vec<&str> = Vec::new();
    for (key, value) in &entity.fields {
        if key.starts_with("version ") && !value.is_empty() && !sources.contains(&value.as_str()) {
            sources.push(value);
        }
    }
    sources.join(", ")
}

impl Workbench {
    pub(crate) fn results(&self) -> Vec<Row> {
        let key = self.lenses.page;
        let mut rows = vec![];
        let Some(a) = &self.active else { return rows };
        let s = &a.snapshot;
        let path = |id: &FileId| {
            a.stats
                .files
                .get(id)
                .map(|f| s.patch.files[f.index].display_path())
                .unwrap_or_default()
        };
        if let Some(report) = self.lens_reports.iter().find(|r| r.spec.id == key) {
            for mark in &report.marks {
                let mut fold = None;
                let mut access = None;
                let api = None;
                let mut path_title = false;
                let (title, detail, file, range) = match mark {
                    Mark::Flag(flag) => {
                        let Some(f) = s
                            .patch
                            .files
                            .iter()
                            .find(|f| f.display_path() == flag.anchor.path())
                        else {
                            continue;
                        };
                        let range = match flag.anchor {
                            Anchor::Lines {
                                side, start, end, ..
                            } => Some((side, start, end)),
                            _ => None,
                        };
                        let fact = range.and_then(|(side, line, _)| {
                            self.lenses
                                .access_facts
                                .get(&(f.id.clone(), side, line))
                                .cloned()
                        });
                        let title = fact
                            .as_ref()
                            .map(|fact| {
                                use diffz_core::lens::permissions::AccessKind;
                                match fact.kind {
                                    AccessKind::Changed => format!(
                                        "{}    {}   →   {}",
                                        fact.resource,
                                        fact.before.as_deref().unwrap_or("—"),
                                        fact.after.as_deref().unwrap_or("—")
                                    ),
                                    AccessKind::Added => format!(
                                        "{}    Added    {}",
                                        fact.resource,
                                        fact.after.as_deref().unwrap_or("—")
                                    ),
                                    AccessKind::Removed => format!(
                                        "{}    Removed    {}",
                                        fact.resource,
                                        fact.before.as_deref().unwrap_or("—")
                                    ),
                                }
                            })
                            .unwrap_or_else(|| flag.title.clone());
                        let body = flag
                            .body
                            .as_deref()
                            .unwrap_or("Check the highlighted lines.");
                        let detail = match range {
                            Some((side, _, _)) if key == "permissions" => {
                                let side = if side == Side::Left { "Old" } else { "New" };
                                format!("{} · {side} · {body}", f.display_path())
                            }
                            _ => format!("{} · {body}", f.display_path()),
                        };
                        access = fact;
                        (title, detail, f.id.clone(), range)
                    }
                    Mark::Move(from, to, len) => {
                        let p = if self.lenses.reverse { from } else { to };
                        let label = |x: &SourcePoint| {
                            format!("{}  {}–{}", path(&x.file), x.line, x.line + len - 1)
                        };
                        (
                            format!("{}   →   {}", label(from), label(to)),
                            format!(
                                "{} · {}",
                                diffz_core::plural::count(
                                    *len as usize,
                                    "line moved",
                                    "lines moved"
                                ),
                                if self.lenses.reverse {
                                    "Old lines"
                                } else {
                                    "New lines"
                                }
                            ),
                            p.file.clone(),
                            Some((p.side, p.line, p.line + len - 1)),
                        )
                    }
                    Mark::Fold(id, h, reason) => {
                        let Some(f) = s.file(id) else { continue };
                        fold = *h;
                        path_title = true;
                        let label = match reason {
                            Reason::Lockfile => "Lockfile",
                            Reason::Generated => "Generated file",
                            Reason::Whitespace => "Whitespace only",
                            Reason::Rewrapped => "Re-wrapped",
                        };
                        let range = h
                            .and_then(|i| f.hunks.get(i))
                            .and_then(|h| {
                                h.rows
                                    .iter()
                                    .find(|r| r.kind == diffz_core::patch::RowKind::Added)?
                                    .new_line()
                            })
                            .map(|n| (Side::Right, n, n));
                        (
                            f.display_path(),
                            format!(
                                "{label} · {}   +{} −{}",
                                if self.folded(id, *h) {
                                    "Folded"
                                } else {
                                    "Open"
                                },
                                f.additions(),
                                f.deletions()
                            ),
                            id.clone(),
                            range,
                        )
                    }
                    Mark::Touch(id, hits) => {
                        let Some(commits) = &s.overview.commits else {
                            continue;
                        };
                        path_title = true;
                        let detail = hits
                            .iter()
                            .map(|&i| {
                                let c = &commits.commits[i];
                                let chips = c.chips();
                                format!(
                                    "{} {} · {}",
                                    c.short_sha(),
                                    c.subject,
                                    if chips.is_empty() {
                                        "No trailer".into()
                                    } else {
                                        chips.join(", ")
                                    }
                                )
                            })
                            .collect::<Vec<_>>();
                        (path(id), detail.join("   /   "), id.clone(), None)
                    }
                };
                let tooltip = if path_title { None } else { Some(path(&file)) };
                rows.push(Row {
                    title,
                    detail,
                    file,
                    range,
                    fold,
                    access,
                    api,
                    path: path_title,
                    tooltip,
                    error: false,
                });
            }
        }
        for report in self.lenses.comparisons.iter().filter(|r| r.lens == key) {
            let file = report.file.clone();
            let changes = match &report.result {
                Err(e) => {
                    rows.push(Row {
                        title: path(&file),
                        detail: e.clone(),
                        file,
                        range: None,
                        fold: None,
                        access: None,
                        api: None,
                        path: true,
                        tooltip: None,
                        error: true,
                    });
                    continue;
                }
                Ok(v) => v,
            };
            let order = comparison_order(key, changes);
            for i in order {
                let c = &changes[i];
                let e = c.item();
                let label = if c.old.is_none() {
                    "+ Added"
                } else if c.new.is_none() {
                    "− Removed"
                } else {
                    "~ Changed"
                };
                let values = |o: Option<&diffz_core::lens::model::Entity>| {
                    o.map(|e| {
                        if key == "dependencies"
                            && !e.fields.contains_key("version")
                            && e.fields.keys().any(|key| key.starts_with("version "))
                        {
                            let mut parts = Vec::new();
                            if let Some(version) = entity_version(e) {
                                parts.push(version);
                            }
                            let source = entity_source(e);
                            if !source.is_empty() {
                                parts.push(source);
                            }
                            return parts.join(" · ");
                        }
                        e.fields
                            .iter()
                            .map(|(name, v)| {
                                if key == "schema" {
                                    format!("{name} {v}")
                                } else {
                                    v.clone()
                                }
                            })
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .unwrap_or_else(|| "—".into())
                };
                let old = values(c.old.as_ref());
                let new = values(c.new.as_ref());
                let mut links = vec![];
                for (k, v) in &e.links {
                    let sign = if c.old.as_ref().is_none_or(|o| o.links.get(k) != Some(v)) {
                        "+"
                    } else if c.new.is_none() {
                        "−"
                    } else {
                        ""
                    };
                    links.push(format!("{sign}{}", v.strip_prefix("path:").unwrap_or(v)));
                }
                if let (Some(l), Some(r)) = (&c.old, &c.new) {
                    for (k, v) in &l.links {
                        if r.links.get(k) != Some(v) {
                            links.push(format!("−{}", v.strip_prefix("path:").unwrap_or(v)));
                        }
                    }
                }
                let refs = links.join(", ");
                let title = if !self.lenses.tables.contains(key) && !links.is_empty() {
                    format!("{refs}    →    {}    {label}", e.label)
                } else {
                    format!("{label}    {}    {refs}", e.label)
                };
                let (detail, api) = if key == "api" {
                    let signature = |e: Option<&diffz_core::lens::model::Entity>| {
                        e.and_then(|e| e.fields.get("signature")).cloned()
                    };
                    let old_sig = signature(c.old.as_ref());
                    let new_sig = signature(c.new.as_ref());
                    (
                        format!(
                            "{}   →   {}",
                            old_sig.as_deref().unwrap_or("—"),
                            new_sig.as_deref().unwrap_or("—")
                        ),
                        Some((old_sig, new_sig)),
                    )
                } else {
                    (format!("{}   ·   {old}   →   {new}", path(&file)), None)
                };
                rows.push(Row {
                    title,
                    detail,
                    file: file.clone(),
                    range: Some((c.side, c.line, c.end)),
                    fold: None,
                    access: None,
                    api,
                    path: false,
                    tooltip: Some(path(&file)),
                    error: false,
                });
            }
        }
        rows
    }
    pub(crate) fn select_result(
        &mut self,
        i: usize,
        show: bool,
        w: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.lenses.selected = i;
        let rows = self.results();
        self.sync_dependency_lockfile(&rows, i);
        if !show && i < rows.len() {
            self.reveal_lens_row(i, rows.len());
        }
        let Some(row) = rows.get(i).cloned() else {
            return;
        };
        let Some(a) = &self.active else { return };
        let Some(f) = a.snapshot.file(&row.file) else {
            return;
        };
        let mut exact = false;
        let point = row.range.and_then(|(side, n, end)| {
            exact = f.eligible(side, n, end);
            let line = if exact {
                n
            } else {
                f.hunks
                    .iter()
                    .flat_map(|h| h.rows.iter())
                    .filter_map(|r| r.number(side))
                    .min_by_key(|l| l.abs_diff(n))?
            };
            Some(SourcePoint {
                snapshot: a.snapshot.id.clone(),
                file: row.file.clone(),
                side,
                line,
                byte_column: 0,
            })
        });
        let has_point = point.is_some();
        if show || self.lenses.page != "noise" {
            if self.lenses.page != "noise" {
                self.expand_all_in_file(&row.file);
            } else {
                self.lenses.expanded.insert((row.file.clone(), None));
            }
        }
        if show {
            if self.lenses.open {
                self.lenses.save_for_return(&rows);
            }
            self.expand(&row.file, row.fold);
            self.lenses.open = false;
        }
        self.select_file(row.file.clone(), cx);
        if let Some(p) = point
            && let Some(v) = &self.viewport
            && !self.folded(&row.file, row.fold)
        {
            let mut v = v.borrow_mut();
            v.reveal(p.clone());
            if exact {
                let mut end = p.clone();
                end.line = row.range.unwrap().2;
                v.selection = Some(SourceSelection { start: p, end });
            }
        }
        if !exact && let Some((_, line, _)) = row.range {
            self.status = if has_point {
                format!("Line {line} is not in the diff; showing the nearest hunk.")
            } else {
                format!("Line {line} is not in the diff (no hunk on this side).")
            };
        }
        if let Some(w) = w {
            self.diff_focus.focus(w, cx);
        }
        cx.notify();
    }
}
impl Workbench {
    pub(super) fn lens_finding(&self, key: &str, summary: String) -> (String, String) {
        let Some(active) = &self.active else {
            return (summary, String::new());
        };
        let snapshot = &active.snapshot;
        let name = |id: &FileId| {
            snapshot
                .file(id)
                .map(|f| f.display_path())
                .unwrap_or_default()
        };
        if let Some(report) = self.lens_reports.iter().find(|r| r.spec.id == key) {
            match report.marks.first() {
                Some(Mark::Flag(flag)) => {
                    if let Anchor::Lines {
                        path,
                        side: Side::Right,
                        start,
                        end,
                    } = &flag.anchor
                        && start == end
                        && let Some(file) = snapshot
                            .patch
                            .files
                            .iter()
                            .find(|f| f.display_path() == *path)
                        && let Some((resource, old, new)) =
                            diffz_core::lens::permissions::access_change(file, *start)
                    {
                        return (
                            format!("Workflow requests {new} access to {resource}"),
                            format!("{path}  ·  {old} → {new}  ·  line {start}"),
                        );
                    }
                    return (flag.title.clone(), flag.anchor.path().to_owned());
                }
                Some(Mark::Move(from, to, _)) => {
                    return (
                        summary,
                        format!("{}  →  {}", name(&from.file), name(&to.file)),
                    );
                }
                Some(Mark::Fold(..)) => {
                    return (
                        summary,
                        report
                            .marks
                            .iter()
                            .filter_map(|m| match m {
                                Mark::Fold(id, ..) => Some(name(id)),
                                _ => None,
                            })
                            .take(3)
                            .collect::<Vec<_>>()
                            .join("   ·   "),
                    );
                }
                Some(Mark::Touch(..)) => {
                    return (summary, "Inspect the commits that touched each file".into());
                }
                _ => return (summary, report.limits.last().cloned().unwrap_or_default()),
            }
        }
        let mut facts = Vec::new();
        let mut file = String::new();
        for c in self.lenses.comparisons.iter().filter(|c| c.lens == key) {
            if file.is_empty() {
                file = name(&c.file)
            }
            let Ok(changes) = &c.result else {
                return (summary, name(&c.file));
            };
            for change in changes.iter().take(3) {
                let state = if change.old.is_none() {
                    "added"
                } else if change.new.is_none() {
                    "removed"
                } else {
                    "changed"
                };
                facts.push(format!("{} {state}", change.item().label));
            }
        }
        if facts.is_empty() {
            (summary, file)
        } else {
            (facts.join(", "), file)
        }
    }
}
