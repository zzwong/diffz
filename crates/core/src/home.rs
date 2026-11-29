//! Home preferences, saved repositories, and launch behavior.
use crate::domain::ProviderId;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const MAX_LOCAL_REPOS: usize = 20;
const SECONDS_PER_DAY: i64 = 86_400;

/// What launching `diffz` with no source arguments opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchBehavior {
    #[default]
    AlwaysHome,
    HomeAfter24h,
    ResumeLast,
}

/// A remote repository pinned or saved to the Home sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedRepo {
    #[serde(default = "default_github_provider")]
    pub provider: ProviderId,
    pub slug: String,
    #[serde(default)]
    pub local_path: Option<PathBuf>,
}

fn default_github_provider() -> ProviderId {
    ProviderId::GITHUB
}

impl SavedRepo {
    /// Normalizes `owner/repo` (or nested `group/sub/project` for GitLab), stripping `.git`
    /// and rejecting invalid, empty, traversal, or whitespace-containing segments.
    pub fn normalize_slug(input: &str) -> Option<String> {
        let trimmed = input.trim().trim_end_matches('/');
        let trimmed = trimmed.strip_suffix(".git").unwrap_or(trimmed);
        if trimmed.is_empty() || trimmed.len() > 255 {
            return None;
        }
        let segments: Vec<&str> = trimmed.split('/').collect();
        if segments.len() < 2 {
            return None;
        }
        for seg in &segments {
            if seg.is_empty()
                || *seg == "."
                || *seg == ".."
                || seg.len() > 100
                || !seg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                return None;
            }
        }
        Some(segments.join("/"))
    }
}

/// User-configurable Home layout and discovery preferences stored inside `Settings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeSettings {
    pub show_saved: bool,
    pub show_starred: bool,
    pub show_local: bool,
    pub show_briefing: bool,
    pub show_continue_strip: bool,
    pub show_gitlab: bool,
    pub launch: LaunchBehavior,
    pub saved_repos: Vec<SavedRepo>,
    pub recent_local_repos: Vec<PathBuf>,
}

impl Default for HomeSettings {
    fn default() -> Self {
        Self {
            show_saved: true,
            show_starred: true,
            show_local: true,
            show_briefing: true,
            show_continue_strip: true,
            show_gitlab: true,
            launch: LaunchBehavior::AlwaysHome,
            saved_repos: Vec::new(),
            recent_local_repos: Vec::new(),
        }
    }
}

impl HomeSettings {
    /// Saves or updates a repository on Home, deduping case-insensitively on `(provider, slug)`.
    /// Preserves an existing `local_path` when `local_path` is `None`.
    pub fn add_saved_repo(
        &mut self,
        provider: ProviderId,
        slug: &str,
        local_path: Option<PathBuf>,
    ) -> Option<String> {
        let normalized = SavedRepo::normalize_slug(slug)?;
        if let Some(existing) = self
            .saved_repos
            .iter_mut()
            .find(|r| r.provider == provider && r.slug.eq_ignore_ascii_case(&normalized))
        {
            existing.slug = normalized.clone();
            if local_path.is_some() {
                existing.local_path = local_path;
            }
        } else {
            self.saved_repos.push(SavedRepo {
                provider,
                slug: normalized.clone(),
                local_path,
            });
        }
        Some(normalized)
    }

    /// Removes a saved repository matching `(provider, slug)` case-insensitively.
    pub fn remove_saved_repo(&mut self, provider: &ProviderId, slug: &str) -> bool {
        let Some(normalized) = SavedRepo::normalize_slug(slug) else {
            return false;
        };
        let before = self.saved_repos.len();
        self.saved_repos
            .retain(|r| !(r.provider == *provider && r.slug.eq_ignore_ascii_case(&normalized)));
        self.saved_repos.len() < before
    }

    /// Associates or clears a local checkout path for an existing saved repository.
    pub fn link_local_repo(
        &mut self,
        provider: &ProviderId,
        slug: &str,
        local_path: Option<PathBuf>,
    ) -> bool {
        let Some(normalized) = SavedRepo::normalize_slug(slug) else {
            return false;
        };
        if let Some(repo) = self
            .saved_repos
            .iter_mut()
            .find(|r| r.provider == *provider && r.slug.eq_ignore_ascii_case(&normalized))
        {
            repo.local_path = local_path;
            true
        } else {
            false
        }
    }

    /// Records a local repository path as most recently used, deduping and capping at 20.
    pub fn record_local_repo(&mut self, path: PathBuf) {
        self.recent_local_repos.retain(|p| p != &path);
        self.recent_local_repos.insert(0, path);
        self.recent_local_repos.truncate(MAX_LOCAL_REPOS);
    }

    /// Returns `true` when launching with no arguments should open Home instead of resuming.
    pub fn should_open_home_on_launch(&self, last_opened_unix: Option<i64>, now_unix: i64) -> bool {
        match self.launch {
            LaunchBehavior::AlwaysHome => true,
            LaunchBehavior::ResumeLast => last_opened_unix.is_none(),
            LaunchBehavior::HomeAfter24h => {
                last_opened_unix.is_none_or(|t| now_unix.saturating_sub(t) >= SECONDS_PER_DAY)
            }
        }
    }
}
