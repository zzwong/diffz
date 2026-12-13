//! Home preferences: slug normalization, saved and local repositories, launch policy,
//! and backwards-compatible loading of settings and recent sessions.

use diffz_core::{
    domain::{FileIconColor, Motion, ProviderId, Settings, SnapshotId},
    home::{HomeSettings, LaunchBehavior, SavedRepo},
    provider::RecentSession,
};
use std::path::{Path, PathBuf};

const DAY: i64 = 86_400;

fn path(p: &str) -> PathBuf {
    PathBuf::from(p)
}

fn assert_normalizes(input: &str, expected: &str) {
    let got = SavedRepo::normalize_slug(input);
    assert_eq!(got.as_deref(), Some(expected), "{input:?}");
}

fn assert_rejects(input: &str) {
    let got = SavedRepo::normalize_slug(input);
    assert_eq!(got, None, "{input:?} must be rejected");
}

// ---------------------------------------------------------------------------
// SavedRepo::normalize_slug
// ---------------------------------------------------------------------------

#[test]
fn normalize_slug_accepts_owner_repo() {
    assert_normalizes("owner/repo", "owner/repo");
}

#[test]
fn normalize_slug_accepts_nested_gitlab_groups() {
    assert_normalizes("group/subgroup/project", "group/subgroup/project");
    assert_normalizes("a/b/c/d/e", "a/b/c/d/e");
}

#[test]
fn normalize_slug_strips_git_suffix() {
    assert_normalizes("owner/repo.git", "owner/repo");
    assert_normalizes("group/sub/project.git", "group/sub/project");
}

#[test]
fn normalize_slug_trims_trailing_slashes_and_surrounding_space() {
    assert_normalizes("owner/repo/", "owner/repo");
    assert_normalizes("owner/repo///", "owner/repo");
    assert_normalizes("  owner/repo  ", "owner/repo");
    // Space goes first, then trailing slashes, then the `.git` suffix.
    assert_normalizes(" owner/repo.git/ ", "owner/repo");
}

#[test]
fn normalize_slug_rejects_empty_and_single_segment() {
    for input in ["", "   ", "/", "//", "owner", "owner/", "owner "] {
        assert_rejects(input);
    }
}

#[test]
fn normalize_slug_rejects_traversal_and_empty_segments() {
    for input in [
        "owner/..",
        "../repo",
        "owner/../repo",
        "owner/./repo",
        "./repo",
        "owner//repo",
        "/owner/repo",
    ] {
        assert_rejects(input);
    }
}

#[test]
fn normalize_slug_rejects_whitespace_and_invalid_characters() {
    for input in [
        "own er/repo",
        "owner/re po",
        "owner/re$po",
        "owner/repo!",
        "owner/re:po",
        "owner/#repo",
        "ow ner/repo",
    ] {
        assert_rejects(input);
    }
}

#[test]
fn normalize_slug_enforces_segment_and_total_length() {
    let ok_segment = "a".repeat(100);
    let long_segment = "a".repeat(101);
    let at_limit = format!("owner/{ok_segment}");
    assert_normalizes(&at_limit, &at_limit);

    let too_long = format!("owner/{long_segment}");
    assert_rejects(&too_long);

    // Three maximal segments each fit, but the whole slug exceeds 255 bytes.
    let total = format!("{0}/{0}/{0}", "a".repeat(100));
    assert!(total.len() > 255);
    assert_rejects(&total);
}

#[test]
fn normalize_slug_allows_dots_dashes_and_underscores_inside_segments() {
    assert_normalizes("my-org/my_repo.js", "my-org/my_repo.js");
}

// ---------------------------------------------------------------------------
// HomeSettings defaults and backwards-compatible deserialization
// ---------------------------------------------------------------------------

#[test]
fn home_settings_defaults_show_everything_and_open_home() {
    let home = HomeSettings::default();
    assert!(home.show_saved);
    assert!(home.show_starred);
    assert!(home.show_local);
    assert!(home.show_briefing);
    assert!(home.show_continue_strip);
    assert!(home.show_gitlab);
    assert_eq!(home.launch, LaunchBehavior::AlwaysHome);
    assert!(home.saved_repos.is_empty());
    assert!(home.recent_local_repos.is_empty());
}

#[test]
fn settings_without_home_field_deserializes_to_defaults() {
    let legacy = r#"{
        "split": true,
        "wrap": false,
        "font_size": 16.0,
        "dark": false,
        "theme": "solarized",
        "rich": false,
        "rich_inline": true,
        "saved_replies": [{"title": "nit", "body": "Please explain."}]
    }"#;
    let settings: Settings = serde_json::from_str(legacy).unwrap();

    // Stored non-home fields survive the round trip.
    assert!(settings.split);
    assert_eq!(settings.wrap, Some(false));
    assert_eq!(settings.font_size, 16.0);
    assert!(!settings.dark);
    assert_eq!(settings.theme.as_deref(), Some("solarized"));
    assert_eq!(settings.file_icon_color, FileIconColor::Selected);
    assert_eq!(settings.motion, Motion::Snappy);
    assert!(!settings.rich);
    assert!(settings.rich_inline);
    assert_eq!(settings.saved_replies.len(), 1);

    // The missing `home` field loads as the defaults, keeping the file usable.
    assert_eq!(settings.home, HomeSettings::default());
}

#[test]
fn appearance_and_launch_choices_keep_their_stored_names() {
    use FileIconColor::{Always, Never, Selected};
    use LaunchBehavior::{AlwaysHome, HomeAfter24h, ResumeLast};

    for (color, icon, launch, policy) in [
        (Always, "always", ResumeLast, "resume_last"),
        (Never, "never", HomeAfter24h, "home_after24h"),
        (Selected, "selected", AlwaysHome, "always_home"),
    ] {
        let data = serde_json::json!({"file_icon_color": icon, "home": {"launch": policy}});
        let settings: Settings = serde_json::from_value(data).unwrap();
        assert_eq!(settings.file_icon_color, color);
        assert_eq!(settings.home.launch, launch);
        let saved = serde_json::to_value(settings).unwrap();
        assert_eq!(saved["file_icon_color"], icon);
        assert_eq!(saved["home"]["launch"], policy);
    }
}

#[test]
fn malformed_settings_still_fail_to_load() {
    for json in [
        r#"{"file_icon_color":false}"#,
        r#"{"home":{"launch":null}}"#,
        r#"{"file_icon_color":"future","split":"yes"}"#,
    ] {
        assert!(serde_json::from_str::<Settings>(json).is_err(), "{json}");
    }
}

#[test]
fn empty_settings_json_deserializes_to_defaults() {
    let settings: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings, Settings::default());
    assert_eq!(settings.home, HomeSettings::default());
}

#[test]
fn home_settings_deserializes_partial_fields_and_defaults_the_rest() {
    let json = r#"{"launch":"resume_last","show_gitlab":false}"#;
    let home: HomeSettings = serde_json::from_str(json).unwrap();
    assert_eq!(home.launch, LaunchBehavior::ResumeLast);
    assert!(!home.show_gitlab);
    assert!(home.show_saved);
    assert!(home.show_briefing);
    assert!(home.saved_repos.is_empty());
    assert!(home.recent_local_repos.is_empty());
}

#[test]
fn legacy_saved_repo_entry_defaults_provider_to_github() {
    let json = r#"{"saved_repos":[{"slug":"owner/repo"}]}"#;
    let home: HomeSettings = serde_json::from_str(json).unwrap();
    assert_eq!(home.saved_repos.len(), 1);
    assert_eq!(home.saved_repos[0].provider, ProviderId::GITHUB);
    assert_eq!(home.saved_repos[0].slug, "owner/repo");
    assert_eq!(home.saved_repos[0].local_path, None);
}

// ---------------------------------------------------------------------------
// add_saved_repo
// ---------------------------------------------------------------------------

#[test]
fn add_saved_repo_normalizes_the_slug() {
    let mut home = HomeSettings::default();
    let added = home.add_saved_repo(ProviderId::GITLAB, "  group/sub/project.git/  ", None);
    assert_eq!(added.as_deref(), Some("group/sub/project"));
    assert_eq!(home.saved_repos.len(), 1);
    assert_eq!(home.saved_repos[0].slug, "group/sub/project");
    assert_eq!(home.saved_repos[0].provider, ProviderId::GITLAB);
    assert_eq!(home.saved_repos[0].local_path, None);
}

#[test]
fn add_saved_repo_rejects_invalid_slugs_without_mutating() {
    let mut home = HomeSettings::default();
    for slug in ["", "owner", "owner/../repo", "own er/repo"] {
        let added = home.add_saved_repo(ProviderId::GITHUB, slug, None);
        assert_eq!(added, None, "{slug:?} must be rejected");
    }
    assert!(home.saved_repos.is_empty());
}

#[test]
fn add_saved_repo_dedupes_case_insensitively_on_provider_and_slug() {
    let mut home = HomeSettings::default();
    let first = home.add_saved_repo(ProviderId::GITHUB, "Owner/Repo", None);
    let second = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", None);
    let third = home.add_saved_repo(ProviderId::GITHUB, "OWNER/REPO.git", None);

    assert_eq!(first.as_deref(), Some("Owner/Repo"));
    assert_eq!(second.as_deref(), Some("owner/repo"));
    assert_eq!(third.as_deref(), Some("OWNER/REPO"));
    assert_eq!(home.saved_repos.len(), 1);
    // The most recent spelling wins.
    assert_eq!(home.saved_repos[0].slug, "OWNER/REPO");
}

#[test]
fn add_saved_repo_keeps_the_same_slug_under_different_providers() {
    let mut home = HomeSettings::default();
    let github = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", None);
    let gitlab = home.add_saved_repo(ProviderId::GITLAB, "owner/repo", None);
    let entire = home.add_saved_repo(ProviderId::ENTIRE, "owner/repo", None);

    assert!(github.is_some());
    assert!(gitlab.is_some());
    assert!(entire.is_some());
    assert_eq!(home.saved_repos.len(), 3);
    assert_eq!(home.saved_repos[0].provider, ProviderId::GITHUB);
    assert_eq!(home.saved_repos[1].provider, ProviderId::GITLAB);
    assert_eq!(home.saved_repos[2].provider, ProviderId::ENTIRE);
}

#[test]
fn add_saved_repo_preserves_existing_local_path_when_none_is_passed() {
    let mut home = HomeSettings::default();
    let first = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", Some(path("/src")));
    let second = home.add_saved_repo(ProviderId::GITHUB, "OWNER/REPO", None);
    assert!(first.is_some());
    assert!(second.is_some());

    assert_eq!(home.saved_repos.len(), 1);
    let linked = home.saved_repos[0].local_path.as_deref();
    assert_eq!(linked, Some(Path::new("/src")));
}

#[test]
fn add_saved_repo_replaces_local_path_when_some_is_passed() {
    let mut home = HomeSettings::default();
    let first = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", Some(path("/old")));
    let second = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", Some(path("/new")));
    assert!(first.is_some());
    assert!(second.is_some());

    assert_eq!(home.saved_repos.len(), 1);
    let linked = home.saved_repos[0].local_path.as_deref();
    assert_eq!(linked, Some(Path::new("/new")));
}

// ---------------------------------------------------------------------------
// remove_saved_repo
// ---------------------------------------------------------------------------

#[test]
fn remove_saved_repo_matches_case_insensitively_and_normalizes() {
    let mut home = HomeSettings::default();
    let first = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", None);
    let second = home.add_saved_repo(ProviderId::GITHUB, "owner/other", None);
    assert!(first.is_some());
    assert!(second.is_some());

    assert!(home.remove_saved_repo(&ProviderId::GITHUB, "OWNER/REPO.git/"));
    assert_eq!(home.saved_repos.len(), 1);
    assert_eq!(home.saved_repos[0].slug, "owner/other");
}

#[test]
fn remove_saved_repo_respects_the_provider() {
    let mut home = HomeSettings::default();
    let github = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", None);
    let gitlab = home.add_saved_repo(ProviderId::GITLAB, "owner/repo", None);
    assert!(github.is_some());
    assert!(gitlab.is_some());

    assert!(home.remove_saved_repo(&ProviderId::GITLAB, "owner/repo"));
    assert_eq!(home.saved_repos.len(), 1);
    assert_eq!(home.saved_repos[0].provider, ProviderId::GITHUB);
    // The GitLab entry is already gone.
    assert!(!home.remove_saved_repo(&ProviderId::GITLAB, "owner/repo"));
}

#[test]
fn remove_saved_repo_returns_false_for_invalid_or_missing_slug() {
    let mut home = HomeSettings::default();
    let saved = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", None);
    assert!(saved.is_some());

    assert!(!home.remove_saved_repo(&ProviderId::GITHUB, "owner"));
    assert!(!home.remove_saved_repo(&ProviderId::GITHUB, "owner/re po"));
    assert!(!home.remove_saved_repo(&ProviderId::GITHUB, "nobody/nothing"));
    assert_eq!(home.saved_repos.len(), 1);
}

// ---------------------------------------------------------------------------
// link_local_repo
// ---------------------------------------------------------------------------

#[test]
fn link_local_repo_sets_clears_and_reports_misses() {
    let mut home = HomeSettings::default();
    let saved = home.add_saved_repo(ProviderId::GITHUB, "owner/repo", None);
    assert!(saved.is_some());

    assert!(home.link_local_repo(&ProviderId::GITHUB, "owner/repo", Some(path("/s"))));
    let linked = home.saved_repos[0].local_path.as_deref();
    assert_eq!(linked, Some(Path::new("/s")));

    // A later `None` clears the link again.
    assert!(home.link_local_repo(&ProviderId::GITHUB, "owner/repo", None));
    assert_eq!(home.saved_repos[0].local_path, None);

    // Unknown slug, wrong provider, and invalid slug are all misses.
    assert!(!home.link_local_repo(&ProviderId::GITHUB, "owner/missing", Some(path("/s"))));
    assert!(!home.link_local_repo(&ProviderId::GITLAB, "owner/repo", Some(path("/s"))));
    assert!(!home.link_local_repo(&ProviderId::GITHUB, "owner", Some(path("/s"))));
    assert_eq!(home.saved_repos[0].local_path, None);
}

#[test]
fn link_local_repo_matches_the_slug_case_insensitively() {
    let mut home = HomeSettings::default();
    let saved = home.add_saved_repo(ProviderId::GITHUB, "Owner/Repo", None);
    assert!(saved.is_some());

    assert!(home.link_local_repo(&ProviderId::GITHUB, "owner/repo", Some(path("/s"))));
    let linked = home.saved_repos[0].local_path.as_deref();
    assert_eq!(linked, Some(Path::new("/s")));
}

// ---------------------------------------------------------------------------
// record_local_repo
// ---------------------------------------------------------------------------

#[test]
fn record_local_repo_moves_an_existing_entry_to_the_front() {
    let mut home = HomeSettings::default();
    home.record_local_repo(path("/r/a"));
    home.record_local_repo(path("/r/b"));
    home.record_local_repo(path("/r/c"));
    assert_eq!(
        home.recent_local_repos,
        vec![path("/r/c"), path("/r/b"), path("/r/a")]
    );

    home.record_local_repo(path("/r/a"));
    assert_eq!(
        home.recent_local_repos,
        vec![path("/r/a"), path("/r/c"), path("/r/b")]
    );
    assert_eq!(home.recent_local_repos.len(), 3);
}

#[test]
fn record_local_repo_caps_the_list_at_twenty() {
    let mut home = HomeSettings::default();
    for i in 0..25 {
        home.record_local_repo(path(&format!("/r/{i}")));
    }

    assert_eq!(home.recent_local_repos.len(), 20);
    assert_eq!(home.recent_local_repos[0], path("/r/24"));
    assert_eq!(home.recent_local_repos[19], path("/r/5"));
    assert!(!home.recent_local_repos.contains(&path("/r/4")));

    // Re-recording an evicted path puts it back at the front and drops the oldest.
    home.record_local_repo(path("/r/0"));
    assert_eq!(home.recent_local_repos.len(), 20);
    assert_eq!(home.recent_local_repos[0], path("/r/0"));
    assert_eq!(home.recent_local_repos[19], path("/r/6"));
}

// ---------------------------------------------------------------------------
// should_open_home_on_launch
// ---------------------------------------------------------------------------

#[test]
fn always_home_opens_home_regardless_of_history() {
    let home = HomeSettings {
        launch: LaunchBehavior::AlwaysHome,
        ..Default::default()
    };
    let now = 1_000_000;
    assert!(home.should_open_home_on_launch(None, now));
    assert!(home.should_open_home_on_launch(Some(now), now));
    assert!(home.should_open_home_on_launch(Some(now - 5), now));
    assert!(home.should_open_home_on_launch(Some(0), now));
}

#[test]
fn home_after_24h_opens_home_on_first_run_and_after_a_day() {
    let home = HomeSettings {
        launch: LaunchBehavior::HomeAfter24h,
        ..Default::default()
    };
    let now = 10 * DAY;

    // First run has no previous session to resume.
    assert!(home.should_open_home_on_launch(None, now));
    // A minute ago and just now resume.
    assert!(!home.should_open_home_on_launch(Some(now - 60), now));
    assert!(!home.should_open_home_on_launch(Some(now), now));
    // One second short of a full day still resumes.
    assert!(!home.should_open_home_on_launch(Some(now - (DAY - 1)), now));
    // Exactly 24h and beyond open Home.
    assert!(home.should_open_home_on_launch(Some(now - DAY), now));
    assert!(home.should_open_home_on_launch(Some(now - 3 * DAY), now));
}

#[test]
fn home_after_24h_treats_future_timestamps_as_recent() {
    let home = HomeSettings {
        launch: LaunchBehavior::HomeAfter24h,
        ..Default::default()
    };
    let now = 1000;
    // A clock that jumped forwards must not count as a stale 24h gap.
    assert!(!home.should_open_home_on_launch(Some(now + 10 * DAY), now));
    // A timestamp far enough back that the difference would overflow is stale.
    assert!(home.should_open_home_on_launch(Some(i64::MIN), now));
}

#[test]
fn resume_last_opens_home_only_on_first_run() {
    let home = HomeSettings {
        launch: LaunchBehavior::ResumeLast,
        ..Default::default()
    };
    let now = 2 * DAY;

    assert!(home.should_open_home_on_launch(None, now));
    assert!(!home.should_open_home_on_launch(Some(now - 5), now));
    assert!(!home.should_open_home_on_launch(Some(now - 30 * DAY), now));
}

// ---------------------------------------------------------------------------
// RecentSession backwards-compatible deserialization
// ---------------------------------------------------------------------------

#[test]
fn recent_session_deserializes_from_legacy_id_and_title() {
    let json = r#"{"id":"snap-123","title":"owner/repo #42"}"#;
    let session: RecentSession = serde_json::from_str(json).unwrap();

    assert_eq!(session.id, SnapshotId("snap-123".into()));
    assert_eq!(session.title, "owner/repo #42");
    assert_eq!(session.updated_at, 0);
    assert_eq!(session.draft_count, 0);
    assert_eq!(session.reviewed_files, 0);
    assert_eq!(session.total_files, 0);
    assert_eq!(session.provider, None);
    assert_eq!(session.repo_slug, None);
    assert_eq!(session.pr_number, None);
    assert_eq!(session.head_oid, None);
    assert_eq!(session.local_path, None);
}

#[test]
fn recent_session_deserializes_with_every_field_present() {
    let json = r#"{
        "id":"snap-9",
        "title":"repo #7",
        "updated_at":1700,
        "draft_count":3,
        "reviewed_files":2,
        "total_files":5,
        "provider":"GitLab",
        "repo_slug":"owner/repo",
        "pr_number":7,
        "head_oid":"abc123",
        "local_path":"/src/repo"
    }"#;
    let session: RecentSession = serde_json::from_str(json).unwrap();

    assert_eq!(session.updated_at, 1700);
    assert_eq!(session.draft_count, 3);
    assert_eq!(session.reviewed_files, 2);
    assert_eq!(session.total_files, 5);
    assert_eq!(session.provider, Some(ProviderId::GITLAB));
    assert_eq!(session.repo_slug.as_deref(), Some("owner/repo"));
    assert_eq!(session.pr_number, Some(7));
    assert_eq!(session.head_oid.as_deref(), Some("abc123"));
    let local = session.local_path.as_deref();
    assert_eq!(local, Some(Path::new("/src/repo")));
}

#[test]
fn recent_session_list_deserializes_mixed_vintages() {
    let json = r#"[
        {"id":"a","title":"old"},
        {"id":"b","title":"new","provider":"GitHub","pr_number":2}
    ]"#;
    let sessions: Vec<RecentSession> = serde_json::from_str(json).unwrap();

    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].provider, None);
    assert_eq!(sessions[1].provider, Some(ProviderId::GITHUB));
    assert_eq!(sessions[1].pr_number, Some(2));
}
