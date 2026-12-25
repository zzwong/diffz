//! Contract tests for the pure Git Home helpers in `diffz_ui::home_state`.
use diffz_core::{
    domain::{OperationId, ProviderId, RemoteTarget, RepositoryKey, SnapshotId},
    home::{
        ChecksState, HomeCache, HomeSettings, LaunchBehavior, LocalRepoSummary, ProviderHealth,
        QueueBucket, RemotePrSummary, SavedRepo, StarredRepo, ToolStatus,
    },
    provider::RecentSession,
    review::{OutboxEntry, OutboxState, PreparedReview, Verdict},
};
use diffz_ui::design::Status;
use diffz_ui::home_state::{
    HomeNav, HomeRow, briefing_visible, build_home_rows, check_status, clamp_selection,
    click_opens_directly, filter_starred, format_relative_age, format_relative_iso, inbox_counts,
    iso_unix_secs, local_repo_count, needs_github_signin, pending_outbox_count, progress_line,
    reset_home_layout_defaults, row_marks, session_status, short_title,
};
use std::{collections::HashMap, path::PathBuf};

/// Row labels produced by `build_home_rows`.
const NEEDS: Option<&str> = Some("Needs your review");
const MINE: Option<&str> = Some("Your PRs");
const MENTIONED: Option<&str> = Some("Mentioned");
const SAVED: Option<&str> = Some("Saved reviews");
const OPEN: Option<&str> = Some("Open pull requests");

/// Queue buckets, shortened for fixture calls.
const NEEDS_REVIEW: QueueBucket = QueueBucket::NeedsReview;
const MY_PRS: QueueBucket = QueueBucket::MyPrs;
const MENTIONED_BUCKET: QueueBucket = QueueBucket::Mentioned;
const REPO_OPEN: QueueBucket = QueueBucket::RepoOpen;

// --------------------------------------------------------------- fixtures

fn pr(
    provider: ProviderId,
    repo_slug: &str,
    number: u64,
    title: &str,
    bucket: QueueBucket,
) -> RemotePrSummary {
    RemotePrSummary {
        provider,
        repo_slug: repo_slug.into(),
        number,
        title: title.into(),
        author: "alice".into(),
        updated_at: "2024-05-01T00:00:00Z".into(),
        bucket,
        draft: false,
        checks: ChecksState::Unknown,
        decision: None,
        additions: None,
        deletions: None,
        changed_files: None,
        head_ref: None,
        base_ref: None,
        head_oid: None,
        address: format!("https://example.test/{repo_slug}/pull/{number}"),
    }
}

fn gh(repo_slug: &str, number: u64, title: &str, bucket: QueueBucket) -> RemotePrSummary {
    pr(ProviderId::GITHUB, repo_slug, number, title, bucket)
}

fn gl(repo_slug: &str, number: u64, title: &str, bucket: QueueBucket) -> RemotePrSummary {
    pr(ProviderId::GITLAB, repo_slug, number, title, bucket)
}

fn recent(
    id: &str,
    title: &str,
    provider: Option<ProviderId>,
    repo_slug: Option<&str>,
) -> RecentSession {
    RecentSession {
        id: SnapshotId(id.into()),
        title: title.into(),
        updated_at: 1_700_000_000,
        draft_count: 0,
        reviewed_files: 0,
        total_files: 3,
        provider,
        repo_slug: repo_slug.map(str::to_string),
        pr_number: None,
        head_oid: None,
        local_path: None,
    }
}

fn gh_recent(id: &str, title: &str, slug: &str) -> RecentSession {
    let provider = Some(ProviderId::GITHUB);
    recent(id, title, provider, Some(slug))
}

fn gl_recent(id: &str, title: &str, slug: &str) -> RecentSession {
    let provider = Some(ProviderId::GITLAB);
    recent(id, title, provider, Some(slug))
}

fn path(value: &str) -> PathBuf {
    PathBuf::from(value)
}

fn local_summary(path: &str, branch: &str) -> LocalRepoSummary {
    LocalRepoSummary {
        path: PathBuf::from(path),
        branch: branch.into(),
        dirty_count: 1,
        staged_count: 2,
        ahead_count: 3,
        changed_files: vec!["src/lib.rs".into()],
        error: None,
    }
}

fn local_summaries() -> HashMap<PathBuf, LocalRepoSummary> {
    let mut map = HashMap::new();
    let alpha = path("/repos/alpha");
    let beta = path("/repos/beta");
    map.insert(alpha, local_summary("/repos/alpha", "main"));
    map.insert(beta, local_summary("/repos/beta", "feature/x"));
    map
}

fn starred(provider: ProviderId, slug: &str, description: &str) -> StarredRepo {
    StarredRepo {
        provider,
        slug: slug.into(),
        description: description.into(),
        language: None,
        stars: 10,
        default_branch: "main".into(),
    }
}

fn saved(provider: ProviderId, slug: &str, local_path: Option<&str>) -> SavedRepo {
    SavedRepo {
        provider,
        slug: slug.into(),
        local_path: local_path.map(PathBuf::from),
    }
}

fn health(tool: &str, status: ToolStatus) -> ProviderHealth {
    ProviderHealth {
        tool: tool.into(),
        status,
        detail: String::new(),
        fix_command: None,
    }
}

fn signin_required(tool: &str, status: ToolStatus) -> bool {
    needs_github_signin(&[health(tool, status)])
}

fn outbox_entry(state: OutboxState) -> OutboxEntry {
    OutboxEntry {
        prepared: PreparedReview {
            id: OperationId("op-1".into()),
            snapshot: SnapshotId("snap-1".into()),
            target: RemoteTarget {
                provider: ProviderId::GITHUB,
                repository: RepositoryKey {
                    host: "github.com".into(),
                    id: 1,
                    owner: "acme".into(),
                    name: "widgets".into(),
                },
                account: "alice".into(),
                pr: 7,
                target_tip: "aaa".into(),
                comparison_base: "bbb".into(),
                head: "aaa".into(),
                open: true,
                draft: false,
                merged: false,
                pending_review: false,
                compare: None,
                entire: None,
            },
            verdict: Verdict::Approve,
            summary: String::new(),
            comments: Vec::new(),
            local_only: Vec::new(),
            fingerprint: "fp".into(),
        },
        state,
        baseline_review_ids: Vec::new(),
        remote_id: None,
        phase: None,
        diagnostic: None,
    }
}

fn repo_cache() -> HomeCache {
    let mut cache = HomeCache::default();
    let key = HomeCache::repo_key(&ProviderId::GITHUB, "acme/widgets");
    // Deliberately mixes providers under one cached key to exercise `show_gitlab`.
    let prs = vec![
        gh("acme/widgets", 42, "Improve parser", REPO_OPEN),
        gl("acme/widgets", 43, "Merge request", REPO_OPEN),
    ];
    cache.repo_prs.insert(key, prs);
    cache
}

fn repo_recent() -> Vec<RecentSession> {
    vec![
        gh_recent("s1", "Tidy widgets", "acme/widgets"),
        gh_recent("s2", "Tidy twice", "ACME/Widgets"),
        gl_recent("s3", "Wrong provider", "acme/widgets"),
        recent("s4", "No provider", None, None),
        gh_recent("s5", "Other repo", "acme/other"),
    ]
}

// --------------------------------------------------------------- row helpers

fn pr_numbers(rows: &[(Option<&'static str>, HomeRow)]) -> Vec<u64> {
    rows.iter()
        .map(|(_, row)| match row {
            HomeRow::Pr(p) => p.number,
            other => panic!("expected a PR row, got {other:?}"),
        })
        .collect()
}

fn row_numbers(rows: &[(Option<&'static str>, HomeRow)]) -> Vec<u64> {
    rows.iter()
        .filter_map(|(_, row)| match row {
            HomeRow::Pr(p) => Some(p.number),
            _ => None,
        })
        .collect()
}

fn continue_ids<'a>(rows: &'a [(Option<&'static str>, HomeRow)]) -> Vec<&'a str> {
    rows.iter()
        .filter_map(|(_, row)| match row {
            HomeRow::Continue(s) => Some(s.id.0.as_str()),
            _ => None,
        })
        .collect()
}

fn local_paths(rows: &[(Option<&'static str>, HomeRow)]) -> Vec<PathBuf> {
    rows.iter()
        .filter_map(|(_, row)| match row {
            HomeRow::Local(s) => Some(s.path.clone()),
            _ => None,
        })
        .collect()
}

fn local_branches<'a>(rows: &'a [(Option<&'static str>, HomeRow)]) -> Vec<&'a str> {
    rows.iter()
        .filter_map(|(_, row)| match row {
            HomeRow::Local(s) => Some(s.branch.as_str()),
            _ => None,
        })
        .collect()
}

fn starred_slugs<'a>(repos: &[&'a StarredRepo]) -> Vec<&'a str> {
    repos.iter().copied().map(|r| r.slug.as_str()).collect()
}

fn assert_labels(rows: &[(Option<&'static str>, HomeRow)], want: &[Option<&'static str>]) {
    let labels: Vec<_> = rows.iter().map(|(label, _)| *label).collect();
    assert_eq!(labels.as_slice(), want);
}

fn assert_numbers(rows: &[(Option<&'static str>, HomeRow)], want: &[u64]) {
    assert_eq!(pr_numbers(rows).as_slice(), want);
}

// --------------------------------------------------------------- build_home_rows: Inbox

#[test]
fn inbox_groups_buckets_in_priority_order_and_skips_repo_open() {
    let cache = HomeCache {
        inbox: vec![
            gh("acme/widgets", 1, "Mentioned", MENTIONED_BUCKET),
            gh("acme/widgets", 2, "Needs review", NEEDS_REVIEW),
            gh("acme/widgets", 3, "Mine", MY_PRS),
            gh("acme/widgets", 4, "Open", REPO_OPEN),
            gl("group/proj", 5, "MR", NEEDS_REVIEW),
        ],
        ..Default::default()
    };
    let nav = HomeNav::Inbox;
    let settings = HomeSettings::default();
    let recent: Vec<RecentSession> = Vec::new();
    let summaries = HashMap::new();
    let rows = build_home_rows(&nav, "", &settings, &cache, &recent, &summaries);

    assert_labels(&rows, &[NEEDS, NEEDS, MINE, MENTIONED]);
    assert_numbers(&rows, &[2, 5, 3, 1]);
}

#[test]
fn inbox_hides_gitlab_when_disabled() {
    let cache = HomeCache {
        inbox: vec![
            gh("acme/widgets", 2, "Needs review", NEEDS_REVIEW),
            gl("group/proj", 5, "Merge request", NEEDS_REVIEW),
            gl("group/proj", 6, "Own MR", MY_PRS),
        ],
        ..Default::default()
    };
    let nav = HomeNav::Inbox;
    let settings = HomeSettings {
        show_gitlab: false,
        ..Default::default()
    };
    let recent: Vec<RecentSession> = Vec::new();
    let summaries = HashMap::new();
    let rows = build_home_rows(&nav, "", &settings, &cache, &recent, &summaries);

    assert_numbers(&rows, &[2]);
    assert_labels(&rows, &[NEEDS]);
}

// --------------------------------------------------------------- build_home_rows: NeedsReview / MyPrs

#[test]
fn needs_review_and_my_prs_modes_select_one_bucket_each() {
    let cache = HomeCache {
        inbox: vec![
            gh("acme/widgets", 1, "Review me", NEEDS_REVIEW),
            gh("acme/widgets", 2, "My PR", MY_PRS),
            gl("group/proj", 3, "Review MR", NEEDS_REVIEW),
            gl("group/proj", 4, "My MR", MY_PRS),
            gh("acme/widgets", 5, "Mentioned", MENTIONED_BUCKET),
        ],
        ..Default::default()
    };
    let settings = HomeSettings::default();
    let recent: Vec<RecentSession> = Vec::new();
    let summaries = HashMap::new();

    let needs_nav = HomeNav::NeedsReview;
    let needs = build_home_rows(&needs_nav, "", &settings, &cache, &recent, &summaries);
    assert_numbers(&needs, &[1, 3]);
    assert_labels(&needs, &[None, None]);

    let mine_nav = HomeNav::MyPrs;
    let mine = build_home_rows(&mine_nav, "", &settings, &cache, &recent, &summaries);
    assert_numbers(&mine, &[2, 4]);
    assert_labels(&mine, &[None, None]);
}

#[test]
fn pr_query_matches_title_repo_author_and_number() {
    let cache = HomeCache {
        inbox: vec![
            gh("acme/widgets", 12, "Speed up parser", NEEDS_REVIEW),
            gh("acme/gadgets", 34, "Fix flaky test", NEEDS_REVIEW),
            gl("group/proj", 56, "Translate docs", NEEDS_REVIEW),
        ],
        ..Default::default()
    };
    let nav = HomeNav::NeedsReview;
    let settings = HomeSettings::default();
    let recent: Vec<RecentSession> = Vec::new();
    let summaries = HashMap::new();
    let run = |q: &str| build_home_rows(&nav, q, &settings, &cache, &recent, &summaries);

    assert_numbers(&run(""), &[12, 34, 56]);
    assert_numbers(&run("PARSER"), &[12]);
    assert_numbers(&run("gadgets"), &[34]);
    assert_numbers(&run("alice"), &[12, 34, 56]);
    assert_numbers(&run("34"), &[34]);
    assert_numbers(&run("  docs  "), &[56]);
    assert!(run("nothing here").is_empty());
}

#[test]
fn pr_query_respects_disabled_gitlab() {
    let cache = HomeCache {
        inbox: vec![
            gh("acme/widgets", 12, "Docs", MY_PRS),
            gl("group/proj", 56, "Docs", MY_PRS),
        ],
        ..Default::default()
    };
    let nav = HomeNav::MyPrs;
    let settings = HomeSettings {
        show_gitlab: false,
        ..Default::default()
    };
    let recent: Vec<RecentSession> = Vec::new();
    let summaries = HashMap::new();
    let rows = build_home_rows(&nav, "docs", &settings, &cache, &recent, &summaries);

    assert_numbers(&rows, &[12]);
}

// --------------------------------------------------------------- build_home_rows: Continue

#[test]
fn continue_mode_lists_and_filters_recent_sessions() {
    let recent_rows = vec![
        gh_recent("s1", "Refactor widgets", "acme/widgets"),
        recent("s2", "Fix parser", None, None),
        gl_recent("s3", "Translate docs", "group/proj"),
    ];
    let nav = HomeNav::Continue;
    let settings = HomeSettings::default();
    let cache = HomeCache::default();
    let summaries = HashMap::new();
    let run = |q: &str| build_home_rows(&nav, q, &settings, &cache, &recent_rows, &summaries);

    let all = run("");
    assert_labels(&all, &[None, None, None]);
    assert_eq!(continue_ids(&all), vec!["s1", "s2", "s3"]);
    assert_eq!(continue_ids(&run("WIDGETS")), vec!["s1"]);
    // A session also matches on its repository slug.
    assert_eq!(continue_ids(&run("acme")), vec!["s1"]);
    assert_eq!(continue_ids(&run("parser")), vec!["s2"]);
    assert_eq!(continue_ids(&run("group/proj")), vec!["s3"]);
    assert!(continue_ids(&run("missing")).is_empty());
}

// --------------------------------------------------------------- build_home_rows: LocalGit

#[test]
fn local_git_lists_recent_then_saved_paths_with_dedupe() {
    let alpha_path = path("/repos/alpha");
    let beta_path = path("/repos/beta");
    // `/repos/alpha` is already a recent path, so its saved copy must not repeat it.
    let settings = HomeSettings {
        recent_local_repos: vec![alpha_path.clone(), beta_path.clone()],
        saved_repos: vec![
            saved(ProviderId::GITHUB, "acme/alpha", Some("/repos/alpha")),
            saved(ProviderId::GITHUB, "acme/gamma", Some("/repos/gamma")),
            saved(ProviderId::GITHUB, "acme/none", None),
        ],
        ..Default::default()
    };
    let summaries = local_summaries();
    let nav = HomeNav::LocalGit;
    let cache = HomeCache::default();
    let recent: Vec<RecentSession> = Vec::new();
    let run = |q: &str| build_home_rows(&nav, q, &settings, &cache, &recent, &summaries);

    let rows = run("");
    assert_labels(&rows, &[None, None, None]);
    let wants = vec![alpha_path, beta_path.clone(), path("/repos/gamma")];
    assert_eq!(local_paths(&rows), wants);
    assert_eq!(local_branches(&rows), vec!["main", "feature/x", ""]);

    // The saved path without a loaded summary falls back to an empty one.
    match &rows[2].1 {
        HomeRow::Local(s) => {
            assert_eq!(s.dirty_count, 0);
            assert_eq!(s.staged_count, 0);
            assert_eq!(s.ahead_count, 0);
            assert!(s.changed_files.is_empty());
            assert!(s.error.is_none());
        }
        other => panic!("expected a local row, got {other:?}"),
    }

    // Filtering matches the path or the branch.
    let by_branch = run("FEATURE");
    assert_eq!(local_paths(&by_branch), vec![beta_path]);
    let by_path = run("gamma");
    assert_eq!(local_paths(&by_path), vec![path("/repos/gamma")]);
    assert!(run("zzz").is_empty());
}

// --------------------------------------------------------------- build_home_rows: Repo

#[test]
fn repo_mode_combines_saved_reviews_and_open_pull_requests() {
    let nav = HomeNav::Repo {
        provider: ProviderId::GITHUB,
        slug: "acme/widgets".into(),
    };
    let settings = HomeSettings::default();
    let cache = repo_cache();
    let recent = repo_recent();
    let summaries = HashMap::new();
    let rows = build_home_rows(&nav, "", &settings, &cache, &recent, &summaries);

    assert_labels(&rows, &[SAVED, SAVED, OPEN, OPEN]);
    assert_eq!(continue_ids(&rows), vec!["s1", "s2"]);
    assert_eq!(row_numbers(&rows), vec![42, 43]);
}

#[test]
fn repo_mode_hides_gitlab_prs_when_disabled() {
    let nav = HomeNav::Repo {
        provider: ProviderId::GITHUB,
        slug: "acme/widgets".into(),
    };
    let settings = HomeSettings {
        show_gitlab: false,
        ..Default::default()
    };
    let cache = repo_cache();
    let recent = repo_recent();
    let summaries = HashMap::new();
    let rows = build_home_rows(&nav, "", &settings, &cache, &recent, &summaries);

    assert_eq!(row_numbers(&rows), vec![42]);
    assert_labels(&rows, &[SAVED, SAVED, OPEN]);
}

#[test]
fn repo_mode_filters_saved_reviews_and_open_prs_by_query() {
    let nav = HomeNav::Repo {
        provider: ProviderId::GITHUB,
        slug: "acme/widgets".into(),
    };
    let settings = HomeSettings::default();
    let cache = repo_cache();
    let recent = repo_recent();
    let summaries = HashMap::new();
    let run = |q: &str| build_home_rows(&nav, q, &settings, &cache, &recent, &summaries);

    // Saved reviews only match on their title.
    let by_title = run("tidy");
    assert_eq!(by_title.len(), 2);
    assert_eq!(continue_ids(&by_title), vec!["s1", "s2"]);

    // Open pull requests match on number, title, repo slug, or author.
    let by_number = run("42");
    assert_numbers(&by_number, &[42]);
    assert_labels(&by_number, &[OPEN]);

    let by_slug = run("acme/widgets");
    assert_eq!(row_numbers(&by_slug), vec![42, 43]);

    assert!(run("zzz").is_empty());
}

#[test]
fn repo_mode_without_recent_or_cached_prs_is_empty() {
    let nav = HomeNav::Repo {
        provider: ProviderId::GITHUB,
        slug: "acme/unknown".into(),
    };
    let rows = build_home_rows(
        &nav,
        "",
        &HomeSettings::default(),
        &HomeCache::default(),
        &[],
        &HashMap::new(),
    );
    assert!(rows.is_empty());
}

// --------------------------------------------------------------- filter_starred

#[test]
fn starred_filtering_excludes_saved_repos_case_insensitively() {
    let stars = vec![
        starred(ProviderId::GITHUB, "acme/widgets", "Widget library"),
        starred(ProviderId::GITHUB, "AcMe/Gadgets", "Gadget tools"),
        starred(ProviderId::GITLAB, "group/proj", "GitLab project"),
        starred(ProviderId::GITHUB, "acme/parser", "Parsing utilities"),
    ];
    let saved_repos = vec![
        // Same provider and slug ignoring case: hidden.
        saved(ProviderId::GITHUB, "ACME/WIDGETS", None),
        // Same slug but another provider: still offered.
        saved(ProviderId::GITLAB, "acme/gadgets", None),
    ];

    let visible = filter_starred(&stars, &saved_repos, "", true);
    let slugs = starred_slugs(&visible);
    assert_eq!(slugs, vec!["AcMe/Gadgets", "group/proj", "acme/parser"]);

    let by_slug = filter_starred(&stars, &saved_repos, "GADGET", true);
    let slug_matches = starred_slugs(&by_slug);
    assert_eq!(slug_matches, vec!["AcMe/Gadgets"]);

    let by_description = filter_starred(&stars, &saved_repos, "parsing", true);
    let description_matches = starred_slugs(&by_description);
    assert_eq!(description_matches, vec!["acme/parser"]);

    let trimmed = filter_starred(&stars, &saved_repos, "  PROJ  ", true);
    let trimmed_matches = starred_slugs(&trimmed);
    assert_eq!(trimmed_matches, vec!["group/proj"]);

    let missing = filter_starred(&stars, &saved_repos, "nothing", true);
    assert!(starred_slugs(&missing).is_empty());
}

#[test]
fn starred_filtering_respects_show_gitlab() {
    let stars = vec![
        starred(ProviderId::GITHUB, "acme/widgets", "Widget library"),
        starred(ProviderId::GITLAB, "group/proj", "GitLab project"),
    ];

    let visible = filter_starred(&stars, &[], "", true);
    let visible_slugs = starred_slugs(&visible);
    assert_eq!(visible_slugs, vec!["acme/widgets", "group/proj"]);

    let without_gitlab = filter_starred(&stars, &[], "", false);
    let without_slugs = starred_slugs(&without_gitlab);
    assert_eq!(without_slugs, vec!["acme/widgets"]);
}

// --------------------------------------------------------------- inbox_counts

#[test]
fn inbox_counts_skip_repo_open_and_respect_show_gitlab() {
    let cache = HomeCache {
        inbox: vec![
            gh("acme/widgets", 1, "Review", NEEDS_REVIEW),
            gh("acme/widgets", 2, "Review too", NEEDS_REVIEW),
            gh("acme/widgets", 3, "Mine", MY_PRS),
            gh("acme/widgets", 4, "Mentioned", MENTIONED_BUCKET),
            gh("acme/widgets", 5, "Open", REPO_OPEN),
            gl("group/proj", 6, "Review MR", NEEDS_REVIEW),
            gl("group/proj", 7, "Mine MR", MY_PRS),
            gl("group/proj", 8, "Mentioned MR", MENTIONED_BUCKET),
            gl("group/proj", 9, "Open MR", REPO_OPEN),
        ],
        ..Default::default()
    };

    // (total, needs_review, my_prs); RepoOpen never counts.
    assert_eq!(inbox_counts(&cache, true), (7, 3, 2));
    assert_eq!(inbox_counts(&cache, false), (4, 2, 1));
    assert_eq!(inbox_counts(&HomeCache::default(), true), (0, 0, 0));
}

// --------------------------------------------------------------- local_repo_count & clamp_selection

#[test]
fn local_repo_count_dedupes_recent_and_saved_local_paths() {
    let settings = HomeSettings {
        recent_local_repos: vec![path("/repos/alpha"), path("/repos/beta")],
        saved_repos: vec![
            saved(ProviderId::GITHUB, "acme/alpha", Some("/repos/alpha")),
            saved(ProviderId::GITHUB, "acme/gamma", Some("/repos/gamma")),
            saved(ProviderId::GITHUB, "acme/none", None),
        ],
        ..Default::default()
    };
    assert_eq!(local_repo_count(&settings), 3);
    assert_eq!(local_repo_count(&HomeSettings::default()), 0);
}

#[test]
fn clamp_selection_handles_empty_and_shrunk_lists() {
    assert_eq!(clamp_selection(0, 0), 0);
    assert_eq!(clamp_selection(5, 0), 0);
    assert_eq!(clamp_selection(2, 5), 2);
    assert_eq!(clamp_selection(5, 3), 2);
    assert_eq!(clamp_selection(10, 1), 0);
}

#[test]
fn the_selected_inbox_row_is_current_and_takes_the_cursor_only_from_the_keyboard() {
    // Only the selected row is marked at all.
    assert_eq!(row_marks(false, false), (false, false));
    assert_eq!(row_marks(false, true), (false, false));
    // Pointing or opening Home shows what the briefing shows: the tint the sidebar uses.
    assert_eq!(row_marks(true, false), (false, true));
    // Keys move a cursor, and the row stays current under it.
    assert_eq!(row_marks(true, true), (true, true));
}

// --------------------------------------------------------------- pending_outbox_count

#[test]
fn pending_outbox_count_covers_prepared_in_flight_and_unknown_outcome() {
    let outbox = vec![
        outbox_entry(OutboxState::Prepared),
        outbox_entry(OutboxState::InFlight),
        outbox_entry(OutboxState::UnknownOutcome),
        outbox_entry(OutboxState::Confirmed),
        outbox_entry(OutboxState::Rejected),
    ];
    assert_eq!(pending_outbox_count(&outbox), 3);
    assert_eq!(pending_outbox_count(&outbox[3..]), 0);
    assert_eq!(pending_outbox_count(&[]), 0);

    let settled = vec![
        outbox_entry(OutboxState::Confirmed),
        outbox_entry(OutboxState::Rejected),
    ];
    assert_eq!(pending_outbox_count(&settled), 0);
}

// --------------------------------------------------------------- needs_github_signin

#[test]
fn needs_github_signin_only_for_unauthenticated_or_missing_gh() {
    assert!(!needs_github_signin(&[]));
    assert!(!signin_required("gh", ToolStatus::Ready));
    assert!(!signin_required("gh", ToolStatus::Offline));
    assert!(!signin_required("gh", ToolStatus::Error));
    assert!(signin_required("gh", ToolStatus::Unauthenticated));
    assert!(signin_required("gh", ToolStatus::Missing));

    // A healthy gh alongside an unhealthy glab is fine.
    let healthy_gh = health("gh", ToolStatus::Ready);
    let unhealthy_glab = health("glab", ToolStatus::Unauthenticated);
    assert!(!needs_github_signin(&[healthy_gh, unhealthy_glab]));

    // One unhealthy gh entry among healthy tools is enough.
    let unhealthy_gh = health("gh", ToolStatus::Unauthenticated);
    let ready_git = health("git", ToolStatus::Ready);
    assert!(needs_github_signin(&[unhealthy_gh, ready_git]));

    // Another provider's tools never ask for a GitHub sign-in.
    let glab_unhealthy = health("glab", ToolStatus::Unauthenticated);
    let git_missing = health("git", ToolStatus::Missing);
    assert!(!needs_github_signin(&[glab_unhealthy, git_missing]));
}

// --------------------------------------------------------------- format_relative_age

#[test]
fn relative_age_is_empty_for_missing_timestamps() {
    assert_eq!(format_relative_age(0, 1_000), "");
    assert_eq!(format_relative_age(-5, 1_000), "");
    assert_eq!(format_relative_age(0, 0), "");
}

#[test]
fn relative_age_describes_seconds_minutes_hours_and_days() {
    let now = 1_700_000_000;
    assert_eq!(format_relative_age(now, now), "just now");
    assert_eq!(format_relative_age(now - 1, now), "just now");
    assert_eq!(format_relative_age(now - 59, now), "just now");
    assert_eq!(format_relative_age(now - 60, now), "1m ago");
    assert_eq!(format_relative_age(now - 119, now), "1m ago");
    assert_eq!(format_relative_age(now - 120, now), "2m ago");
    assert_eq!(format_relative_age(now - 3_599, now), "59m ago");
    assert_eq!(format_relative_age(now - 3_600, now), "1h ago");
    assert_eq!(format_relative_age(now - 7_200, now), "2h ago");
    assert_eq!(format_relative_age(now - 86_399, now), "23h ago");
    assert_eq!(format_relative_age(now - 86_400, now), "1d ago");
    assert_eq!(format_relative_age(now - 259_200, now), "3d ago");
    // A timestamp ahead of the clock saturates instead of underflowing.
    assert_eq!(format_relative_age(now + 500, now), "just now");
}

// --------------------------------------------------------------- timestamps from providers

#[test]
fn iso_timestamps_read_as_unix_seconds() {
    assert_eq!(iso_unix_secs("2023-11-14T22:13:20Z"), Some(1_700_000_000));
    assert_eq!(iso_unix_secs("1970-01-01T00:00:00Z"), Some(0));
    // GitLab sends fractions of a second; they are dropped.
    assert_eq!(
        iso_unix_secs("2023-11-14T22:13:20.987Z"),
        Some(1_700_000_000)
    );
    // An offset moves the instant: 22:13:20 at +02:00 is 20:13:20 UTC.
    assert_eq!(
        iso_unix_secs("2023-11-14T22:13:20+02:00"),
        Some(1_699_992_800)
    );
    assert_eq!(
        iso_unix_secs("2023-11-14T22:13:20-05:30"),
        Some(1_700_019_800)
    );
    // ISO 8601 allows the offset without a colon or without minutes.
    assert_eq!(
        iso_unix_secs("2023-11-14T22:13:20+0200"),
        Some(1_699_992_800)
    );
    assert_eq!(iso_unix_secs("2023-11-14T22:13:20+02"), Some(1_699_992_800));
    // Leap days count.
    assert_eq!(iso_unix_secs("2024-02-29T00:00:00Z"), Some(1_709_164_800));
}

#[test]
fn malformed_timestamps_read_as_nothing() {
    for text in [
        "",
        "yesterday",
        "2023-13-01T00:00:00Z",
        "2023-11-14",
        "2023-11-14T25:00:00Z",
        "2023-11-14T22:13:20+020",
        "2023-11-14T22:13:20+",
    ] {
        assert_eq!(iso_unix_secs(text), None, "{text:?}");
    }
}

#[test]
fn a_provider_timestamp_reads_as_a_relative_age() {
    let now = 1_700_000_000 + 2 * 3_600 + 5;
    assert_eq!(format_relative_iso("2023-11-14T22:13:20Z", now), "2h ago");
    assert_eq!(format_relative_iso("", now), "");
    assert_eq!(format_relative_iso("not a time", now), "");
}

// --------------------------------------------------------------- progress and status

#[test]
fn a_progress_line_marks_where_its_numbers_are() {
    let (text, figures) = progress_line(3, 12, 2, "2h ago");
    assert_eq!(text, "3/12 files reviewed · 2 unsent drafts · 2h ago");
    let marked: Vec<&str> = figures.iter().map(|r| &text[r.clone()]).collect();
    assert_eq!(marked, ["3/12", "2"]);

    let (text, figures) = progress_line(0, 1, 1, "");
    assert_eq!(text, "0/1 file reviewed · 1 unsent draft");
    let marked: Vec<&str> = figures.iter().map(|r| &text[r.clone()]).collect();
    assert_eq!(marked, ["0/1", "1"]);
}

#[test]
fn a_progress_line_leaves_out_what_it_does_not_know() {
    let (text, figures) = progress_line(0, 0, 0, "");
    assert_eq!(text, "");
    assert!(figures.is_empty());

    let (text, figures) = progress_line(0, 0, 3, "just now");
    assert_eq!(text, "3 unsent drafts · just now");
    assert_eq!(&text[figures[0].clone()], "3");
}

#[test]
fn checks_that_are_known_draw_a_status_and_unknown_ones_draw_none() {
    assert_eq!(check_status(ChecksState::Passing), Some(Status::Done));
    assert_eq!(check_status(ChecksState::Failing), Some(Status::Failed));
    assert_eq!(check_status(ChecksState::Pending), Some(Status::Working));
    assert_eq!(check_status(ChecksState::Unknown), None);
}

#[test]
fn a_saved_review_is_stale_when_upstream_moved_and_done_when_every_file_is_reviewed() {
    assert_eq!(session_status(3, 3, false), Some(Status::Done));
    assert_eq!(session_status(1, 3, false), None);
    assert_eq!(session_status(0, 0, false), None);
    assert_eq!(session_status(3, 3, true), Some(Status::Stale));
    assert_eq!(session_status(0, 3, true), Some(Status::Stale));
}

// --------------------------------------------------------------- briefing_visible

#[test]
fn briefing_visible_uses_show_briefing_on_wide_viewports() {
    // At or above the breakpoint the pane is not an overlay.
    assert_eq!(briefing_visible(true, false, 1100.0), (true, false));
    assert_eq!(briefing_visible(true, true, 1100.0), (true, false));
    assert_eq!(briefing_visible(false, false, 1100.0), (false, false));
    assert_eq!(briefing_visible(false, true, 1100.0), (false, false));
    assert_eq!(briefing_visible(true, false, 1920.0), (true, false));
    assert_eq!(briefing_visible(false, true, 1920.0), (false, false));
}

#[test]
fn briefing_visible_uses_overlay_below_breakpoint() {
    assert_eq!(briefing_visible(true, false, 1099.9), (false, true));
    assert_eq!(briefing_visible(true, true, 1099.9), (true, true));
    assert_eq!(briefing_visible(false, true, 1099.9), (true, true));
    assert_eq!(briefing_visible(false, false, 640.0), (false, true));
    assert_eq!(briefing_visible(true, false, 640.0), (false, true));
}

// --------------------------------------------------------------- click_opens_directly

#[test]
fn click_opens_directly_without_briefing() {
    // The briefing is off, so a single click opens the diff.
    assert!(click_opens_directly(false, 0));
    assert!(click_opens_directly(false, 1));
    assert!(click_opens_directly(false, 5));
}

#[test]
fn click_opens_directly_with_briefing_needs_double_click() {
    // The first click previews in the briefing; the second opens the diff.
    assert!(!click_opens_directly(true, 0));
    assert!(!click_opens_directly(true, 1));
    assert!(click_opens_directly(true, 2));
    assert!(click_opens_directly(true, 3));
}

// --------------------------------------------------------------- reset_home_layout_defaults

#[test]
fn reset_home_layout_defaults_restores_toggles_and_launch() {
    let mut home = HomeSettings {
        show_saved: false,
        show_starred: false,
        show_local: false,
        show_briefing: false,
        show_continue_strip: false,
        show_gitlab: false,
        launch: LaunchBehavior::ResumeLast,
        saved_repos: vec![saved(
            ProviderId::GITHUB,
            "acme/widgets",
            Some("/repos/alpha"),
        )],
        recent_local_repos: vec![path("/repos/alpha"), path("/repos/beta")],
    };
    let expected_saved = home.saved_repos.clone();
    let expected_recent = home.recent_local_repos.clone();

    reset_home_layout_defaults(&mut home);

    let defaults = HomeSettings::default();
    assert_eq!(home.show_saved, defaults.show_saved);
    assert_eq!(home.show_starred, defaults.show_starred);
    assert_eq!(home.show_local, defaults.show_local);
    assert_eq!(home.show_briefing, defaults.show_briefing);
    assert_eq!(home.show_continue_strip, defaults.show_continue_strip);
    assert_eq!(home.show_gitlab, defaults.show_gitlab);
    assert!(home.show_saved);
    assert!(home.show_starred);
    assert!(home.show_local);
    assert!(home.show_briefing);
    assert!(home.show_continue_strip);
    assert!(home.show_gitlab);
    assert_eq!(home.launch, LaunchBehavior::AlwaysHome);

    // Repository history is user data and must survive the reset.
    assert_eq!(home.saved_repos, expected_saved);
    assert_eq!(home.recent_local_repos, expected_recent);
}

#[test]
fn short_titles_drop_the_path_and_repeated_revisions_of_local_reviews_only() {
    for (title, short) in [
        (
            "/work/demo · main…HEAD · 0123456789ab → ba9876543210",
            "demo · main…HEAD",
        ),
        ("/work/demo/ · Staged", "demo · Staged"),
        (
            "Rename a → b · owner/repo #7",
            "Rename a → b · owner/repo #7",
        ),
        ("/work/change.patch", "/work/change.patch"),
    ] {
        assert_eq!(short_title(title), short);
    }
}
