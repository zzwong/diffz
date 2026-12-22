//! Scope never installs a review. Only the renderer and reader navigation can
//! see the projection; saves, source transitions and editors own Everything.
use super::*;
use diffz_core::scope::*;
mod picker;

// Keep a stable file column without changing the installed panel widths.
pub(crate) const FILES_WIDTH: f32 = 280.;

#[derive(Default)]
pub(crate) struct ScopeState {
    pub display: Option<Projection>,
    opener: Option<FocusHandle>,
    picker: picker::Picker,
    // A refresh can replace reviewer or route evidence without changing the ID.
    installed: std::sync::Weak<Snapshot>,
    generation: u64,
    cancel: Cancellation,
    pub writing: bool,
}

impl ScopeState {
    pub fn interrupt(&self) {
        self.picker.interrupt();
    }

    pub fn dismiss(&mut self) {
        self.cancel.cancel();
        self.generation += 1;
        self.picker = Default::default();
    }
}

impl Drop for ScopeState {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(crate) struct Projection {
    pub stats: Rc<PatchStats>,
    pub snapshot: Arc<Snapshot>,
    pub choice: ReviewScope,
    pub from: Oid,
    pub to: Oid,
    viewport: Option<Rc<RefCell<Viewport>>>,
    pub browser: FileBrowserState,
    pub filter: Entity<InputState>,
    pub find: Entity<InputState>,
    pub finding: bool,
    pub hits: Vec<presentation::SearchHit>,
    pub index: usize,
    pub files: bool,
    pub split: bool,
    pub status: String,
    pub(super) highlight_cancel: Arc<std::sync::atomic::AtomicUsize>,
    _subscriptions: [Subscription; 2],
}

impl Drop for Projection {
    fn drop(&mut self) {
        self.highlight_cancel
            .store(1, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Projection {
    pub fn label(&self) -> &'static str {
        match self.choice {
            ReviewScope::Since(_) => "Since Last Review",
            _ => "Commit Range",
        }
    }

    pub fn rebuild(&mut self, cx: &App) {
        let files = &self.snapshot.patch.files;
        self.browser.rebuild(
            files
                .iter()
                .map(|f| (f.id.clone(), f.display_path()))
                .collect(),
            files
                .iter()
                .filter_map(|f| Some((f.id.clone(), f.moved_from()?.display())))
                .collect(),
            &self.filter.read(cx).value().to_lowercase(),
        );
    }
}

pub(crate) fn short(oid: &Oid) -> &str {
    &oid.as_str()[..10]
}

pub(crate) fn github_pr(snapshot: &Snapshot) -> bool {
    snapshot
        .remote
        .as_ref()
        .is_some_and(|t| t.provider.is_github() && t.compare.is_none() && t.entire.is_none())
}

pub(crate) fn local_compare(snapshot: &Snapshot) -> bool {
    snapshot.remote.is_none()
        && snapshot
            .local
            .as_ref()
            .is_some_and(|r| r.capture == LocalCapture::Compare)
}

pub(crate) fn source(snapshot: &Snapshot) -> String {
    if let Some(r) = &snapshot.remote {
        let repo = &r.repository;
        format!("{}/{}/{} #{}", repo.host, repo.owner, repo.name, r.pr)
    } else if let Some(local) = &snapshot.local {
        local.root.display().to_string()
    } else {
        snapshot.title.clone()
    }
}

enum Request {
    Options,
    Compare(ReviewScope, Oid),
    Local(LocalAction),
}

enum Response {
    Options(ScopeResult<ScopeOptions>),
    Compared(ReviewScope, Oid, Oid, Arc<Snapshot>),
    Hidden(Arc<LocalDisclosure>, ScopeOptions),
}

impl Request {
    fn read(
        self,
        services: &dyn WorkbenchServices,
        full: &Snapshot,
        cancel: Cancellation,
    ) -> ScopeResult<Response> {
        match self {
            Self::Options => Ok(Response::Options(services.scope_options(full, cancel))),
            Self::Local(action) => {
                let outcome = services.try_local_review(full, action, cancel.clone())?;
                let options = services.scope_options(full, cancel);
                match outcome {
                    LocalOutcome::Saved => Ok(Response::Options(options)),
                    LocalOutcome::Refused(evidence) => {
                        let options = options?;
                        let local = options.local.as_ref().ok_or(Unavailable::Changed)?;
                        if full.id != evidence.source
                            || options.base != evidence.base
                            || options.head != evidence.head
                            || local.root != evidence.root
                            || local.linked != evidence.expected
                            || evidence.changes.is_empty()
                        {
                            return Err(Unavailable::Stale);
                        }
                        Ok(Response::Hidden(evidence, options))
                    }
                }
            }
            Self::Compare(choice, head) => {
                let result = services
                    .compare_scope(full, choice.clone(), cancel)?
                    .ok_or(Unavailable::Unverified)?;
                let pins_match = match &choice {
                    ReviewScope::Everything => false,
                    ReviewScope::Range { from, to } => {
                        result.completion.is_none() && from == &result.from && to == &result.to
                    }
                    ReviewScope::Since(tip) => {
                        result.completion.as_ref() == Some(tip)
                            && tip.head == result.from
                            && head == result.to
                    }
                };
                if result.source != full.id || !pins_match {
                    return Err(Unavailable::Changed);
                }
                // Viewport and source selection need an identity. Give the patch
                // its own namespace and no provider, repository or threads.
                let origin = format!(
                    "scope:{}:{}:{}",
                    full.id.0,
                    result.from.as_str(),
                    result.to.as_str()
                );
                let snapshot = Snapshot::with_origin(
                    String::new(),
                    Arc::unwrap_or_clone(result.patch),
                    None,
                    vec![],
                    origin,
                );
                Ok(Response::Compared(
                    choice,
                    result.from,
                    result.to,
                    Arc::new(snapshot),
                ))
            }
        }
    }
}

impl Workbench {
    pub(crate) fn scoped(&self) -> bool {
        self.scope.display.is_some()
    }

    pub(crate) fn displayed_stats(&self) -> Option<&Rc<PatchStats>> {
        self.scope
            .display
            .as_ref()
            .map(|d| &d.stats)
            .or_else(|| self.active.as_ref().map(|a| &a.stats))
    }

    pub(crate) fn displayed_viewport(&self) -> Option<Rc<RefCell<Viewport>>> {
        match &self.scope.display {
            Some(display) => display.viewport.clone(),
            None => self.viewport.clone(),
        }
    }

    pub(crate) fn preferred_split(&self) -> bool {
        self.scope
            .display
            .as_ref()
            .map_or(self.settings.split, |d| d.split)
    }

    pub(crate) fn tree(&self) -> &FileBrowserState {
        self.scope
            .display
            .as_ref()
            .map_or(&self.browser, |d| &d.browser)
    }

    pub(crate) fn tree_mut(&mut self) -> &mut FileBrowserState {
        self.scope
            .display
            .as_mut()
            .map_or(&mut self.browser, |d| &mut d.browser)
    }

    pub(crate) fn reader_status(&mut self, message: String) {
        if let Some(display) = &mut self.scope.display {
            display.status = message;
        } else {
            self.status = message;
        }
    }

    pub(crate) fn finding(&self) -> bool {
        self.scope
            .display
            .as_ref()
            .map_or(self.find_visible, |d| d.finding)
    }

    pub(crate) fn find_field(&self) -> &Entity<InputState> {
        self.scope
            .display
            .as_ref()
            .map_or(&self.find_input, |d| &d.find)
    }

    pub(crate) fn scope_blocker(&self) -> Option<&'static str> {
        if self.active.is_none() || self.showing_home {
            Some("Open a review first.")
        } else if self.loading
            || self.accepting
            || self.busy
            || self.context_busy
            || self.blame_demand.is_some()
            || self.releases_pending.is_some()
            || self.scope.writing
            || self.save_state() != shutdown::SaveState::Ready
        {
            Some("Wait for the review to finish loading or saving.")
        } else if self.context_menu || self.media.viewer.is_some() || self.resizing_panel.is_some()
        {
            Some("Return to the diff first.")
        } else {
            None
        }
    }

    pub(crate) fn scope_from_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Panel::None
            && self.media.viewer.is_none()
            && !self.showing_home
            && !self.context_menu
        {
            self.scope_focus.focus(window, cx);
            self.open_scope(window, cx);
        }
    }

    pub(crate) fn open_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::None {
            return;
        }
        if let Some(reason) = self.scope_blocker() {
            self.status = reason.into();
            cx.notify();
            return;
        }
        // The transient tree can disappear while the scope picker owns focus.
        self.return_focus = if self.files_peek.shown() {
            self.reset_files_peek();
            Some(self.diff_focus.clone())
        } else {
            window.focused(cx)
        };
        self.set_panel(Panel::Scope);
        self.scope.installed = Arc::downgrade(&self.active.as_ref().unwrap().snapshot);
        self.panel_focus.focus(window, cx);
        self.offer_scopes(window, cx);
    }

    fn offer_scopes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Opening the picker, or returning from a failed comparison, is not
        // permission to contact the host for another history read.
        let snapshot = &self.active.as_ref().unwrap().snapshot;
        if github_pr(snapshot) {
            self.scope.dismiss();
            self.scope.picker.offer_github(source(snapshot));
            cx.notify();
        } else {
            self.scope_request(Request::Options, window, cx);
        }
    }

    fn scope_request(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel != Panel::Scope || self.scope_blocker().is_some() {
            return;
        }
        let full = self.active.as_ref().unwrap().snapshot.clone();
        if !self.scope.installed.ptr_eq(&Arc::downgrade(&full)) {
            self.command(commands::Command::Cancel, window, cx);
            return;
        }
        let message = match &request {
            Request::Options => "Checking review history and commits…",
            Request::Compare(..) => "Verifying the comparison…",
            Request::Local(_) if self.scoped() || !local_compare(&full) => {
                return;
            }
            Request::Local(LocalAction::Continue(_)) => "Linking the local review…",
            Request::Local(_) => "Saving the local review…",
        };
        self.scope.dismiss();
        self.scope.picker.loading(message);
        if matches!(request, Request::Options) {
            self.scope.picker.queue_navigation();
        }
        self.scope.cancel = Cancellation::default();
        let cancel = self.scope.cancel.clone();
        let generation = self.scope.generation;
        let local = matches!(request, Request::Local(_));
        self.scope.writing = local;
        let services = self.services.clone();
        cx.spawn_in(window, async move |this, cx| {
            let response = cx
                .background_spawn(async move { request.read(services.as_ref(), &full, cancel) })
                .await;
            let _ = this.update_in(cx, |app, w, cx| {
                // A cancelled local transaction may already have committed. Keep
                // it serialized through completion; the next picker reads afresh.
                if local {
                    app.scope.writing = false;
                    cx.notify();
                }
                if app.scope.generation != generation
                    || app.panel != Panel::Scope
                    || app.showing_home
                {
                    return;
                }
                if app
                    .active
                    .as_ref()
                    .is_none_or(|a| !app.scope.installed.ptr_eq(&Arc::downgrade(&a.snapshot)))
                {
                    app.command(commands::Command::Cancel, w, cx);
                    return;
                }
                match response {
                    Ok(Response::Compared(choice, from, to, snapshot))
                        if app.scope_blocker().is_none() =>
                    {
                        app.display_scope(choice, from, to, snapshot, w, cx);
                    }
                    Ok(Response::Compared(..)) => app.scope.picker.failed(Unavailable::Changed),
                    Ok(Response::Hidden(evidence, options)) => {
                        app.scope.picker.refused(evidence, options);
                    }
                    Ok(Response::Options(options)) => {
                        app.scope.picker.loaded(options, local);
                        app.resume_scope_navigation(w, cx);
                    }
                    Err(error) => {
                        app.offer_scopes(w, cx);
                        app.scope.picker.failed(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reset_pointer(&mut self) {
        self.gesture.cancel();
        self.gesture.reset_boundary();
        self.scrollbar_hide_task = None;
        self.drag_start = None;
        self.horizontal_drag = false;
        self.scrollbar_drag = false;
        self.reset_files_peek();
        self.media.leave_panel();
        if let Some(store) = &mut self.media.store {
            store.suspend_file();
        }
    }

    pub(crate) fn clear_scope(&mut self) {
        if self.panel == Panel::Scope {
            self.set_panel(Panel::None);
            self.return_focus = None;
            self.focus_diff_after_install = true;
        }
        if self.scope.display.take().is_some() {
            self.reset_pointer();
            self.focus_diff_after_install = true;
        }
        self.scope.opener = None;
    }

    pub(crate) fn everything(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.panel, Panel::None | Panel::Scope) {
            return;
        }
        if !self.scoped() {
            self.command(commands::Command::Cancel, window, cx);
            return;
        }
        let opener = self.scope.opener.take();
        self.clear_scope();
        self.focus_diff_after_install = false;
        opener
            .as_ref()
            .unwrap_or(&self.diff_focus)
            .focus(window, cx);
        cx.notify();
    }

    fn display_scope(
        &mut self,
        choice: ReviewScope,
        from: Oid,
        to: Oid,
        snapshot: Arc<Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_panel(Panel::None);
        if !self.scoped() {
            self.scope.opener = self.return_focus.take();
        }
        self.return_focus = None;
        self.reset_pointer();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter changed files"));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find in this comparison"));
        let subscriptions = [
            cx.subscribe(&filter, |app, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(display) = &mut app.scope.display
                {
                    display.rebuild(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&find, |app, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(display) = &mut app.scope.display
                {
                    display.hits =
                        presentation::find(&display.snapshot, &input.read(cx).value(), 500);
                    display.index = display.hits.len();
                    if let Some(v) = &display.viewport {
                        v.borrow_mut().active_search = None;
                    }
                    cx.notify();
                }
            }),
        ];
        let first = snapshot.patch.files.first().map(|f| f.id.clone());
        let mut display = Projection {
            stats: PatchStats::new(&snapshot),
            snapshot,
            choice,
            from,
            to,
            browser: FileBrowserState::new(cx.focus_handle(), cx.focus_handle()),
            filter,
            find,
            finding: false,
            index: 0,
            hits: vec![],
            viewport: None,
            files: true,
            split: self.settings.split,
            status: "Return to Everything to comment or mark files.".into(),
            highlight_cancel: Default::default(),
            _subscriptions: subscriptions,
        };
        display.rebuild(cx);
        self.scope.display = Some(display);
        if let Some(file) = first {
            self.select_scoped(file, cx);
        }
        self.diff_focus.focus(window, cx);
    }

    pub(crate) fn select_scoped(&mut self, id: FileId, cx: &mut Context<Self>) {
        let Some(display) = &mut self.scope.display else {
            return;
        };
        let Some(stats) = display.stats.files.get(&id) else {
            return;
        };
        let file = &display.snapshot.patch.files[stats.index];
        let wrap = self
            .settings
            .wrap
            .unwrap_or_else(|| presentation::default_wrap(&file.display_path()));
        let (split, wrap, font) =
            display
                .viewport
                .as_ref()
                .map_or((display.split, wrap, self.settings.font_size), |v| {
                    let v = v.borrow();
                    (v.split, v.wrap, v.font_size)
                });
        if display.browser.expand_for(file) {
            display.rebuild(cx);
        }
        display.browser.reveal(&id);
        let mut viewport = Viewport::from_rows(
            display.snapshot.clone(),
            id.clone(),
            display.stats.files[&id].source_rows(split),
            wrap,
            font,
            self.font_family.clone(),
            None,
        );
        viewport.scoped = true;
        display.viewport = Some(Rc::new(RefCell::new(viewport)));
        self.gesture.cancel();
        self.gesture.reset_boundary();
        self.drag_start = None;
        self.highlight(id, cx);
        cx.notify();
    }
}
