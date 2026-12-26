mod activation;
mod appearance;
pub(crate) mod artifacts;
pub(crate) mod conversation;
mod findings;
mod links;
mod lookahead;
mod markers;
mod profile;
mod review_flow;
pub(crate) mod scope;
mod shutdown;
mod source;

pub(crate) use self::appearance::apply_appearance;
use crate::{
    commands,
    comment_editor::{ComposerState, MAX_TABLE_DIMENSION},
    file_browser::FileBrowserState,
    reader::FilesPeek,
    theme::Skin,
    viewport::{Decorations, Viewport},
};
use diffz_core::{
    domain::*, export::ContextExport, presentation, provider::*, registry::Registry, review::*,
    theme::Theme as AppTheme,
};
use gpui_kit::component::{
    Theme, ThemeMode,
    input::{InputEvent, InputState, TextareaState},
};
use gpui_kit::{prelude::*, *};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

pub struct LaunchOptions {
    /// `None` starts on the Open panel.
    pub initial: Option<OpenRequest>,
    pub initial_activation_token: Option<String>,
    pub registry: Arc<Registry>,
    pub font_family: Option<String>,
    pub theme: Option<String>,
    pub handoffs: Option<smol::channel::Receiver<Handoff>>,
}
/// A request from a later `diffz` invocation. `request` is `None` when it named no source, and
/// `reply` learns whether the window took the request.
pub struct Handoff {
    pub request: Option<OpenRequest>,
    pub activation_token: Option<String>,
    /// Measured from socket accept, not launcher mint time or kernel backlog.
    pub accepted_at: Instant,
    pub reply: Box<dyn FnOnce(Result<(), String>) + Send>,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Panel {
    #[default]
    None,
    Open,
    Palette,
    Preview,
    Export,
    Findings,
    Outbox,
    Markers,
    Line,
    Recent,
    Themes,
    Scope,
    Keys,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SourceMode {
    Remote(ProviderId),
    Patch,
    Compare,
    Staged,
    Changes,
    Worktree,
}
/// The approval history of the active Entire Change, read when the user first
/// expands it and kept for this session only.
pub(crate) struct ApprovalsView {
    pub snapshot: SnapshotId,
    pub open: bool,
    pub read: ApprovalRead,
    pub cancel: Cancellation,
}
pub(crate) enum ApprovalRead {
    Loading,
    Read(Vec<diffz_core::trail::ApprovalEvent>),
    Unavailable(String),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Installation {
    Resume,
    Fresh,
}

pub(crate) struct RevisionOffer {
    pub opened: Opened,
    pub reports: Vec<diffz_core::lens::Report>,
    pub progress: Option<diffz_core::progress::RevisionProgress>,
}

#[derive(Default)]
pub(crate) struct DescriptionCommits {
    snapshot: std::sync::Weak<Snapshot>,
    pub projection: usize,
    pub stops: HashMap<String, FocusHandle>,
}

/// Counts belong to the immutable patch. Filtering, folding and metadata
/// refreshes do not change them. A scoped comparison owns its own index.
pub(crate) struct PatchStats {
    pub totals: (usize, usize),
    pub files: HashMap<FileId, FileStats>,
}

pub(crate) struct FileStats {
    rows: Arc<crate::viewport::RowIndex>,
    pub index: usize,
    pub added: usize,
    pub removed: usize,
}

impl FileStats {
    fn source_rows(&self, split: bool) -> crate::viewport::SourceRows {
        crate::viewport::SourceRows::indexed(self.index, self.rows.clone(), split)
    }
}

impl PatchStats {
    fn new(snapshot: &Snapshot) -> Rc<Self> {
        let mut totals = (0, 0);
        let mut files = HashMap::with_capacity(snapshot.patch.files.len());
        for (index, file) in snapshot.patch.files.iter().enumerate() {
            let rows = Arc::new(crate::viewport::RowIndex::new(file));
            let stats = FileStats {
                index,
                added: rows.added,
                removed: rows.removed,
                rows,
            };
            totals.0 += stats.added;
            totals.1 += stats.removed;
            files.insert(file.id.clone(), stats);
        }
        Rc::new(Self { totals, files })
    }
}

pub(crate) struct Active {
    pub review_focus: Option<SharedString>,
    /// The startup marker is process-wide. Handoffs need the first paint of each install.
    pub(crate) installed_paint: Option<Rc<std::sync::Once>>,
    pub(crate) checks_paint: Option<Rc<std::sync::Once>>,
    pub stats: Rc<PatchStats>,
    pub snapshot: Arc<Snapshot>,
    pub threads: diffz_core::review_details::ThreadIndex,
    pub excerpts: crate::design::ExcerptCache,
    pub expanded_checks: std::collections::BTreeSet<crate::review_panels::CheckGroup>,
    pub description_list: crate::review_panels::PanelList,
    pub evidence_list: crate::review_panels::PanelList,
    pub evidence_files: HashMap<FileId, FocusHandle>,
    pub annotations_list: crate::review_panels::PanelList,
    pub checks_list: crate::review_panels::PanelList,
    pub artifacts_list: crate::review_panels::PanelList,
    pub sessions_list: crate::review_panels::PanelList,
    pub comments_list: crate::review_panels::PanelList,
    pub blame: Rc<diffz_core::review_details::BlameRead>,
    pub drafts: Vec<Draft>,
    pub view: SavedView,
    pub view_ack: u64,
    pub progress: (usize, usize),
}

impl Active {
    pub fn count_progress(snapshot: &Snapshot, view: &SavedView) -> (usize, usize) {
        diffz_core::review_details::reviewed_progress(
            &view.preferences.viewed,
            snapshot.patch.files.iter().map(|file| &file.id.0),
        )
    }
}
/// An open that failed before any review was on screen: what was asked for, and the
/// message the source gave back.
pub(crate) struct OpenFailure {
    pub request: OpenRequest,
    pub message: String,
}
pub(crate) struct ThemeEntry {
    pub name: String,
    pub reference: String,
    pub theme: Option<AppTheme>,
}
#[derive(Clone, Copy)]
pub(crate) struct PanelWidths {
    pub files: f32,
    pub(crate) files_resized: bool,
    pub overview: f32,
}

impl PanelWidths {
    pub(crate) const DEFAULT_FILES: f32 = 282.;
    const DEFAULT: Self = Self {
        files: Self::DEFAULT_FILES,
        files_resized: false,
        overview: 400.,
    };
}

pub(crate) struct PanelResizeState {
    pub(crate) left: bool,
    pub(crate) start_x: f32,
    pub(crate) start_width: f32,
    pub(crate) last_x: f32,
    pub(crate) preview_width: f32,
    pub(crate) last_sample: Instant,
    pub(crate) velocity_x: f32,
}
pub(crate) struct Workbench {
    pub services: Arc<dyn WorkbenchServices>,
    pub registry: Arc<Registry>,
    pub active: Option<Active>,
    pub scope: scope::ScopeState,
    pub viewport: Option<Rc<RefCell<Viewport>>>,
    pub open_input: Entity<InputState>,
    pub base_input: Entity<InputState>,
    pub head_input: Entity<InputState>,
    pub filter_input: Entity<InputState>,
    pub find_input: Entity<InputState>,
    pub palette_input: Entity<InputState>,
    pub composer: ComposerState,
    pub summary_input: Entity<TextareaState>,
    pub export_input: Entity<InputState>,
    pub report_jump_focus: FocusHandle,
    pub report_input: Entity<InputState>,
    pub report: findings::ReportState,
    pub diff_focus: FocusHandle,
    pub inline_focus: crate::reader::InlineFocus,
    pub root_focus: FocusHandle,
    pub byline_press: crate::chrome::BylinePress,
    pub panel: Panel,
    pub source_mode: SourceMode,
    /// The tab last chosen by hand, which the Open panel returns to when the text stops matching.
    pub(crate) chosen_mode: SourceMode,
    /// What the Open panel's input was recognized as, until a tab is chosen by hand.
    pub(crate) detected: Option<String>,
    pub files_visible: bool,
    /// The collapsed file panel floating over the diff while its toggle or itself is hovered.
    pub files_peek: FilesPeek,
    pub files_peek_close: Option<Task<()>>,
    /// Waits out the rest the left-edge zone asks for before the panel appears.
    pub files_peek_dwell: Option<Task<()>>,
    pub inspector_visible: bool,
    pub files_resize_focus: FocusHandle,
    pub overview_resize_focus: FocusHandle,
    pub preferred_widths: PanelWidths,
    /// The sizes available to the current frame, including any drag preview.
    pub files_width: f32,
    pub overview_width: f32,
    pub resizing_panel: Option<PanelResizeState>,
    pub find_visible: bool,
    pub find_next_focus: FocusHandle,
    pub dark: bool,
    pub settings: Settings,
    /// Rendered items for the prose file that is open, keyed by snapshot, file, and word-mark mode.
    pub rich_cache: Option<crate::rich_view::RichCache>,
    pub font_family: String,
    pub status: String,
    pub(crate) status_toast: crate::chrome::status::StatusToast,
    pub theme: Option<AppTheme>,
    pub theme_path: Option<PathBuf>,
    pub theme_mtime: Option<SystemTime>,
    pub themes: Vec<ThemeEntry>,
    pub theme_task: Option<Task<()>>,
    pub loading: bool,
    pub(crate) saved_excerpt: Option<SavedExcerpt>,
    pub(crate) loading_request: Option<OpenRequest>,
    /// Why the last open failed while no review was on screen, so the body can say so.
    pub(crate) open_failure: Option<OpenFailure>,
    pub busy: bool,
    pub(crate) accepting: bool,
    pub(crate) revision_focus: FocusHandle,
    pub(crate) failed_close: bool,
    discarding_on_exit: bool,
    last_promotion: Installation,
    promotion_failed: Arc<std::sync::atomic::AtomicBool>,
    pub review_preview: Option<ReviewPreview>,
    pub(crate) review_revealed_lines: bool,
    pub verdict: Verdict,
    pub selected_draft: Option<DraftId>,
    pub line_context: Option<SourceSelection>,
    pub thread_root: Option<u64>,
    pub(crate) marker_panel: Option<markers::MarkerPanel>,
    pub(crate) marker_keys_down: std::collections::HashSet<&'static str>,
    marker_hint: Option<(String, Option<SourcePoint>)>,
    pub thread_scroll: ScrollHandle,
    pub context_busy: bool,
    /// While a batch runs, keep the token of the latest review asking for attribution.
    blame_demand: Option<Cancellation>,
    /// Only this reader can resume a request interrupted by an open.
    blame_deferred: Option<SnapshotId>,
    pub overview_hovered: bool,
    pub overview_focus: FocusHandle,
    pub reviewed_focus: FocusHandle,
    /// What the context panel shows. A review that lacks it shows Description instead.
    pub context_kind: crate::review_panels::ContextKind,
    pub context_menu: bool,
    pub(crate) quick_menu: Option<crate::reader::QuickMenu>,
    pub context_anchor: crate::design::AnchorSlot,
    pub context_menu_focus: FocusHandle,
    pub context_selector: FocusHandle,
    pub description_commits: DescriptionCommits,
    pub comment_page: usize,
    pub conversation: conversation::Conversation,
    pub checkpoints: conversation::CheckpointsState,
    pub artifacts: artifacts::ArtifactsState,
    /// The compare release whose files the tree is narrowed to; `None` shows every file.
    pub release_filter: Option<usize>,
    pub release_reset_focus: FocusHandle,
    /// Lists the tree's files under the local compare commits that touched them.
    pub group_by_commit: bool,
    /// Releases whose notes are expanded in the overview.
    pub release_notes: std::collections::HashSet<usize>,
    /// Set while the active compare's releases are read; cancelled when that snapshot is replaced.
    pub releases_pending: Option<Cancellation>,
    pub(crate) approvals: Option<ApprovalsView>,
    pub gesture: crate::scrolling::GestureState,
    pub smooth_scroll: crate::scrolling::SmoothScroll,
    pub export_context: Option<Rc<ContextExport>>,
    pub export_error: Option<String>,
    pub exporting: bool,
    pub outbox: Vec<OutboxEntry>,
    pub recent: Vec<RecentSession>,
    recent_write: Option<smol::channel::Sender<()>>,
    recent_read: Option<Task<()>>,
    /// A newer revision found by a refresh, with its lens reports, until it is accepted.
    pub offered: Option<RevisionOffer>,
    pub last_request: Option<OpenRequest>,
    pub search_hits: Vec<presentation::SearchHit>,
    pub search_index: usize,
    pub drag_start: Option<SourcePoint>,
    pub scrollbar_drag: bool,
    pub horizontal_drag: bool,
    pub discard_candidate: Option<DraftId>,
    pending_discard: Option<(SnapshotId, DraftId)>,
    pub open_generation: u64,
    pub open_cancel: Cancellation,
    pub source_choices: Option<Arc<dyn SourceChoices>>,
    pub source_choice_index: usize,
    pub source_choice_scroll: ScrollHandle,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    pub allocator_trim_cancel: Cancellation,
    lookahead: lookahead::Lookahead,
    highlight_cancel: Arc<std::sync::atomic::AtomicUsize>,
    /// Built by `merge_annotations`; indexes into it name an entry in the Annotations tab.
    pub annotations: Arc<Vec<diffz_core::annotation::Annotation>>,
    annotator_results: Vec<diffz_core::annotation::Annotation>,
    /// The open review's lens reports, kept in memory only.
    pub(crate) lenses: crate::lenses::State,
    pub lens_reports: Vec<diffz_core::lens::Report>,
    annotate_cancel: Cancellation,
    /// Whole files the lenses claimed from the open review, once they have been read.
    pub revisions: Option<Arc<diffz_core::revisions::Revisions>>,
    revisions_cancel: Cancellation,
    draft_saves: HashMap<DraftId, review_flow::DraftSave>,
    pub view_task: Option<Task<()>>,
    view_error: Option<String>,
    pub browser: FileBrowserState,
    pub panel_focus: FocusHandle,
    pub dialog_list: crate::review_panels::PanelList,
    pub scope_focus: FocusHandle,
    pub(crate) focus_diff_after_install: bool,
    pub return_focus: Option<FocusHandle>,
    pub scrollbar_hide_task: Option<Task<()>>,
    pub palette_index: usize,
    pub appearance_index: usize,
    pub appearance_scroll: ScrollHandle,
    pub appearance_layout: Option<(Size<Pixels>, bool)>,
    pub(crate) appearance_generation: u64,
    pub(crate) appearance_keys: std::collections::HashSet<String>,
    pub palette_scroll: ScrollHandle,
    pub showing_home: bool,
    pub home: crate::home::HomeState,
    /// Changed images of the open review, and the viewer.
    pub(crate) media: crate::media::MediaView,
    _subscriptions: Vec<Subscription>,
}
impl Workbench {
    pub fn new(
        services: Arc<dyn WorkbenchServices>,
        registry: Arc<Registry>,
        font_family: Option<String>,
        theme: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut settings = services.settings().unwrap_or_default();
        let mut registry = registry;
        if !settings.generated_paths.is_empty() {
            Arc::make_mut(&mut registry).set_generated_paths(settings.generated_paths.clone());
        }
        let theme_changed = theme.is_some() && theme != settings.theme;
        if let Some(theme) = theme {
            settings.theme = Some(theme);
        }
        crate::design::motion::choose(settings.motion, cx);
        apply_appearance(settings.dark, None, Some(window), cx);
        let first_provider = services.providers().into_iter().next();
        let source_mode = first_provider
            .as_ref()
            .map_or(SourceMode::Patch, |p| SourceMode::Remote(p.id()));
        let placeholder = first_provider
            .as_ref()
            .map_or("/path/to/change.patch".to_string(), |p| {
                p.address_hint().to_string()
            });
        let open_input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let base_input = cx.new(|cx| InputState::new(window, cx).default_value("main"));
        let head_input = cx.new(|cx| InputState::new(window, cx).default_value("HEAD"));
        let filter_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter changed files"));
        let find_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Case-sensitive search of the loaded diff")
        });
        let palette_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search commands…"));
        let draft_input = cx.new(|cx| {
            // Kit treats rows as a minimum. The flexible field can shrink to two
            // lines; a larger minimum puts the caret outside its scroll viewport.
            TextareaState::new(window, cx)
                .rows(2)
                .placeholder("Leave a comment…")
        });
        let table_columns_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("3")
                .min(1.)
                .max(MAX_TABLE_DIMENSION as f64)
                .validate(|value, _| {
                    value.is_empty()
                        || value
                            .parse::<usize>()
                            .is_ok_and(|n| (1..=MAX_TABLE_DIMENSION).contains(&n))
                })
        });
        let table_rows_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("2")
                .min(1.)
                .max(MAX_TABLE_DIMENSION as f64)
                .validate(|value, _| {
                    value.is_empty()
                        || value
                            .parse::<usize>()
                            .is_ok_and(|n| (1..=MAX_TABLE_DIMENSION).contains(&n))
                })
        });
        let summary_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .placeholder("Review summary")
        });
        let export_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("New .json file, as an absolute path")
        });
        let report_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("/path/to/report.json"));
        let mut subscriptions = vec![];
        subscriptions.push(cx.subscribe(
            &report_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.report.path_changed(input.read(cx).value().trim());
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &export_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.export_error = None;
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &palette_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let hits = this.palette_matches(cx);
                    this.palette_index =
                        crate::keyboard::palette_first(&this.palette_enabled(&hits));
                    this.palette_scroll.scroll_to_item(this.palette_index);
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &open_input,
            window,
            |this: &mut Self, state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    this.detect_source_mode(&text, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &draft_input,
            |this: &mut Self, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.edit_draft(state.read(cx).value().to_string(), cx);
                }
            },
        ));
        subscriptions.push(cx.observe(&draft_input, |this: &mut Self, _, cx| {
            this.sync_comment_slash(cx);
        }));
        subscriptions.push(cx.subscribe(
            &table_columns_input,
            |this: &mut Self, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Ok(columns) = state.read(cx).value().parse::<usize>() {
                        this.composer.table_columns = columns;
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &table_rows_input,
            |this: &mut Self, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Ok(rows) = state.read(cx).value().parse::<usize>() {
                        this.composer.table_rows = rows;
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &filter_input,
            |this: &mut Self, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    if !this.browser.filter_grouped(&input.read(cx).value()) {
                        this.filter_files(cx);
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &find_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_hits = this.active.as_ref().map_or_else(Vec::new, |a| {
                        presentation::find(&a.snapshot, &this.find_input.read(cx).value(), 500)
                    });
                    this.search_index = this.search_hits.len();
                    if let Some(v) = &this.viewport {
                        v.borrow_mut().active_search = None;
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &summary_input,
            |this: &mut Self, state, event: &InputEvent, cx| {
                if !this.scoped() && matches!(event, InputEvent::Change) {
                    let value = state.read(cx).value().to_string();
                    if let Some(a) = &mut this.active
                        && a.view.review_summary != value
                    {
                        a.view.review_summary = value;
                        this.review_preview = None;
                        this.schedule_view_save(cx);
                    }
                    cx.notify();
                }
            },
        ));
        subscriptions.push(cx.observe_window_bounds(window, |app, _, cx| {
            app.scope.interrupt();
            cx.notify();
        }));
        subscriptions.push(cx.on_app_quit(|app: &mut Self, cx| {
            app.media.shutdown(None, cx);
            app.flush_on_shutdown(cx)
        }));
        subscriptions.push(cx.on_release(|app: &mut Self, cx| app.media.shutdown(None, cx)));
        subscriptions.push(cx.observe_window_activation(window, |app, window, cx| {
            crate::design::motion::activated(window, cx);
            if !window.is_window_active() {
                app.scope.interrupt();
                app.interrupt_movie(window, cx);
                app.media.suspend_panel();
            }
            // A key may have been released in another window.
            app.byline_press = Default::default();
            app.marker_keys_down.clear();
            app.media.file_keys = Default::default();
            if let Some(d) = &mut app.media.description {
                d.keys = Default::default();
            }
            cx.notify();
        }));
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |app, cx| app.can_close(Some(window), cx))
                .unwrap_or(true)
        });
        let home = crate::home::HomeState::new(&services, window, cx);
        subscriptions.push(cx.subscribe(
            &home.omnibox_input,
            |this: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.home_filter_changed(cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe(
            &home.starred_filter_input,
            |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            },
        ));
        subscriptions.push(
            cx.subscribe(&home.add_repo_input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        );
        cx.observe_window_visibility(window, |app, visibility, window, cx| {
            if !visibility.is_visible() {
                app.scope.interrupt();
                app.stop_inertia(cx);
                app.interrupt_movie(window, cx);
                app.media.suspend_panel();
            }
            if !visibility.is_visible() && app.media.viewer.is_some() {
                app.media.stop_playback();
                for image in app.media.take_retired() {
                    cx.drop_image(image, Some(window));
                }
            }
            cx.notify();
        })
        .detach();
        let mut this = Self {
            scope: Default::default(),
            services,
            registry,
            active: None,
            viewport: None,
            open_input,
            base_input,
            head_input,
            filter_input,
            find_input,
            palette_input,
            composer: ComposerState::new(draft_input, table_columns_input, table_rows_input, cx),
            summary_input,
            export_input,
            report_jump_focus: cx.focus_handle().tab_stop(true),
            report_input,
            report: Default::default(),
            diff_focus: cx.focus_handle().tab_stop(true),
            inline_focus: Default::default(),
            root_focus: cx.focus_handle(),
            byline_press: Default::default(),
            panel: Panel::None,
            chosen_mode: source_mode.clone(),
            source_mode,
            detected: None,
            files_visible: true,
            files_peek: FilesPeek::default(),
            files_peek_close: None,
            files_peek_dwell: None,
            inspector_visible: false,
            files_resize_focus: cx.focus_handle(),
            overview_resize_focus: cx.focus_handle(),
            preferred_widths: PanelWidths::DEFAULT,
            files_width: PanelWidths::DEFAULT.files,
            overview_width: PanelWidths::DEFAULT.overview,
            resizing_panel: None,
            find_visible: false,
            find_next_focus: cx.focus_handle().tab_stop(true),
            dark: settings.dark,
            settings,
            rich_cache: None,
            font_family: font_family.unwrap_or_else(|| {
                if cfg!(target_os = "macos") {
                    "Menlo".into()
                } else {
                    "DejaVu Sans Mono".into()
                }
            }),
            status: WELCOME.into(),
            status_toast: Default::default(),
            theme: None,
            theme_path: None,
            theme_mtime: None,
            themes: vec![],
            theme_task: None,
            loading: false,
            saved_excerpt: None,
            loading_request: None,
            open_failure: None,
            busy: false,
            accepting: false,
            revision_focus: cx.focus_handle(),
            failed_close: false,
            discarding_on_exit: false,
            last_promotion: Installation::Fresh,
            promotion_failed: Default::default(),
            review_preview: None,
            review_revealed_lines: false,
            verdict: Verdict::Comment,
            selected_draft: None,
            line_context: None,
            thread_root: None,
            marker_panel: None,
            marker_keys_down: Default::default(),
            marker_hint: None,
            thread_scroll: ScrollHandle::new(),
            context_busy: false,
            blame_demand: None,
            blame_deferred: None,
            overview_hovered: false,
            overview_focus: cx.focus_handle(),
            reviewed_focus: cx.focus_handle(),
            context_kind: Default::default(),
            context_menu: false,
            quick_menu: None,
            context_anchor: crate::design::AnchorSlot::new(),
            context_menu_focus: cx.focus_handle(),
            context_selector: cx.focus_handle(),
            description_commits: Default::default(),
            comment_page: 0,
            conversation: Default::default(),
            checkpoints: Default::default(),
            artifacts: Default::default(),
            release_filter: None,
            release_reset_focus: cx.focus_handle(),
            group_by_commit: false,
            release_notes: Default::default(),
            releases_pending: None,
            approvals: None,
            gesture: Default::default(),
            smooth_scroll: Default::default(),
            export_context: None,
            export_error: None,
            exporting: false,
            outbox: vec![],
            recent: vec![],
            recent_write: None,
            recent_read: None,
            offered: None,
            last_request: None,
            search_hits: vec![],
            search_index: 0,
            drag_start: None,
            scrollbar_drag: false,
            horizontal_drag: false,
            discard_candidate: None,
            pending_discard: None,
            open_generation: 0,
            open_cancel: Cancellation::default(),
            source_choices: None,
            source_choice_index: 0,
            source_choice_scroll: ScrollHandle::new(),
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            allocator_trim_cancel: Cancellation::default(),
            lookahead: Default::default(),
            highlight_cancel: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            annotations: Arc::default(),
            annotator_results: vec![],
            lens_reports: vec![],
            lenses: Default::default(),
            annotate_cancel: Cancellation::default(),
            revisions: None,
            revisions_cancel: Cancellation::default(),
            draft_saves: HashMap::new(),
            view_task: None,
            view_error: None,
            browser: FileBrowserState::new(
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ),
            panel_focus: cx.focus_handle().tab_stop(false),
            dialog_list: crate::review_panels::PanelList::new(cx),
            scope_focus: cx.focus_handle().tab_stop(true),
            focus_diff_after_install: false,
            return_focus: None,
            scrollbar_hide_task: None,
            palette_index: 0,
            appearance_index: 0,
            appearance_scroll: ScrollHandle::new(),
            appearance_layout: None,
            appearance_generation: 0,
            appearance_keys: Default::default(),
            palette_scroll: ScrollHandle::new(),
            showing_home: false,
            home,
            media: crate::media::MediaView::new(cx),
            _subscriptions: subscriptions,
        };
        if let Some(reference) = this.settings.theme.clone() {
            let welcome = std::mem::take(&mut this.status);
            this.apply_theme(Some(&reference), window, cx);
            this.status = welcome;
        }
        if theme_changed {
            this.save_settings(cx);
        }
        this
    }
    pub(crate) fn skin(&self) -> Skin {
        self.theme
            .as_ref()
            .map(Skin::from_theme)
            .unwrap_or_else(|| Skin::new(self.dark))
    }
    pub(crate) fn interrupt_acceptance(&mut self) {
        if self.accepting {
            self.open_generation += 1;
        }
    }
    pub fn unsaved(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.drafts.iter().any(|d| !d.is_saved()) || a.view.revision > a.view_ack)
    }
    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        // Settings share the SQLite connection with background review saves.
        let settings = self.settings.clone();
        self.queue_write(
            move |s| s.save_settings(settings),
            None,
            "Could not save settings",
            cx,
        );
        cx.notify();
    }
    pub fn schedule_view_save(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        self.interrupt_acceptance();
        if self.panel == Panel::Scope {
            // A save can start and finish between frames of a held confirmation.
            self.scope.interrupt();
            cx.notify();
        }
        self.failed_close = false;
        // Read the canvas anchor at execution time; its newest value appears only after the next paint.
        let Some(a) = &mut self.active else { return };
        a.view.revision = a.view.revision.saturating_add(1);
        let revision = a.view.revision;
        let id = a.snapshot.id.clone();
        let services = self.services.clone();
        self.view_error = None;
        self.view_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let view = this
                .update(cx, |app, _| {
                    app.remember_anchor();
                    app.active
                        .as_ref()
                        .filter(|a| a.snapshot.id == id && a.view.revision == revision)
                        .map(|a| a.view.clone())
                })
                .ok()
                .flatten();
            let Some(view) = view else { return };
            let store_id = id.clone();
            let result = cx
                .background_spawn(async move { services.save_view(&store_id, view) })
                .await;
            let _ = this.update(cx, |app, cx| {
                if let Some(a) = app.active.as_mut().filter(|a| a.snapshot.id == id) {
                    app.view_task = None;
                    match result {
                        Ok(()) => a.view_ack = a.view_ack.max(revision),
                        Err(e) => app.view_error = Some(format!("View not saved: {}", e.message)),
                    }
                }
                cx.notify();
            });
        }));
    }
    pub(crate) fn remember_panel_opener(&mut self, window: &Window, cx: &App) {
        // The floating Files tree disappears behind a dialog. A hover alone
        // shouldn't change where Escape returns someone typing elsewhere.
        let in_picker = self.files_peek.shown() && self.browser.focus.contains_focused(window, cx);
        if self.files_peek.shown() || self.files_peek_dwell.is_some() {
            self.reset_files_peek();
        }
        self.return_focus = if in_picker {
            Some(self.diff_focus.clone())
        } else {
            window.focused(cx)
        };
    }

    pub(crate) fn show_recents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Panel::None {
            self.remember_panel_opener(window, cx);
        }
        self.set_panel(Panel::Recent);
        self.panel_focus.focus(window, cx);
        self.refresh_recent(cx);
        cx.notify();
    }
    pub(crate) fn hide_recent(&mut self, id: Option<SnapshotId>, cx: &mut Context<Self>) {
        self.write_recent(
            move |services| services.hide_recent(id),
            Some("Gone from the recent list. Drafts and saved reviews are kept."),
            cx,
        );
    }
    // Closing the channel releases every waiter, including a newer open that supersedes
    // an earlier waiter. Cancelling a read must never cancel an installed review's write.
    pub(crate) fn wait_for_recent_writes(&self) -> impl Future<Output = ()> + use<> {
        let pending = self.recent_write.clone();
        async move {
            if let Some(pending) = pending {
                pending.closed().await;
            }
        }
    }
    fn write_recent(
        &mut self,
        write: impl FnOnce(&dyn WorkbenchServices) -> Result<(), ServiceError> + Send + 'static,
        success: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.queue_write(write, success, "Could not update recent reviews", cx);
        self.refresh_recent(cx);
    }
    fn queue_write(
        &mut self,
        write: impl FnOnce(&dyn WorkbenchServices) -> Result<(), ServiceError> + Send + 'static,
        success: Option<&'static str>,
        failure: &'static str,
        cx: &mut Context<Self>,
    ) {
        let prior = self.wait_for_recent_writes();
        let (pending, done) = smol::channel::bounded(1);
        self.recent_write = Some(pending);
        let services = self.services.clone();
        let task = cx.background_spawn(async move {
            prior.await;
            let result = write(services.as_ref());
            drop(done);
            result
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                app.status = match (result, success) {
                    // Finishing an unrelated settings write can make Retry Saving
                    // available again for a failed review write.
                    (Ok(()), None) => {
                        if app.panel == Panel::Scope || app.can_retry_saves() {
                            cx.notify();
                        }
                        return;
                    }
                    (Ok(()), Some(message)) => message.into(),
                    (Err(e), _) => format!("{failure}: {}", e.message),
                };
                cx.notify();
            });
        })
        .detach();
    }
    // Home can open before the debounced view write reaches the store.
    pub(crate) fn sync_recent_progress(&mut self) {
        if let Some(active) = &self.active
            && let Some(session) = self.recent.iter_mut().find(|s| s.id == active.snapshot.id)
        {
            (session.reviewed_files, session.total_files) = active.progress;
        }
    }
    pub fn refresh_recent(&mut self, cx: &mut Context<Self>) {
        let s = self.services.clone();
        let writes = self.wait_for_recent_writes();
        // An older Home read may finish after a more recent installation.
        self.recent_read = Some(cx.spawn(async move |this, cx| {
            writes.await;
            let r = cx.background_spawn(async move { s.recent() }).await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(v) = r
                    && !app.install_failed()
                {
                    app.replace_recent(v, cx);
                }
                cx.notify();
            });
        }));
    }
    pub fn refresh_outbox(&mut self, cx: &mut Context<Self>) {
        let s = self.services.clone();
        cx.spawn(async move |this, cx| {
            let r = cx.background_spawn(async move { s.outbox() }).await;
            let _ = this.update(cx, |app, cx| {
                if let Ok(v) = r {
                    app.outbox = v;
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn export_selection(&self) -> Option<SourceSelection> {
        // Stepping to a marker sets a caret, not a source range.
        self.viewport
            .as_ref()?
            .borrow()
            .selection
            .as_ref()
            .filter(|s| s.start != s.end)
            .cloned()
    }

    pub fn begin_export(&mut self, cx: &mut Context<Self>) {
        if self.scoped() {
            return;
        }
        let Some(a) = &self.active else { return };
        let Some(selection) = self.export_selection() else {
            self.status =
                "Source text must be selected first. An export never pulls in a whole repository on its own."
                    .into();
            return;
        };
        match ContextExport::from_drafts(&a.snapshot, selection, &a.drafts) {
            Ok(c) => {
                self.set_panel(Panel::Export);
                self.export_context = Some(Rc::new(c));
            }
            Err(e) => self.status = e,
        }
        cx.notify();
    }
    pub fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scoped() || self.panel != Panel::Export || self.exporting {
            return;
        }
        let Some(context) = self.export_context.clone() else {
            return;
        };
        let path = PathBuf::from(self.export_input.read(cx).value().as_ref());
        if !path.is_absolute() {
            self.export_error = Some(
                "Enter an absolute path for a new file. Existing files are never overwritten."
                    .into(),
            );
            cx.notify();
            return;
        }
        let services = self.services.clone();
        self.exporting = true;
        self.export_error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let payload = (*context).clone();
            let destination = path.clone();
            let r = cx
                .background_spawn(async move { services.export(payload, destination) })
                .await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.exporting = false;
                // Writing can finish after dismissal or after the path changed.
                let current = app
                    .export_context
                    .as_ref()
                    .is_some_and(|c| Rc::ptr_eq(c, &context))
                    && path == std::path::Path::new(app.export_input.read(cx).value().as_ref());
                match r {
                    Ok(()) => {
                        if current {
                            app.command(commands::Command::Cancel, w, cx);
                        }
                        app.status =
                            "Context exported locally. Nothing was sent over the network.".into();
                    }
                    Err(e) if current => app.export_error = Some(e.message),
                    Err(e) => app.status = e.message,
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub fn highlight(&mut self, file: FileId, cx: &mut Context<Self>) {
        let Some(viewport) = self.displayed_viewport() else {
            return;
        };
        let snapshot = viewport.borrow().snapshot.clone();
        let target = Rc::downgrade(&viewport);
        let token = match &mut self.scope.display {
            Some(d) => &mut d.highlight_cancel,
            None => &mut self.highlight_cancel,
        };
        token.store(1, std::sync::atomic::Ordering::Relaxed);
        *token = Default::default();
        if let Some(spans) = self.lookahead.take(&snapshot, &file) {
            viewport.borrow_mut().decorations = spans;
            return;
        }
        let cancel = token.clone();
        let Some(stats) = self.displayed_stats().and_then(|s| s.files.get(&file)) else {
            return;
        };
        let index = stats.index;
        let rows = stats.rows.clone();
        if !rows.has_highlight {
            return;
        }
        let registry = self.registry.clone();
        // Dispatch before returning to GPUI so highlighting can overlap layout.
        let pending = viewport.borrow_mut().begin_highlight(cancel.clone());
        let job_cancel = cancel.clone();
        let task = cx.background_spawn(async move {
            let change = &snapshot.patch.files[index];
            if let Some(hunk) = change.hunks.first()
                && hunk.rows.len() >= 256
            {
                let path = change.display_path();
                let mut preview = Decorations::new();
                for side in [Side::Left, Side::Right] {
                    if rows.highlight[0][side as usize]
                        && let Some(lines) =
                            registry.preview_highlights(&path, hunk, side, &job_cancel)
                    {
                        preview.extend(lines.into_iter().map(|(n, spans)| ((side, n), spans)));
                    }
                }
                pending.preview(&preview);
            }
            pending.publish(highlight_file(&registry, change, &rows, &job_cancel));
        });
        cx.spawn(async move |this, cx| {
            task.await;
            let _ = this.update(cx, |_, cx| {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) == 0
                    && let Some(v) = target.upgrade()
                    && v.borrow_mut().install_highlight()
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
fn highlight_file(
    registry: &Registry,
    file: &diffz_core::patch::FileChange,
    rows: &crate::viewport::RowIndex,
    cancel: &std::sync::atomic::AtomicUsize,
) -> Decorations {
    let mut out = HashMap::new();
    let path = file.display_path();
    if registry.language_name(&path).is_none() {
        return out;
    }
    for (h, eligible) in file.hunks.iter().zip(&rows.highlight) {
        for side in [Side::Left, Side::Right] {
            if !eligible[side as usize] {
                continue;
            }
            if cancel.load(std::sync::atomic::Ordering::Relaxed) != 0 {
                return HashMap::new();
            }
            for (n, line_spans) in
                diffz_core::syntax::highlight_hunk(registry, &path, h, side, cancel)
            {
                if !line_spans.is_empty() {
                    out.insert((side, n), line_spans);
                }
            }
        }
    }
    out
}
static WINDOW_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn window_creation_failed(error: &dyn std::fmt::Display) {
    eprintln!("could not create native window: {error}");
    WINDOW_FAILED.store(true, std::sync::atomic::Ordering::Release);
}

fn finish_window_open<V>(
    result: Result<(AnyWindowHandle, Entity<V>), anyhow::Error>,
) -> Option<(AnyWindowHandle, Entity<V>)> {
    match result {
        Ok(opened) => Some(opened),
        Err(error) => {
            window_creation_failed(&error);
            None
        }
    }
}

fn launch_succeeded() -> bool {
    !WINDOW_FAILED.load(std::sync::atomic::Ordering::Acquire)
}
/// Runs the desktop application. Returns `false` when no window could be created.
pub(crate) fn application_with_activation_token(token: Option<String>) -> gpui_kit::Application {
    let application = gpui_kit::application();
    #[cfg(target_os = "linux")]
    {
        application.with_windowing(WindowingRequest::Windowed(GraphicalEnvironment {
            activation_token: token,
            ..GraphicalEnvironment::detect()
        }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = token;
        application
    }
}

pub fn launch(services: Arc<dyn WorkbenchServices>, mut options: LaunchOptions) -> bool {
    application_with_activation_token(options.initial_activation_token.take())
        .with_assets(crate::icons::Assets)
        .run(move |cx| {
            diffz_core::timing::mark("gpui run");
            // Read the initial source while the native window and component layer initialize.
            let initial_cancel = Cancellation::default();
            let cancel = initial_cancel.clone();
            let initial_services = services.clone();
            let mut excerpt_rx = None;
            let initial_task = options.initial.clone().map(|request| {
                let (excerpt, rx) = source::excerpt_channel(&request).unzip();
                excerpt_rx = rx;
                cx.background_executor().spawn(async move {
                    initial_services.preview_with_excerpt(request, cancel, excerpt)
                })
            });
            gpui_kit::init(cx);
            commands::bind(cx);
            cx.on_app_quit(crate::media::MediaView::drain).detach();
            cx.set_menus(commands::menus());
            cx.activate(true);
            crate::theme::configure_typography(cx, options.font_family.as_deref());
            Theme::change(ThemeMode::Dark, None, cx);
            Theme::update(cx, |theme| {
                theme.cursor_blink = theme.cursor_blink.with_idle_timeout(Duration::from_secs(5));
            });
            cx.set_window_appearance(Some(WindowAppearance::Dark));
            let options_window = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1360.), px(900.)),
                    cx,
                ))),
                window_min_size: Some(size(px(780.), px(520.))),
                #[cfg(target_os = "linux")]
                app_id: Some("io.github.zzwong.Diffz".to_string()),
                ..gpui_kit::component::TitleBar::window_options()
            };
            let handoffs = options.handoffs;
            cx.spawn(async move |cx| {
                let result = cx.update(|cx| {
                    gpui_kit::open_window(options_window, cx, |window, cx| {
                        diffz_core::timing::mark("window");
                        window.set_window_title("diffz");
                        crate::magnify::apply_debug_magnification(window);
                        let view = cx.new(|cx| {
                            Workbench::new(
                                services,
                                options.registry,
                                options.font_family,
                                options.theme,
                                window,
                                cx,
                            )
                        });
                        Workbench::bind_quit(&view, cx);
                        match options.initial.zip(initial_task) {
                            Some((request, task)) => {
                                view.update(cx, |app, cx| {
                                    app.open_pending(
                                        request,
                                        false,
                                        Some((initial_cancel, task)),
                                        cx,
                                    );
                                    if let Some(rx) = excerpt_rx {
                                        app.watch_excerpt(rx, cx);
                                    }
                                });
                                view.read(cx).diff_focus.clone().focus(window, cx);
                            }
                            None => view.update(cx, |app, cx| {
                                let recent = app.services.recent().unwrap_or_default();
                                let last_opened = recent.first().map(|r| r.updated_at);
                                let now = crate::home_state::now_unix_secs();
                                if app
                                    .settings
                                    .home
                                    .should_open_home_on_launch(last_opened, now)
                                {
                                    app.enter_home(window, cx);
                                } else if let Some(first) = recent.first() {
                                    app.open(OpenRequest::Resume(first.id.clone()), false, cx);
                                } else {
                                    app.enter_home(window, cx);
                                }
                            }),
                        }
                        view.update(cx, |app, cx| {
                            app.saturate_frames(profile::SATURATE_FRAMES, window, cx)
                        });
                        view
                    })
                });
                let (window, workbench) = match finish_window_open(result.await) {
                    Some(opened) => opened,
                    None => {
                        cx.update(|cx| cx.quit());
                        return;
                    }
                };
                let Some(handoffs) = handoffs else {
                    return;
                };
                while let Ok(mut handoff) = handoffs.recv().await {
                    // Classify at actual UI use, not bridge time. Supported external
                    // context (even locally expired) suppresses only this handoff's
                    // later generic activation. Submission is not proof of focus.
                    let Ok(activation) = window.update(cx, |_, window, _| {
                        let supported = window.supports_activation_token();
                        activation::activate_external(
                            handoff.activation_token.take(),
                            handoff.accepted_at,
                            Instant::now(),
                            supported,
                            |token| window.activate_window_with_token(token),
                        )
                    }) else {
                        break;
                    };
                    // The view of a review just opened saves a moment later; wait for saves
                    // like that instead of refusing the request.
                    for _ in 0..50 {
                        if workbench.read_with(cx, |app, cx| app.handoff_blocker(cx).is_none()) {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(100))
                            .await;
                    }
                    let Ok(result) = window.update(cx, |_, window, cx| {
                        activation.activate_later(|| {
                            window.activate_window();
                            cx.activate(true);
                        });
                        workbench.update(cx, |app, cx| app.take_handoff(handoff.request, cx))
                    }) else {
                        // Dropped unanswered, so the sender starts a window of its own.
                        break;
                    };
                    (handoff.reply)(result);
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
    launch_succeeded()
}

#[cfg(test)]
mod launch_failure_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn window_creation_failure_keeps_launch_false() {
        WINDOW_FAILED.store(false, std::sync::atomic::Ordering::Release);
        assert!(launch_succeeded());
        let failure = anyhow::anyhow!("synthetic native window failure");
        assert!(finish_window_open::<Workbench>(Err(failure)).is_none());
        assert!(!launch_succeeded());
        WINDOW_FAILED.store(false, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(test)]
mod performance_tests {
    use super::*;

    fn snapshot(path: &str, lines: &str, count: usize) -> Snapshot {
        let patch = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n{lines}"
        );
        Snapshot::new(
            "test".into(),
            diffz_core::patch::parse_patch(patch.as_bytes(), Default::default()).unwrap(),
            None,
            vec![],
        )
    }

    #[::core::prelude::v1::test]
    fn patch_stats_preserve_counts_and_file_order() {
        let data = b"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1,2 +1,3 @@\n context\n-old\n+new\n+more\n@@ -9 +10,0 @@\n-gone\ndiff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -0,0 +1 @@\n+extra\n";
        let s = Snapshot::new(
            "counts".into(),
            diffz_core::patch::parse_patch(data, Default::default()).unwrap(),
            None,
            vec![],
        );
        let stats = PatchStats::new(&s);
        assert_eq!(stats.totals, (3, 2));
        for (i, f) in s.patch.files.iter().enumerate() {
            let entry = &stats.files[&f.id];
            assert_eq!(entry.index, i);
            assert_eq!((entry.added, entry.removed), (f.additions(), f.deletions()));
        }
    }

    #[::core::prelude::v1::test]
    fn plain_files_do_not_allocate_decoration_entries() {
        let s = snapshot("a.txt", "+plain text\n+another line\n", 2);
        assert!(
            highlight_file(
                &Registry::builtin(),
                &s.patch.files[0],
                &crate::viewport::RowIndex::new(&s.patch.files[0]),
                &std::sync::atomic::AtomicUsize::new(0)
            )
            .is_empty()
        );
    }

    #[::core::prelude::v1::test]
    fn cancelled_highlighting_drops_pending_decorations() {
        let s = snapshot("a.rs", "+fn main() {}\n", 1);
        assert!(
            highlight_file(
                &Registry::builtin(),
                &s.patch.files[0],
                &crate::viewport::RowIndex::new(&s.patch.files[0]),
                &std::sync::atomic::AtomicUsize::new(1)
            )
            .is_empty()
        );
    }

    #[cfg(feature = "syntax")]
    #[::core::prelude::v1::test]
    fn highlighted_files_keep_only_nonempty_spans() {
        let s = snapshot("a.rs", "+fn main() {}\n+\n", 2);
        let decorations = highlight_file(
            &Registry::builtin(),
            &s.patch.files[0],
            &crate::viewport::RowIndex::new(&s.patch.files[0]),
            &std::sync::atomic::AtomicUsize::new(0),
        );
        assert!(!decorations[&(Side::Right, 1)].is_empty());
        assert!(!decorations.contains_key(&(Side::Right, 2)));
    }
}

#[cfg(test)]
mod artifacts_test;
#[cfg(test)]
mod checkpoints_test;
#[cfg(test)]
mod chrome_test;
#[cfg(test)]
mod commits_test;
#[cfg(test)]
mod composer_test;
#[cfg(test)]
mod context_panel_test;
#[cfg(all(test, unix))]
#[path = "../../adapters/tests/support/entire_fixture.rs"]
mod entire_fixture;
#[cfg(all(test, unix))]
#[path = "../../adapters/tests/support/fake_cli.rs"]
mod fake_cli;
#[cfg(test)]
mod lens_test;
#[cfg(test)]
mod links_test;
#[cfg(test)]
mod media_test;
#[cfg(test)]
mod motion_test;
#[cfg(test)]
mod panels_test;
#[cfg(test)]
mod progress_test;
#[cfg(test)]
mod revisions_test;
#[cfg(test)]
mod rich_ownership_test;
#[cfg(all(test, unix))]
mod scope_test;
#[cfg(test)]
mod smooth_scroll_test;
#[cfg(test)]
mod source_test;
#[cfg(test)]
mod status_test;
#[cfg(test)]
mod switch_test;
pub(crate) const WELCOME: &str = "Open a hosted review, fixture, patch, or local Git comparison.";
