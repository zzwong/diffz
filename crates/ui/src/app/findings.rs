//! Local reports live only as long as the comparison that validated them.
use super::*;
use crate::review_panels::ContextKind;
use diffz_core::{
    anchor::ViewportAnchor,
    annotation::{Anchor, Annotation, Severity},
    findings::Report,
};

#[derive(Default)]
pub(crate) struct ReportState {
    pub loaded: Option<Report>,
    pub markers: Vec<Annotation>,
    pub error: Option<String>,
    requested: Option<PathBuf>,
    pub task: Option<Task<()>>,
    pub selected: usize,
    origin: Option<Origin>,
}

struct Origin {
    file: FileId,
    anchor: Option<ViewportAnchor>,
    selection: Option<SourceSelection>,
    search: Option<SourceSelection>,
    rich_scroll: Option<(usize, Pixels)>,
    target: FileId,
}

impl ReportState {
    pub fn path_changed(&mut self, path: &str) {
        if self
            .requested
            .as_ref()
            .is_some_and(|p| p != std::path::Path::new(path))
        {
            self.cancel_load();
        }
    }

    pub fn cancel_load(&mut self) {
        self.requested = None;
        self.task = None;
        self.error = None;
    }

    pub fn unplaced(&self) -> usize {
        self.loaded
            .as_ref()
            .map_or(0, |r| r.findings.len() - self.markers.len())
    }

    fn install(&mut self, report: Report) {
        self.markers = report
            .findings
            .iter()
            .filter_map(|f| {
                let t = f.target.as_ref()?;
                Some(Annotation {
                    anchor: Anchor::Lines {
                        path: t.path.clone(),
                        side: t.side,
                        start: t.start,
                        end: t.end,
                    },
                    severity: Severity::Info,
                    title: f.title.clone(),
                    body: Some(f.explanation.clone()),
                    source: format!("Report · {}", report.tool),
                })
            })
            .collect();
        self.selected = 0;
        self.loaded = Some(report);
    }
}

impl Workbench {
    pub(crate) fn supports_reports(&self) -> bool {
        !self.showing_home
            && !self.scoped()
            && self.active.as_ref().is_some_and(|a| {
                a.snapshot.remote.is_none()
                    && a.snapshot
                        .local
                        .as_ref()
                        .is_some_and(|l| l.capture == LocalCapture::Compare)
            })
    }

    pub(crate) fn load_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::Findings || !self.supports_reports() || self.report.task.is_some() {
            return;
        }
        let path = PathBuf::from(self.report_input.read(cx).value().trim());
        self.report.requested = Some(path.clone());
        if !path.is_absolute() {
            self.report.error = Some("Enter the absolute path to a JSON report.".into());
            cx.notify();
            return;
        }
        let Some(active) = &self.active else { return };
        let snapshot = active.snapshot.clone();
        let id = snapshot.id.clone();
        let generation = self.open_generation;
        let services = self.services.clone();
        self.report.error = None;
        self.report.task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { services.check_findings_report(&snapshot, &path) })
                .await;
            let _ = this.update_in(cx, |app, w, c| {
                app.report.task = None;
                if app.panel != Panel::Findings
                    || app.open_generation != generation
                    || app.active.as_ref().is_none_or(|a| a.snapshot.id != id)
                {
                    c.notify();
                    return;
                }
                match result {
                    Err(e) => app.report.error = Some(e.message),
                    Ok(report) => {
                        app.set_panel(Panel::None);
                        app.return_focus = None;
                        app.report.install(report);
                        app.reset_report_scroll();
                        app.merge_annotations();
                        app.inspector_visible = true;
                        app.choose_kind(ContextKind::Annotations, w, c);
                        app.focus_report_action(w, c);
                    }
                }
                c.notify();
            });
        }));
        cx.notify();
    }

    pub(crate) fn focus_report_action(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .report
            .loaded
            .as_ref()
            .and_then(|r| r.findings.get(self.report.selected))
            .is_some_and(|f| f.target.is_some())
        {
            self.report_jump_focus.focus(w, cx);
        } else {
            self.context_selector.focus(w, cx);
        }
    }

    pub(crate) fn can_return_from_report(&self) -> bool {
        self.report.origin.is_some() && self.supports_reports()
    }

    pub(crate) fn at_report_target(&self) -> bool {
        self.report.origin.as_ref().is_some_and(|o| {
            self.viewport
                .as_ref()
                .is_some_and(|v| v.borrow().file == o.target)
        })
    }

    pub(crate) fn jump_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.supports_reports() {
            return;
        }
        let Some(target) = self
            .report
            .loaded
            .as_ref()
            .and_then(|r| r.findings.get(self.report.selected))
            .and_then(|f| f.target.as_ref())
        else {
            return;
        };
        let Some(active) = &self.active else { return };
        let Some(file) = active
            .snapshot
            .patch
            .files
            .iter()
            .find(|f| f.display_path() == target.path)
        else {
            return;
        };
        let point = SourcePoint {
            snapshot: active.snapshot.id.clone(),
            file: file.id.clone(),
            side: target.side,
            line: target.start,
            byte_column: 0,
        };
        let end = target.end;
        if let Some(o) = &mut self.report.origin {
            o.target = file.id.clone();
        } else if let Some(v) = &self.viewport {
            let v = v.borrow();
            self.report.origin =
                Some(Origin {
                    file: v.file.clone(),
                    anchor: v.anchor.clone(),
                    selection: v.selection.clone(),
                    search: v.active_search.clone(),
                    rich_scroll: self.rich_cache.as_ref().filter(|_| self.rich_active()).map(
                        |cache| {
                            let top = cache.list.logical_scroll_top();
                            (top.item_ix, top.offset_in_item)
                        },
                    ),
                    target: file.id.clone(),
                });
        }
        if self.floating_inspector(window) {
            self.inspector_visible = false;
        }
        self.focus_point(point.clone(), window, cx);
        if let Some(v) = &self.viewport {
            v.borrow_mut().select_linked_lines(point, end);
        }
        cx.notify();
    }

    pub(crate) fn return_from_report(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_return_from_report() {
            return;
        }
        let Some(origin) = self.report.origin.take() else {
            return;
        };
        self.select_file(origin.file, cx);
        if let Some(v) = &self.viewport {
            let mut v = v.borrow_mut();
            v.anchor = origin.anchor;
            v.selection = origin.selection;
            v.active_search = origin.search;
        }
        if let Some((item_ix, offset_in_item)) = origin.rich_scroll
            && self.rich_active()
            && let Some((cache, _, _)) = self.prepare_rich_view()
        {
            let mut top = cache.list.logical_scroll_top();
            top.item_ix = item_ix;
            top.offset_in_item = offset_in_item;
            cache.list.scroll_to(top);
        }
        self.diff_focus.focus(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests;
