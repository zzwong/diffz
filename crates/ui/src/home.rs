pub mod briefing;
pub mod center;
pub mod customize;
pub mod rail;
pub mod state;

use self::state::{
    HomeNav, HomeRow, briefing_visible, build_home_rows, clamp_selection, click_opens_directly,
};
use crate::app::{Panel, Workbench};
use crate::design::AnchorSlot;
use diffz_core::{
    domain::{ProviderId, SnapshotId},
    home::{HomeCache, LocalRepoSummary, ProviderHealth, RemotePrBriefing, UpstreamFreshness},
    provider::{Cancellation, OpenRequest, RecentSession, WorkbenchServices},
};
use gpui_kit::component::{StyledExt, input::InputState};
use gpui_kit::{prelude::*, *};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

pub(crate) struct HomeState {
    pub nav: HomeNav,
    pub rail_visible: bool,
    pub starred_collapsed: bool,
    pub add_repo_open: bool,
    pub welcome_dismissed: bool,
    pub selected: usize,
    /// Whether the selection last moved by key, which is when the row wears the cursor.
    pub keyboard_cursor: bool,
    pub cache: HomeCache,
    pub health: Vec<ProviderHealth>,
    pub local_summaries: HashMap<PathBuf, LocalRepoSummary>,
    pub freshness: HashMap<SnapshotId, UpstreamFreshness>,
    pub refreshing: bool,
    pub offline: bool,
    pub hydrated_once: bool,
    pub refresh_cancel: Cancellation,
    pub repo_cancel: Cancellation,
    pub repo_loading: Option<String>,
    pub briefing_overlay_open: bool,
    pub briefings: HashMap<(ProviderId, String, u64), RemotePrBriefing>,
    pub briefing_loading: Option<(ProviderId, String, u64)>,
    /// The briefing whose last read failed, so the pane can say so and offer a retry.
    pub briefing_failed: Option<(ProviderId, String, u64)>,
    /// Holds a read back while the filter is still changing.
    pub briefing_wait: Option<Task<()>>,
    pub briefing_cancel: Cancellation,
    pub customize_open: bool,
    /// Whether Customize opened from the sidebar's button instead of the toolbar's, which
    /// decides what it anchors to and where focus goes when it closes.
    pub customize_anchor: AnchorSlot,
    pub customize_button: FocusHandle,
    pub customize_focus: FocusHandle,
    pub omnibox_input: Entity<InputState>,
    pub starred_filter_input: Entity<InputState>,
    pub add_repo_input: Entity<InputState>,
    pub focus: FocusHandle,
}

impl HomeState {
    pub(crate) fn empty_loading_label(&self) -> Option<&'static str> {
        match &self.nav {
            HomeNav::Repo { provider, slug }
                if self.repo_loading.as_deref() == Some(&HomeCache::repo_key(provider, slug)) =>
            {
                Some("Loading open pull requests…")
            }
            HomeNav::Inbox | HomeNav::NeedsReview | HomeNav::MyPrs if self.refreshing => {
                Some("Syncing inbox…")
            }
            _ => None,
        }
    }

    pub fn new(
        services: &Arc<dyn WorkbenchServices>,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Self {
        let cache = services.home_cached().unwrap_or_default();
        let omnibox_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter, or paste a review URL, owner/repo#123 or path")
        });
        let starred_filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter starred…"));
        let add_repo_input = cx.new(|cx| InputState::new(window, cx).placeholder("owner/repo"));
        Self {
            nav: HomeNav::Inbox,
            rail_visible: true,
            starred_collapsed: false,
            add_repo_open: false,
            welcome_dismissed: false,
            selected: 0,
            keyboard_cursor: false,
            cache,
            health: Vec::new(),
            local_summaries: HashMap::new(),
            freshness: HashMap::new(),
            refreshing: false,
            offline: false,
            hydrated_once: false,
            refresh_cancel: Cancellation::default(),
            repo_cancel: Cancellation::default(),
            repo_loading: None,
            briefing_overlay_open: false,
            briefings: HashMap::new(),
            briefing_loading: None,
            briefing_failed: None,
            briefing_wait: None,
            briefing_cancel: Cancellation::default(),
            customize_open: false,
            customize_anchor: AnchorSlot::new(),
            customize_button: cx.focus_handle(),
            customize_focus: cx.focus_handle(),
            omnibox_input,
            starred_filter_input,
            add_repo_input,
            focus: cx.focus_handle(),
        }
    }
}

impl Workbench {
    pub(crate) fn enter_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_scope();
        self.reset_files_peek();
        if matches!(self.loading_request, Some(OpenRequest::Resume(_))) {
            self.cancel_source_selection();
        }
        self.interrupt_acceptance();
        self.media.leave_panel();
        // Leaving the review cancels in-flight on-demand reads instead of
        // keeping their background tickets alive while Home is shown, while
        // preserving already-loaded discussions and checkpoints on return.
        let cleared_conversation = self.conversation.cancel_in_flight();
        let cleared_checkpoints = self.checkpoints.cancel_in_flight();
        self.artifacts.cancel_in_flight();
        if (cleared_conversation || cleared_checkpoints) && self.active.is_some() {
            self.merge_annotations();
            self.filter_files(cx);
        }
        self.showing_home = true;
        self.replace_panel(Panel::None);
        self.home.keyboard_cursor = false;
        // What the status bar says about the review being left is not about Home. Without a
        // review the status is the welcome line or a failure the user still needs.
        if self.active.is_some() {
            self.status.clear();
        }
        self.refresh_recent(cx);
        self.refresh_outbox(cx);
        self.refresh_home_health(cx);
        self.refresh_local_summaries(cx);
        if !self.home.hydrated_once {
            self.refresh_home_data(false, cx);
        }
        self.maybe_ensure_home_briefing(cx);
        self.home.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn refresh_home_data(&mut self, manual: bool, cx: &mut Context<Self>) {
        self.home.refresh_cancel.cancel();
        self.home.refresh_cancel = Cancellation::default();
        let cancel = self.home.refresh_cancel.clone();
        let services = self.services.clone();
        let include_gitlab = self.settings.home.show_gitlab;
        self.home.refreshing = true;
        if manual && !self.loading {
            self.status = "Refreshing inbox and starred repositories…".into();
        }
        cx.spawn(async move |this, cx| {
            let job_cancel = cancel.clone();
            let result = cx
                .background_spawn(async move { services.home_refresh(include_gitlab, job_cancel) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if cancel.cancelled() {
                    return;
                }
                app.home.refreshing = false;
                match result {
                    Ok(cache) => {
                        app.home.cache = cache;
                        app.home.offline = false;
                        app.home.hydrated_once = true;
                        let len = app.home_rows(cx).len();
                        app.home.selected = clamp_selection(app.home.selected, len);
                        if app.showing_home
                            && !app.loading
                            && (!app.home.cache.inbox.is_empty()
                                || !app.home.cache.starred.is_empty())
                        {
                            app.status = "Home synced.".into();
                        }
                        app.refresh_freshness(cx);
                        app.maybe_ensure_home_briefing(cx);
                    }
                    Err(err) => {
                        app.home.offline = true;
                        if manual && !app.loading {
                            app.status = format!("Refresh failed: {}", err.message);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn open_home_repo(
        &mut self,
        provider: ProviderId,
        slug: String,
        cx: &mut Context<Self>,
    ) {
        self.home.nav = HomeNav::Repo {
            provider: provider.clone(),
            slug: slug.clone(),
        };
        self.home.selected = 0;
        self.maybe_ensure_home_briefing(cx);
        self.refresh_repo_prs(provider, slug, cx);
        cx.notify();
    }

    pub(crate) fn refresh_repo_prs(
        &mut self,
        provider: ProviderId,
        slug: String,
        cx: &mut Context<Self>,
    ) {
        self.home.repo_cancel.cancel();
        self.home.repo_cancel = Cancellation::default();
        let cancel = self.home.repo_cancel.clone();
        let services = self.services.clone();
        let key = HomeCache::repo_key(&provider, &slug);
        self.home.repo_loading = Some(key.clone());
        cx.spawn(async move |this, cx| {
            let job_cancel = cancel.clone();
            let result = cx
                .background_spawn(
                    async move { services.home_repo_prs(&provider, &slug, job_cancel) },
                )
                .await;
            let _ = this.update(cx, |app, cx| {
                if cancel.cancelled() {
                    return;
                }
                if app.home.repo_loading.as_ref() == Some(&key) {
                    app.home.repo_loading = None;
                }
                if let Ok(prs) = result {
                    app.home.cache.repo_prs.insert(key, prs);
                    let len = app.home_rows(cx).len();
                    app.home.selected = clamp_selection(app.home.selected, len);
                    app.maybe_ensure_home_briefing(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn refresh_home_health(&mut self, cx: &mut Context<Self>) {
        let services = self.services.clone();
        let cancel = Cancellation::default();
        cx.spawn(async move |this, cx| {
            let health = cx
                .background_spawn(async move { services.home_health(cancel) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.home.health = health;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_local_summaries(&mut self, cx: &mut Context<Self>) {
        let mut paths = self.settings.home.recent_local_repos.clone();
        for saved in &self.settings.home.saved_repos {
            if let Some(p) = &saved.local_path
                && !paths.contains(p)
            {
                paths.push(p.clone());
            }
        }
        if paths.is_empty() {
            return;
        }
        let services = self.services.clone();
        let cancel = Cancellation::default();
        cx.spawn(async move |this, cx| {
            let summaries = cx
                .background_spawn(async move {
                    paths
                        .into_iter()
                        .map(|p| {
                            let s = services.home_local_summary(&p, cancel.clone());
                            (p, s)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                for (p, s) in summaries {
                    app.home.local_summaries.insert(p, s);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn refresh_freshness(&mut self, cx: &mut Context<Self>) {
        let sessions = self.recent.clone();
        if sessions.is_empty() {
            return;
        }
        let services = self.services.clone();
        let cancel = Cancellation::default();
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { services.home_check_freshness(&sessions, cancel) })
                .await;
            let _ = this.update(cx, |app, cx| {
                for item in found {
                    app.home.freshness.insert(item.snapshot_id.clone(), item);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn replace_recent(&mut self, recent: Vec<RecentSession>, cx: &App) {
        // The briefing follows the filtered row, not its old position in the unfiltered list.
        let saved_rows = matches!(self.home.nav, HomeNav::Continue | HomeNav::Repo { .. });
        let selected = if saved_rows {
            self.home_rows(cx)
                .get(self.home.selected)
                .and_then(|(_, row)| match row {
                    HomeRow::Continue(s) => Some(s.id.clone()),
                    _ => None,
                })
        } else {
            None
        };
        self.recent = recent;
        self.sync_recent_progress();
        if let Some(id) = selected {
            let rows = self.home_rows(cx);
            self.home.selected = rows
                .iter()
                .position(|(_, row)| matches!(row, HomeRow::Continue(s) if s.id == id))
                .unwrap_or_else(|| clamp_selection(self.home.selected, rows.len()));
        }
    }

    pub(crate) fn home_rows(&self, cx: &App) -> Vec<(Option<&'static str>, HomeRow)> {
        let query = self.home.omnibox_input.read(cx).value().to_string();
        build_home_rows(
            &self.home.nav,
            &query,
            &self.settings.home,
            &self.home.cache,
            &self.recent,
            &self.home.local_summaries,
        )
    }

    pub(crate) fn activate_home_row(
        &mut self,
        index: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.home_rows(cx);
        let index = clamp_selection(index, rows.len());
        let Some((_, row)) = rows.get(index) else {
            return;
        };
        self.open(row.open_request(), false, cx);
    }

    pub(crate) fn submit_home_omnibox(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.home.omnibox_input.read(cx).value().trim().to_string();
        if let Some(found) = self.services.detect(&text) {
            match found.request {
                request @ OpenRequest::Remote { .. } => {
                    let services = self.services.clone();
                    let job = request.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        let host = cx
                            .background_spawn(async move { services.unconfirmed_host(&job) })
                            .await;
                        let _ = this.update_in(cx, |this, window, cx| match host {
                            Some(host) => {
                                let note = format!("Press Enter to open {host}");
                                this.prefill_open(text, note, window, cx);
                            }
                            None => {
                                this.open(request, false, cx);
                            }
                        });
                    })
                    .detach();
                }
                request => self.open(request, false, cx),
            }
        } else {
            self.activate_home_row(self.home.selected, window, cx);
        }
    }

    pub(crate) fn submit_add_saved_repo(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.home.add_repo_input.read(cx).value().trim().to_string();
        if let Some(slug) = self
            .settings
            .home
            .add_saved_repo(ProviderId::GITHUB, &text, None)
        {
            self.save_settings(cx);
            self.home.add_repo_open = false;
            self.home
                .add_repo_input
                .update(cx, |input, cx| input.set_value("", _window, cx));
            self.status = format!("Saved {slug} to Home");
            self.refresh_repo_prs(ProviderId::GITHUB, slug, cx);
        } else {
            self.status = "Use owner/repo, e.g. zzwong/diffz".into();
        }
        cx.notify();
    }

    pub(crate) fn select_home_row(
        &mut self,
        index: usize,
        click_count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.home.selected = index;
        self.home.keyboard_cursor = false;
        if click_opens_directly(self.settings.home.show_briefing, click_count) {
            self.activate_home_row(index, window, cx);
            return;
        }
        if f32::from(window.viewport_size().width) < 1100.0 {
            self.home.briefing_overlay_open = true;
        }
        self.ensure_home_briefing(cx);
        cx.notify();
    }

    fn offer_briefing(&self, empty: bool) -> bool {
        self.home.nav != HomeNav::Inbox || !state::needs_github_signin(&self.home.health) || !empty
    }

    pub(crate) fn toggle_home_briefing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.offer_briefing(self.home_rows(cx).is_empty()) {
            return;
        }
        if f32::from(window.viewport_size().width) < 1100.0 {
            self.home.briefing_overlay_open = !self.home.briefing_overlay_open;
            if self.home.briefing_overlay_open {
                self.ensure_home_briefing(cx);
            }
        } else {
            self.settings.home.show_briefing = !self.settings.home.show_briefing;
            self.save_settings(cx);
            if self.settings.home.show_briefing {
                self.ensure_home_briefing(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn maybe_ensure_home_briefing(&mut self, cx: &mut Context<Self>) {
        if self.settings.home.show_briefing || self.home.briefing_overlay_open {
            self.ensure_home_briefing(cx);
        }
    }

    /// Follows the first match once typing pauses, so each key does not start a read.
    pub(crate) fn home_filter_changed(&mut self, cx: &mut Context<Self>) {
        self.home.selected = 0;
        self.home.briefing_wait = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(300))
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.showing_home {
                    app.maybe_ensure_home_briefing(cx);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    pub(crate) fn ensure_home_briefing(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let rows = self.home_rows(cx);
        let selected = clamp_selection(self.home.selected, rows.len());
        let Some((_, HomeRow::Pr(pr))) = rows.get(selected) else {
            return;
        };
        let key = (pr.provider.clone(), pr.repo_slug.clone(), pr.number);
        if self.home.briefings.contains_key(&key)
            || self.home.briefing_loading.as_ref() == Some(&key)
        {
            return;
        }
        self.home.briefing_cancel.cancel();
        self.home.briefing_cancel = Cancellation::default();
        let cancel = self.home.briefing_cancel.clone();
        let services = self.services.clone();
        let (provider, slug, number) = key.clone();
        self.home.briefing_loading = Some(key.clone());
        self.home.briefing_failed = None;
        cx.spawn(async move |this, cx| {
            let job_cancel = cancel.clone();
            let result = cx
                .background_spawn(async move {
                    services.home_pr_briefing(&provider, &slug, number, job_cancel)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if cancel.cancelled() {
                    return;
                }
                if app.home.briefing_loading.as_ref() == Some(&key) {
                    app.home.briefing_loading = None;
                }
                match result {
                    Ok(briefing) => {
                        app.home.briefings.insert(key, briefing);
                    }
                    Err(_) => app.home.briefing_failed = Some(key),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn home_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (show_brief, overlay) = briefing_visible(
            self.settings.home.show_briefing,
            self.home.briefing_overlay_open,
            f32::from(window.viewport_size().width),
        );
        let rows = self.home_rows(cx);
        let offer_briefing = self.offer_briefing(rows.is_empty());
        let show_brief = show_brief && offer_briefing;
        let skin = self.skin();
        let mut row = div()
            .bg(skin.reader_rail().surface)
            .track_focus(&self.home.focus)
            .relative()
            .h_flex()
            .items_stretch()
            .flex_1()
            .min_h_0()
            .min_w_0();
        let raised = self.home_raised(window);
        if self.home.rail_visible {
            let bar = raised.then(|| self.home_sidebar_bar(window, cx));
            row = row.child(self.home_rail(bar, cx));
        }
        let mut workspace = div()
            .debug_selector(|| "home-workspace".into())
            .h_flex()
            .items_stretch()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .bg(skin.base)
            .border_1()
            .border_color(skin.workspace_edge())
            .rounded(crate::design::RADIUS_LG)
            .overflow_hidden()
            .mr(crate::design::SPACE_8)
            .mb(crate::design::SPACE_8)
            .when(raised, |d| d.mt(crate::design::SPACE_8))
            .when(!self.home.rail_visible, |d| d.ml(crate::design::SPACE_8))
            .child(self.home_center(&rows, offer_briefing.then_some(show_brief), raised, cx));
        if show_brief && !overlay {
            workspace = workspace.child(self.home_briefing(false, &rows, cx));
        }
        row = row.child(workspace.relative().children(self.status_overlay()));
        if show_brief && overlay {
            row = row.child(
                div()
                    .absolute()
                    .top(if raised {
                        crate::design::SPACE_8
                    } else {
                        px(0.)
                    })
                    .bottom(crate::design::SPACE_8)
                    .right(crate::design::SPACE_8)
                    .occlude()
                    .rounded(crate::design::RADIUS_LG)
                    .shadow(crate::design::sheet_shadow())
                    .child(self.home_briefing(true, &rows, cx)),
            );
        }
        if self.home.customize_open {
            row = row.child(self.home_customize_popover(window, cx));
        }
        row.into_any_element()
    }
}
