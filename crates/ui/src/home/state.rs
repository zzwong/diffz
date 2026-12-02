//! Pure UI state and list-building helpers for the Git Home view.
use diffz_core::{
    domain::ProviderId,
    home::{
        HomeCache, HomeSettings, LaunchBehavior, LocalRepoSummary, ProviderHealth, QueueBucket,
        RemotePrSummary, SavedRepo, StarredRepo, ToolStatus,
    },
    provider::{OpenRequest, RecentSession},
    review::{OutboxEntry, OutboxState},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HomeNav {
    #[default]
    Inbox,
    Continue,
    NeedsReview,
    MyPrs,
    LocalGit,
    Repo {
        provider: ProviderId,
        slug: String,
    },
}

#[derive(Debug, Clone)]
pub enum HomeRow {
    Pr(RemotePrSummary),
    Continue(RecentSession),
    Local(LocalRepoSummary),
}

impl HomeRow {
    pub(super) fn open_request(&self) -> OpenRequest {
        match self {
            Self::Pr(pr) => OpenRequest::Remote {
                provider: pr.provider.clone(),
                address: pr.address.clone(),
            },
            Self::Continue(session) => OpenRequest::Resume(session.id.clone()),
            Self::Local(repo) => OpenRequest::LocalWorktree(repo.path.clone()),
        }
    }
}

impl PartialEq for HomeRow {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Pr(a), Self::Pr(b)) => a == b,
            (Self::Continue(a), Self::Continue(b)) => {
                a.id == b.id
                    && a.title == b.title
                    && a.updated_at == b.updated_at
                    && a.draft_count == b.draft_count
                    && a.reviewed_files == b.reviewed_files
                    && a.total_files == b.total_files
                    && a.provider == b.provider
                    && a.repo_slug == b.repo_slug
                    && a.pr_number == b.pr_number
                    && a.head_oid == b.head_oid
                    && a.local_path == b.local_path
            }
            (Self::Local(a), Self::Local(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for HomeRow {}

pub fn clamp_selection(selected: usize, len: usize) -> usize {
    if len == 0 { 0 } else { selected.min(len - 1) }
}

pub fn local_repo_count(settings: &HomeSettings) -> usize {
    let mut seen = HashSet::new();
    for path in settings.recent_local_repos.iter().chain(
        settings
            .saved_repos
            .iter()
            .filter_map(|r| r.local_path.as_ref()),
    ) {
        seen.insert(path);
    }
    seen.len()
}

pub fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub fn format_relative_age(updated_at: i64, now_unix: i64) -> String {
    if updated_at <= 0 {
        return String::new();
    }
    let delta = now_unix.saturating_sub(updated_at);
    if delta < 60 {
        "just now".into()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else {
        format!("{}d ago", delta / 86_400)
    }
}

pub fn pending_outbox_count(outbox: &[OutboxEntry]) -> usize {
    outbox
        .iter()
        .filter(|e| {
            matches!(
                e.state,
                OutboxState::Prepared | OutboxState::InFlight | OutboxState::UnknownOutcome
            )
        })
        .count()
}

pub fn needs_github_signin(health: &[ProviderHealth]) -> bool {
    health.iter().any(|h| {
        h.tool == "gh" && matches!(h.status, ToolStatus::Unauthenticated | ToolStatus::Missing)
    })
}

pub fn inbox_counts(cache: &HomeCache, show_gitlab: bool) -> (usize, usize, usize) {
    let mut total = 0usize;
    let mut needs = 0usize;
    let mut mine = 0usize;
    for pr in &cache.inbox {
        if !show_gitlab && pr.provider == ProviderId::GITLAB {
            continue;
        }
        if matches!(
            pr.bucket,
            QueueBucket::NeedsReview | QueueBucket::MyPrs | QueueBucket::Mentioned
        ) {
            total += 1;
        }
        match pr.bucket {
            QueueBucket::NeedsReview => needs += 1,
            QueueBucket::MyPrs => mine += 1,
            QueueBucket::Mentioned | QueueBucket::RepoOpen => {}
        }
    }
    (total, needs, mine)
}

pub fn filter_starred<'a>(
    starred: &'a [StarredRepo],
    saved: &[SavedRepo],
    query: &str,
    show_gitlab: bool,
) -> Vec<&'a StarredRepo> {
    let q = query.trim().to_ascii_lowercase();
    starred
        .iter()
        .filter(|repo| {
            if !show_gitlab && repo.provider == ProviderId::GITLAB {
                return false;
            }
            let already_saved = saved
                .iter()
                .any(|s| s.provider == repo.provider && s.slug.eq_ignore_ascii_case(&repo.slug));
            if already_saved {
                return false;
            }
            q.is_empty()
                || repo.slug.to_ascii_lowercase().contains(&q)
                || repo.description.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

fn pr_matches(pr: &RemotePrSummary, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    pr.title.to_ascii_lowercase().contains(q)
        || pr.repo_slug.to_ascii_lowercase().contains(q)
        || pr.author.to_ascii_lowercase().contains(q)
        || pr.number.to_string().contains(q)
}

pub fn build_home_rows(
    nav: &HomeNav,
    query: &str,
    settings: &HomeSettings,
    cache: &HomeCache,
    recent: &[RecentSession],
    local_summaries: &HashMap<PathBuf, LocalRepoSummary>,
) -> Vec<(Option<&'static str>, HomeRow)> {
    let q = query.trim().to_ascii_lowercase();
    let allow_pr = |pr: &RemotePrSummary| {
        (settings.show_gitlab || pr.provider != ProviderId::GITLAB) && pr_matches(pr, &q)
    };
    let mut out = Vec::new();
    match nav {
        HomeNav::Inbox => {
            for (bucket, label) in [
                (QueueBucket::NeedsReview, "Needs your review"),
                (QueueBucket::MyPrs, "Your PRs"),
                (QueueBucket::Mentioned, "Mentioned"),
            ] {
                for pr in cache
                    .inbox
                    .iter()
                    .filter(|p| p.bucket == bucket && allow_pr(p))
                {
                    out.push((Some(label), HomeRow::Pr(pr.clone())));
                }
            }
        }
        HomeNav::NeedsReview => {
            for pr in cache
                .inbox
                .iter()
                .filter(|p| p.bucket == QueueBucket::NeedsReview && allow_pr(p))
            {
                out.push((None, HomeRow::Pr(pr.clone())));
            }
        }
        HomeNav::MyPrs => {
            for pr in cache
                .inbox
                .iter()
                .filter(|p| p.bucket == QueueBucket::MyPrs && allow_pr(p))
            {
                out.push((None, HomeRow::Pr(pr.clone())));
            }
        }
        HomeNav::Continue => {
            for s in recent {
                let matches = q.is_empty()
                    || s.title.to_ascii_lowercase().contains(&q)
                    || s.repo_slug
                        .as_deref()
                        .is_some_and(|slug| slug.to_ascii_lowercase().contains(&q));
                if matches {
                    out.push((None, HomeRow::Continue(s.clone())));
                }
            }
        }
        HomeNav::LocalGit => {
            let mut seen = HashSet::new();
            let paths = settings.recent_local_repos.iter().chain(
                settings
                    .saved_repos
                    .iter()
                    .filter_map(|r| r.local_path.as_ref()),
            );
            for path in paths {
                if !seen.insert(path.clone()) {
                    continue;
                }
                let summary =
                    local_summaries
                        .get(path)
                        .cloned()
                        .unwrap_or_else(|| LocalRepoSummary {
                            path: path.clone(),
                            branch: String::new(),
                            dirty_count: 0,
                            staged_count: 0,
                            ahead_count: 0,
                            changed_files: Vec::new(),
                            error: None,
                        });
                let matches = q.is_empty()
                    || summary
                        .path
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(&q)
                    || summary.branch.to_ascii_lowercase().contains(&q);
                if matches {
                    out.push((None, HomeRow::Local(summary)));
                }
            }
        }
        HomeNav::Repo { provider, slug } => {
            for s in recent.iter().filter(|s| {
                s.provider.as_ref() == Some(provider)
                    && s.repo_slug
                        .as_deref()
                        .is_some_and(|rs| rs.eq_ignore_ascii_case(slug))
            }) {
                if q.is_empty() || s.title.to_ascii_lowercase().contains(&q) {
                    out.push((Some("Saved reviews"), HomeRow::Continue(s.clone())));
                }
            }
            let key = HomeCache::repo_key(provider, slug);
            if let Some(prs) = cache.repo_prs.get(&key) {
                for pr in prs.iter().filter(|p| allow_pr(p)) {
                    out.push((Some("Open pull requests"), HomeRow::Pr(pr.clone())));
                }
            }
        }
    }
    out
}

/// Returns `(visible, is_overlay)` for the right-hand Home Briefing pane.
pub fn briefing_visible(
    show_briefing: bool,
    overlay_open: bool,
    viewport_width: f32,
) -> (bool, bool) {
    if viewport_width < 1100.0 {
        (overlay_open, true)
    } else {
        (show_briefing, false)
    }
}

/// Returns `true` when clicking a Home row should open the diff directly.
pub fn click_opens_directly(show_briefing: bool, click_count: usize) -> bool {
    !show_briefing || click_count >= 2
}

/// Resets Home layout toggles and launch policy to defaults while preserving saved/local repos.
pub fn reset_home_layout_defaults(home: &mut HomeSettings) {
    let defaults = HomeSettings::default();
    home.show_saved = defaults.show_saved;
    home.show_starred = defaults.show_starred;
    home.show_local = defaults.show_local;
    home.show_briefing = defaults.show_briefing;
    home.show_continue_strip = defaults.show_continue_strip;
    home.show_gitlab = defaults.show_gitlab;
    home.launch = LaunchBehavior::AlwaysHome;
}
