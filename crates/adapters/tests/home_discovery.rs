//! Discovery parsers, Home cache persistence, and a real local Git summary.
use diffz_adapters::{
    home::{
        merge_inbox, parse_gh_auth_status, parse_git_version, parse_github_pr_briefing,
        parse_github_repo_prs, parse_github_search_prs, parse_github_starred, parse_gitlab_mrs,
        parse_glab_auth_status, parse_porcelain_v2, summarize_local_repo,
    },
    local_git::LocalGit,
    process::resolve_program,
    store::Store,
};
use diffz_core::{
    domain::ProviderId,
    home::{ChecksState, HomeCache, QueueBucket, ToolStatus},
    provider::Cancellation,
};
use serde_json::{Value, json};
use std::{path::Path, process::Command};

fn search_item(
    repo: &str,
    number: u64,
    title: &str,
    user: &str,
    updated_at: &str,
    draft: bool,
) -> Value {
    json!({
        "repository_url": format!("https://api.github.com/repos/{repo}"),
        "number": number,
        "title": title,
        "user": { "login": user },
        "updated_at": updated_at,
        "draft": draft,
    })
}

// ---------------------------------------------------------------- auth status

#[test]
fn gh_auth_status_extracts_the_logged_in_account() {
    let health = parse_gh_auth_status(
        "github.com\n  \u{2713} Logged in to github.com account octocat (keyring)\n  - Active account: true\n"
            .as_bytes(),
        b"",
        true,
    );
    assert_eq!(health.tool, "gh");
    assert_eq!(health.status, ToolStatus::Ready);
    assert_eq!(health.detail, "@octocat");
    assert_eq!(health.fix_command, None);
}

#[test]
fn gh_auth_status_falls_back_to_ready_without_an_account_line() {
    let health = parse_gh_auth_status(b"github.com\n", b"", true);
    assert_eq!(health.status, ToolStatus::Ready);
    assert_eq!(health.detail, "ready");
    assert_eq!(health.fix_command, None);
}

#[test]
fn gh_auth_status_unauthenticated_offers_a_fix_command() {
    let health = parse_gh_auth_status(
        b"",
        b"You are not logged into any GitHub hosts. Run gh auth login to authenticate.",
        false,
    );
    assert_eq!(health.status, ToolStatus::Unauthenticated);
    assert_eq!(health.detail, "sign in needed");
    assert_eq!(health.fix_command.as_deref(), Some("gh auth login"));
}

#[test]
fn gh_auth_status_detects_offline_failures() {
    for stderr in [
        "Post \"https://api.github.com\": dial tcp: connection refused",
        "could not resolve host: api.github.com",
        "network is unreachable",
        "request timeout",
    ] {
        let health = parse_gh_auth_status(b"", stderr.as_bytes(), false);
        assert_eq!(health.status, ToolStatus::Offline, "{stderr}");
        assert_eq!(health.detail, "offline");
        assert_eq!(health.fix_command, None);
    }
}

#[test]
fn a_rate_limited_gh_check_does_not_ask_for_a_sign_in() {
    let health = parse_gh_auth_status(
        b"",
        b"X Failed to log in to github.com\n- The token in keyring is invalid.\n- Error: HTTP 403: API rate limit exceeded",
        false,
    );
    assert_eq!(health.status, ToolStatus::Error);
    assert_eq!(health.detail, "rate limited");
    assert_eq!(health.fix_command, None);
}

#[test]
fn glab_auth_status_parses_account_and_offline_states() {
    let ready = parse_glab_auth_status(
        "gitlab.com\n  \u{2713} Logged in to gitlab.com as gluser (keyring)\n".as_bytes(),
        b"",
        true,
    );
    assert_eq!(ready.tool, "glab");
    assert_eq!(ready.status, ToolStatus::Ready);
    assert_eq!(ready.detail, "@gluser");
    assert_eq!(ready.fix_command, None);

    let host_only = parse_glab_auth_status(b"gitlab.com\n", b"", true);
    assert_eq!(host_only.detail, "gitlab.com");

    let unauthenticated = parse_glab_auth_status(b"", b"No token found for gitlab.com", false);
    assert_eq!(unauthenticated.status, ToolStatus::Unauthenticated);
    assert_eq!(unauthenticated.detail, "optional");
    assert_eq!(
        unauthenticated.fix_command.as_deref(),
        Some("glab auth login")
    );

    for stderr in ["timeout", "could not resolve host", "network is down"] {
        let offline = parse_glab_auth_status(b"", stderr.as_bytes(), false);
        assert_eq!(offline.status, ToolStatus::Offline, "{stderr}");
        assert_eq!(offline.detail, "offline");
        assert_eq!(offline.fix_command, None);
    }
}

#[test]
fn git_version_is_the_first_numeric_word() {
    assert_eq!(parse_git_version(b"git version 2.45.2\n"), "2.45.2");
    assert_eq!(
        parse_git_version(b"git version 2.43.0.windows.1\n"),
        "2.43.0.windows.1"
    );
    assert_eq!(parse_git_version(b"  \n"), "ready");
    assert_eq!(parse_git_version(b""), "ready");
}

// ------------------------------------------------------------- github search

#[test]
fn github_search_prs_maps_every_field() {
    let value = json!({
        "items": [
            search_item("owner/repo", 12, "Fix the thing", "alice", "2024-03-01T10:00:00Z", true),
            search_item("other/repo.git", 3, "Second", "bob", "2024-03-02T10:00:00Z", false),
            // Entries without a usable repository or identity are dropped.
            json!({ "number": 4, "title": "No repo" }),
            json!({
                "repository_url": "https://api.github.com/repos/owner/repo",
                "title": "No number",
                "user": { "login": "x" }
            }),
            json!({
                "repository_url": "https://api.github.com/repos/owner/repo",
                "number": 5,
                "user": { "login": "x" }
            })
        ]
    });

    let prs = parse_github_search_prs(&value, QueueBucket::NeedsReview);
    assert_eq!(prs.len(), 2);

    let first = &prs[0];
    assert_eq!(first.provider, ProviderId::GITHUB);
    assert_eq!(first.repo_slug, "owner/repo");
    assert_eq!(first.number, 12);
    assert_eq!(first.title, "Fix the thing");
    assert_eq!(first.author, "alice");
    assert_eq!(first.updated_at, "2024-03-01T10:00:00Z");
    assert_eq!(first.bucket, QueueBucket::NeedsReview);
    assert!(first.draft);
    assert_eq!(first.address, "owner/repo#12");
    assert_eq!(first.checks, ChecksState::Unknown);
    assert_eq!(first.decision, None);
    assert_eq!(first.head_ref, None);
    assert_eq!(first.base_ref, None);
    assert_eq!(first.head_oid, None);
    assert_eq!(first.changed_files, None);

    let second = &prs[1];
    assert_eq!(second.repo_slug, "other/repo");
    assert_eq!(second.address, "other/repo#3");
    assert!(!second.draft);

    // A response without `items` yields nothing.
    assert!(parse_github_search_prs(&json!({ "total_count": 0 }), QueueBucket::MyPrs).is_empty());
}

#[test]
fn merge_inbox_keeps_the_highest_priority_bucket_and_sorts_newest_first() {
    let needs_review = parse_github_search_prs(
        &json!({ "items": [
            search_item(
                "Owner/Repo",
                1,
                "Needs review",
                "alice",
                "2024-03-01T00:00:00Z",
                false,
            ),
            search_item(
                "Owner/Repo",
                2,
                "Also needs review",
                "bob",
                "2024-03-05T00:00:00Z",
                false,
            ),
        ]}),
        QueueBucket::NeedsReview,
    );
    // The same PR also appears as mine, with a different case in the slug and older timestamp.
    let mine = parse_github_search_prs(
        &json!({ "items": [
            search_item("owner/repo", 1, "My PR", "alice", "2024-02-01T00:00:00Z", false),
        ]}),
        QueueBucket::MyPrs,
    );
    let mentioned = parse_github_search_prs(
        &json!({ "items": [
            search_item("owner/other", 3, "Mentioned", "carol", "2024-03-03T00:00:00Z", false),
        ]}),
        QueueBucket::Mentioned,
    );

    let merged = merge_inbox(vec![mine, needs_review, mentioned]);
    assert_eq!(merged.len(), 3);

    let numbers: Vec<u64> = merged.iter().map(|p| p.number).collect();
    assert_eq!(numbers, vec![2, 3, 1], "sorted by updated_at descending");

    // The first occurrence wins the other fields, but the bucket is upgraded.
    let one = merged.iter().find(|p| p.number == 1).unwrap();
    assert_eq!(one.bucket, QueueBucket::NeedsReview);
    assert_eq!(one.title, "My PR");
    assert_eq!(one.updated_at, "2024-02-01T00:00:00Z");
    assert_eq!(one.repo_slug, "owner/repo");
    assert_eq!(merged[0].bucket, QueueBucket::NeedsReview);
    assert_eq!(merged[1].bucket, QueueBucket::Mentioned);

    // A lower-priority duplicate never downgrades an existing bucket.
    let downgrade = merge_inbox(vec![
        parse_github_search_prs(
            &json!({ "items": [
                search_item("o/r", 9, "T", "a", "2024-01-01T00:00:00Z", false),
            ]}),
            QueueBucket::MyPrs,
        ),
        parse_github_search_prs(
            &json!({ "items": [
                search_item("o/r", 9, "T", "a", "2024-01-01T00:00:00Z", false),
            ]}),
            QueueBucket::Mentioned,
        ),
    ]);
    assert_eq!(downgrade.len(), 1);
    assert_eq!(downgrade[0].bucket, QueueBucket::MyPrs);
}

// ------------------------------------------------------- github repo / stars

#[test]
fn github_repo_prs_use_repo_open_bucket_and_normalized_slug() {
    let value = json!([
        {
            "number": 7,
            "title": "Open PR",
            "user": { "login": "alice" },
            "updated_at": "2024-03-04T00:00:00Z",
            "draft": false,
            "head": { "ref": "feature", "sha": "abc123" },
            "base": { "ref": "main" }
        },
        { "title": "missing number", "user": { "login": "bob" } }
    ]);

    let prs = parse_github_repo_prs(&value, "Owner/Repo.git");
    assert_eq!(prs.len(), 1);
    let pr = &prs[0];
    assert_eq!(pr.provider, ProviderId::GITHUB);
    assert_eq!(pr.repo_slug, "Owner/Repo");
    assert_eq!(pr.address, "Owner/Repo#7");
    assert_eq!(pr.number, 7);
    assert_eq!(pr.title, "Open PR");
    assert_eq!(pr.author, "alice");
    assert_eq!(pr.bucket, QueueBucket::RepoOpen);
    assert_eq!(pr.head_ref.as_deref(), Some("feature"));
    assert_eq!(pr.base_ref.as_deref(), Some("main"));
    assert_eq!(pr.head_oid.as_deref(), Some("abc123"));
    assert_eq!(pr.checks, ChecksState::Unknown);
    assert!(!pr.draft);

    assert!(parse_github_repo_prs(&json!({ "message": "Not Found" }), "o/r").is_empty());
}

#[test]
fn github_starred_parses_metadata_and_skips_invalid_names() {
    let value = json!([
        {
            "full_name": "rust-lang/rust",
            "description": "Empowering everyone",
            "language": "Rust",
            "stargazers_count": 100000,
            "default_branch": "master"
        },
        { "full_name": "minimal/repo", "stargazers_count": 0 },
        { "full_name": "not-a-slug" },
        { "description": "no name" }
    ]);

    let starred = parse_github_starred(&value);
    assert_eq!(starred.len(), 2);

    assert_eq!(starred[0].provider, ProviderId::GITHUB);
    assert_eq!(starred[0].slug, "rust-lang/rust");
    assert_eq!(starred[0].description, "Empowering everyone");
    assert_eq!(starred[0].language.as_deref(), Some("Rust"));
    assert_eq!(starred[0].stars, 100_000);
    assert_eq!(starred[0].default_branch, "master");

    assert_eq!(starred[1].slug, "minimal/repo");
    assert_eq!(starred[1].description, "");
    assert_eq!(starred[1].language, None);
    assert_eq!(starred[1].stars, 0);
    assert_eq!(starred[1].default_branch, "main");

    assert!(parse_github_starred(&json!({ "message": "Bad credentials" })).is_empty());
}

// ------------------------------------------------------------ pr briefing

#[test]
fn github_pr_briefing_parses_summary_and_limits_files() {
    let files: Vec<Value> = (0..25)
        .map(|i| json!({ "filename": format!("src/file-{i}.rs"), "additions": 1, "deletions": 2 }))
        .collect();
    let files = Value::Array(files);
    let pr = json!({
        "number": 42,
        "title": "Add the cache",
        "body": "  A short description.\n",
        "user": { "login": "octocat" },
        "updated_at": "2024-03-01T00:00:00Z",
        "draft": true,
        "additions": 10,
        "deletions": 3,
        "changed_files": 25,
        "head": { "ref": "feature", "sha": "deadbeef" },
        "base": { "ref": "main" }
    });

    let briefing = parse_github_pr_briefing(&pr, Some(&files), "owner/repo").unwrap();
    assert_eq!(briefing.summary.provider, ProviderId::GITHUB);
    assert_eq!(briefing.summary.repo_slug, "owner/repo");
    assert_eq!(briefing.summary.number, 42);
    assert_eq!(briefing.summary.address, "owner/repo#42");
    assert_eq!(briefing.summary.title, "Add the cache");
    assert_eq!(briefing.summary.author, "octocat");
    assert_eq!(briefing.summary.bucket, QueueBucket::RepoOpen);
    assert!(briefing.summary.draft);
    assert_eq!(briefing.summary.additions, Some(10));
    assert_eq!(briefing.summary.deletions, Some(3));
    assert_eq!(briefing.summary.changed_files, Some(25));
    assert_eq!(briefing.summary.head_ref.as_deref(), Some("feature"));
    assert_eq!(briefing.summary.base_ref.as_deref(), Some("main"));
    assert_eq!(briefing.summary.head_oid.as_deref(), Some("deadbeef"));

    assert_eq!(briefing.body_excerpt, "A short description.");
    assert_eq!(briefing.checks_summary, "");
    assert_eq!(briefing.files.len(), 20);
    assert_eq!(briefing.files[0].path, "src/file-0.rs");
    assert_eq!(briefing.files[19].path, "src/file-19.rs");
    assert_eq!(briefing.files[0].additions, 1);
    assert_eq!(briefing.files[0].deletions, 2);

    // Missing files and missing bodies degrade to empty values.
    let sparse = parse_github_pr_briefing(
        &json!({ "number": 1, "title": "Sparse", "user": { "login": "a" } }),
        None,
        "o/r",
    )
    .unwrap();
    assert!(sparse.files.is_empty());
    assert_eq!(sparse.body_excerpt, "");
    assert_eq!(sparse.summary.additions, None);
    assert_eq!(sparse.summary.changed_files, None);
    assert_eq!(sparse.summary.author, "a");
    assert!(!sparse.summary.draft);

    // File entries without a filename are skipped rather than failing the briefing.
    let partial = parse_github_pr_briefing(
        &json!({ "number": 2, "title": "Partial" }),
        Some(&json!([{ "additions": 4 }, { "filename": "kept.rs" }])),
        "o/r",
    )
    .unwrap();
    assert_eq!(partial.files.len(), 1);
    assert_eq!(partial.files[0].path, "kept.rs");
    assert_eq!(partial.files[0].additions, 0);
    assert_eq!(partial.files[0].deletions, 0);
    // A missing author is reported as unknown.
    assert_eq!(partial.summary.author, "unknown");

    // Invalid slugs and incomplete PR responses are errors.
    assert!(parse_github_pr_briefing(&pr, None, "not-a-slug").is_err());
    assert!(parse_github_pr_briefing(&pr, None, "o/r/../evil").is_err());
    assert!(parse_github_pr_briefing(&json!({ "title": "no number" }), None, "o/r").is_err());
    assert!(parse_github_pr_briefing(&json!({ "number": 3 }), None, "o/r").is_err());
}

#[test]
fn briefing_excerpt_truncates_at_a_multibyte_boundary() {
    // 599 ASCII characters followed by multi-byte characters: the 600-character cut lands
    // inside the multi-byte run, so the slice must end on a char boundary.
    let body = format!("{}é{}", "a".repeat(599), "é".repeat(200));
    let pr = json!({ "number": 1, "title": "T", "body": body });
    let briefing = parse_github_pr_briefing(&pr, None, "o/r").unwrap();

    assert_eq!(briefing.body_excerpt.chars().count(), 601);
    assert_eq!(
        briefing.body_excerpt,
        format!("{}é…", "a".repeat(599)),
        "the cut keeps whole characters and appends one ellipsis"
    );

    // Over-long ASCII bodies keep exactly 600 characters.
    let ascii = json!({ "number": 1, "title": "T", "body": "x".repeat(700) });
    let briefing = parse_github_pr_briefing(&ascii, None, "o/r").unwrap();
    assert_eq!(briefing.body_excerpt, format!("{}…", "x".repeat(600)));

    // Trailing whitespace is trimmed from the excerpt; short bodies are untouched.
    let trailing = json!({ "number": 1, "title": "T", "body": "  hello  \n" });
    assert_eq!(
        parse_github_pr_briefing(&trailing, None, "o/r")
            .unwrap()
            .body_excerpt,
        "hello"
    );
    let long_trailing = json!({
        "number": 1,
        "title": "T",
        "body": format!("{}   ", "y".repeat(650))
    });
    assert_eq!(
        parse_github_pr_briefing(&long_trailing, None, "o/r")
            .unwrap()
            .body_excerpt,
        format!("{}…", "y".repeat(600))
    );
}

// -------------------------------------------------------------- gitlab MRs

#[test]
fn gitlab_mrs_prefer_references_full_slug() {
    let value = json!([
        {
            "iid": 42,
            "title": "Draft: Rework",
            "draft": true,
            "author": { "username": "gluser" },
            "updated_at": "2024-03-02T00:00:00Z",
            "references": { "full": "group/sub/project!42" },
            "web_url": "https://gitlab.com/ignored/other/-/merge_requests/42",
            "source_branch": "feature",
            "target_branch": "main",
            "sha": "cafe"
        }
    ]);

    let mrs = parse_gitlab_mrs(&value, QueueBucket::NeedsReview, None);
    assert_eq!(mrs.len(), 1);
    let mr = &mrs[0];
    assert_eq!(mr.provider, ProviderId::GITLAB);
    assert_eq!(mr.repo_slug, "group/sub/project");
    assert_eq!(mr.address, "group/sub/project!42");
    assert_eq!(mr.number, 42);
    assert_eq!(mr.title, "Draft: Rework");
    assert_eq!(mr.author, "gluser");
    assert_eq!(mr.bucket, QueueBucket::NeedsReview);
    assert!(mr.draft);
    assert_eq!(mr.head_ref.as_deref(), Some("feature"));
    assert_eq!(mr.base_ref.as_deref(), Some("main"));
    assert_eq!(mr.head_oid.as_deref(), Some("cafe"));
    assert_eq!(mr.checks, ChecksState::Unknown);
}

#[test]
fn gitlab_mrs_fall_back_to_web_url_then_default_slug() {
    let value = json!([
        {
            "iid": 7,
            "title": "From web url",
            "work_in_progress": true,
            "author": { "username": "u" },
            "web_url": "https://gitlab.com/group/proj/-/merge_requests/7"
        },
        {
            "iid": 8,
            "title": "No slug anywhere",
            "author": { "username": "u" }
        },
        {
            "iid": 9,
            "title": "Also no slug"
        }
    ]);

    let mrs = parse_gitlab_mrs(&value, QueueBucket::MyPrs, Some("fallback/repo"));
    assert_eq!(mrs.len(), 3, "an unresolvable slug is fine with a default");

    assert_eq!(mrs[0].repo_slug, "group/proj");
    assert_eq!(mrs[0].address, "group/proj!7");
    assert!(mrs[0].draft, "work_in_progress implies draft");
    assert_eq!(mrs[0].bucket, QueueBucket::MyPrs);
    assert_eq!(mrs[0].updated_at, "");
    assert_eq!(mrs[1].repo_slug, "fallback/repo");
    assert_eq!(mrs[1].address, "fallback/repo!8");
    assert!(!mrs[1].draft);
    assert_eq!(mrs[1].author, "u");
    assert_eq!(mrs[2].author, "unknown");
    assert_eq!(mrs[2].address, "fallback/repo!9");

    // Without a default slug, items with no usable reference are dropped.
    let dropped = parse_gitlab_mrs(&value, QueueBucket::MyPrs, None);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].repo_slug, "group/proj");

    // Non-array responses yield nothing.
    assert!(parse_gitlab_mrs(&json!({ "message": "401" }), QueueBucket::MyPrs, None).is_empty());

    // Explicit false flags stay non-draft.
    let flags = parse_gitlab_mrs(
        &json!([{
            "iid": 1,
            "title": "T",
            "draft": false,
            "work_in_progress": true,
            "web_url": "https://gitlab.com/g/p/-/merge_requests/1"
        }]),
        QueueBucket::RepoOpen,
        None,
    );
    assert!(!flags[0].draft, "an explicit `draft: false` wins");
}

// ------------------------------------------------------- porcelain v2

#[test]
fn porcelain_reports_branch_ahead_staged_and_unstaged() {
    let raw = b"# branch.oid 1111111111111111111111111111111111111111\n\
# branch.head main\n\
# branch.upstream origin/main\n\
# branch.ab +2 -1\n\
1 M. N... 100644 100644 100644 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb staged.rs\n\
1 .M N... 100644 100644 100644 cccccccccccccccccccccccccccccccccccccccc dddddddddddddddddddddddddddddddddddddddd unstaged.rs\n\
? untracked.txt\n";

    let (branch, dirty, staged, ahead, files) = parse_porcelain_v2(raw);
    assert_eq!(branch, "main");
    assert_eq!(ahead, 2);
    assert_eq!(staged, 1);
    assert_eq!(dirty, 2, "unstaged modification plus untracked file");
    assert_eq!(
        files,
        vec![
            "M staged.rs".to_string(),
            "M unstaged.rs".to_string(),
            "?? untracked.txt".to_string()
        ]
    );
}

#[test]
fn porcelain_handles_detached_head_and_empty_output() {
    let detached = parse_porcelain_v2(
        b"# branch.oid 1234\n# branch.head (detached)\n# branch.ab +0 -0\n? file.txt\n",
    );
    assert_eq!(detached.0, "(detached)");
    assert_eq!(detached.1, 1);
    assert_eq!(detached.2, 0);
    assert_eq!(detached.3, 0);
    assert_eq!(detached.4, vec!["?? file.txt".to_string()]);

    // No branch header means an unknown branch name rather than an empty label.
    let empty = parse_porcelain_v2(b"");
    assert_eq!(empty, ("HEAD".to_string(), 0, 0, 0, Vec::new()));

    // Only the `+ahead` half of branch.ab is used.
    let behind_only = parse_porcelain_v2(b"# branch.head main\n# branch.ab +0 -5\n");
    assert_eq!(behind_only.3, 0);
}

#[test]
fn porcelain_parses_rename_records() {
    let raw = b"# branch.head main\n\
2 R. N... 100644 100644 100644 1111111111111111111111111111111111111111 2222222222222222222222222222222222222222 R100 renamed.rs\told.rs\n";

    let (branch, dirty, staged, ahead, files) = parse_porcelain_v2(raw);
    assert_eq!(branch, "main");
    assert_eq!(staged, 1);
    assert_eq!(dirty, 0);
    assert_eq!(ahead, 0);
    assert_eq!(files, vec!["R renamed.rs".to_string()]);
}

#[test]
fn porcelain_truncates_long_file_lists() {
    let mut raw = String::from("# branch.head main\n");
    for i in 0..17 {
        raw.push_str(&format!("? f{i}.txt\n"));
    }

    let (branch, dirty, staged, ahead, files) = parse_porcelain_v2(raw.as_bytes());
    assert_eq!(branch, "main");
    assert_eq!(dirty, 17);
    assert_eq!(staged, 0);
    assert_eq!(ahead, 0);
    assert_eq!(files.len(), 16);
    assert_eq!(files[14], "?? f14.txt");
    assert_eq!(files[15], "…2 more");

    // Exactly 15 files is not truncated.
    let mut exact = String::from("# branch.head main\n");
    for i in 0..15 {
        exact.push_str(&format!("? f{i}.txt\n"));
    }
    let files = parse_porcelain_v2(exact.as_bytes()).4;
    assert_eq!(files.len(), 15);
    assert!(files.iter().all(|f| f.starts_with("?? ")));
}

// ------------------------------------------------------------------- store

fn summary(repo: &str, number: u64, title: &str, updated_at: &str) -> Value {
    json!({
        "repository_url": format!("https://api.github.com/repos/{repo}"),
        "number": number,
        "title": title,
        "user": { "login": "alice" },
        "updated_at": updated_at,
        "draft": false,
    })
}

#[test]
fn home_cache_round_trips_through_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();

    // A fresh store has no cache row at all.
    assert_eq!(store.home_cache().unwrap(), HomeCache::default());

    let inbox = parse_github_search_prs(
        &json!({ "items": [
            summary("owner/repo", 1, "Needs review", "2024-03-01T00:00:00Z"),
            summary("owner/repo", 2, "Mine", "2024-03-02T00:00:00Z"),
        ]}),
        QueueBucket::NeedsReview,
    );
    let repo_prs = parse_github_repo_prs(
        &json!([{
            "number": 5,
            "title": "Open",
            "user": { "login": "bob" },
            "head": { "ref": "f", "sha": "abc" },
            "base": { "ref": "main" }
        }]),
        "owner/repo",
    );
    let starred = parse_github_starred(&json!([{
        "full_name": "owner/repo",
        "stargazers_count": 12
    }]));

    let mut cache = HomeCache {
        synced_at: Some(1_700_000_000),
        inbox: inbox.clone(),
        starred: starred.clone(),
        ..Default::default()
    };
    cache.repo_prs.insert(
        HomeCache::repo_key(&ProviderId::GITHUB, "Owner/Repo"),
        repo_prs.clone(),
    );

    store.save_home_cache(&cache).unwrap();
    assert_eq!(store.home_cache().unwrap(), cache);

    // Saving repo PRs merges into the rest of the cached Home state.
    let other_key = HomeCache::repo_key(&ProviderId::GITLAB, "group/proj");
    let other_prs = parse_gitlab_mrs(
        &json!([{ "iid": 9, "title": "MR", "references": { "full": "group/proj!9" } }]),
        QueueBucket::RepoOpen,
        None,
    );
    store
        .save_repo_prs_cache(&other_key, other_prs.clone())
        .unwrap();

    let after = store.home_cache().unwrap();
    assert_eq!(after.synced_at, cache.synced_at);
    assert_eq!(after.inbox, inbox);
    assert_eq!(after.starred, starred);
    assert_eq!(
        after
            .repo_prs
            .get(&HomeCache::repo_key(&ProviderId::GITHUB, "Owner/Repo"))
            .cloned(),
        Some(repo_prs)
    );
    assert_eq!(after.repo_prs.get(&other_key).cloned(), Some(other_prs));
    assert_eq!(after.repo_prs.len(), 2);

    // The cache key is canonicalized to lowercase.
    assert_eq!(
        HomeCache::repo_key(&ProviderId::GITHUB, " Owner/Repo "),
        "github:owner/repo"
    );
}

#[test]
fn home_cache_falls_back_to_default_on_a_corrupt_row() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let cache = HomeCache {
        synced_at: Some(123),
        ..Default::default()
    };
    store.save_home_cache(&cache).unwrap();
    drop(store);

    let conn = rusqlite::Connection::open(dir.path().join("review.sqlite3")).unwrap();
    conn.execute(
        "UPDATE home_cache SET data = '{corrupt' WHERE key = 'default'",
        [],
    )
    .unwrap();
    drop(conn);

    let store = Store::open(dir.path()).unwrap();
    assert_eq!(
        store.home_cache().unwrap(),
        HomeCache::default(),
        "an unreadable cache row degrades to an empty cache"
    );

    // The store remains usable after the fallback.
    let fresh = HomeCache {
        synced_at: Some(456),
        ..Default::default()
    };
    store.save_home_cache(&fresh).unwrap();
    assert_eq!(store.home_cache().unwrap(), fresh);
}

// ---------------------------------------------------------- local git repo

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.stderr);
}

#[test]
fn summarize_real_local_repository() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-b", "main"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    std::fs::write(root.join("base.txt"), "base\n").unwrap();
    git(root, &["add", "base.txt"]);
    git(root, &["commit", "-m", "base"]);

    // One staged addition and one untracked file.
    std::fs::write(root.join("staged.txt"), "staged\n").unwrap();
    git(root, &["add", "staged.txt"]);
    std::fs::write(root.join("untracked.txt"), "loose\n").unwrap();

    let git_program = resolve_program("git").expect("git is on PATH");
    let local = LocalGit::new(git_program);
    let summary = summarize_local_repo(Some(&local), root, Cancellation::default());

    assert_eq!(summary.error, None);
    assert_eq!(summary.path.as_path(), root);
    assert_eq!(summary.branch, "main");
    assert_eq!(summary.staged_count, 1);
    assert_eq!(summary.dirty_count, 1, "the untracked file is dirty");
    assert_eq!(summary.ahead_count, 0);

    let mut files = summary.changed_files.clone();
    files.sort();
    assert_eq!(
        files,
        vec!["?? untracked.txt".to_string(), "A staged.txt".to_string()]
    );

    // A non-repository path reports an error instead of panicking.
    let outside = tempfile::tempdir().unwrap();
    let broken = summarize_local_repo(Some(&local), outside.path(), Cancellation::default());
    assert!(broken.error.is_some());
    assert_eq!(broken.branch, "");
    assert_eq!(broken.dirty_count, 0);
    assert!(broken.changed_files.is_empty());

    // Without a Git binary the summary explains itself.
    let missing = summarize_local_repo(None, root, Cancellation::default());
    assert_eq!(missing.error.as_deref(), Some("Git was not found"));
    assert_eq!(missing.path.as_path(), root);
    assert_eq!(missing.staged_count, 0);
}

#[test]
fn porcelain_parses_unmerged_records_and_paths_with_spaces() {
    let raw = b"# branch.head topic\n\
1 .M N... 100644 100644 100644 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb dir/my file.rs\n\
u UU N... 100644 100644 100644 100644 aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb cccccccccccccccccccccccccccccccccccccccc conflict file.rs\n";

    let (branch, dirty, staged, ahead, files) = parse_porcelain_v2(raw);
    assert_eq!(branch, "topic");
    assert_eq!(dirty, 2);
    assert_eq!(staged, 0);
    assert_eq!(ahead, 0);
    assert_eq!(
        files,
        vec![
            "M dir/my file.rs".to_string(),
            "U conflict file.rs".to_string()
        ]
    );
}

#[cfg(unix)]
fn write_fake_cli(path: &Path, script: &str) {
    use std::{io::Write, process::Stdio};
    let mut writer = Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1" && chmod 700 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    writer
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    assert!(writer.wait().unwrap().success());
}

#[cfg(unix)]
#[test]
fn refresh_github_and_gitlab_keeps_gitlab_results_when_gh_fails() {
    use diffz_adapters::{
        github::GithubReader, gitlab::GitlabReader, home::refresh_github_and_gitlab,
    };

    let dir = tempfile::tempdir().unwrap();
    let gh_path = dir.path().join("fake-gh");
    let glab_path = dir.path().join("fake-glab");

    write_fake_cli(&gh_path, "#!/bin/sh\necho 'not logged in' >&2\nexit 1\n");
    write_fake_cli(
        &glab_path,
        r#"#!/bin/sh
printf 'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n'
case "$*" in
  *reviews_for_me*)
    printf '[{"iid":42,"title":"Review GL","author":{"username":"gluser"},"updated_at":"2024-04-01T00:00:00Z","references":{"full":"group/proj!42"}}]'
    ;;
  *)
    printf '[]'
    ;;
esac
"#,
    );

    let gh = GithubReader::new(gh_path);
    let glab = GitlabReader::new(glab_path);
    let (inbox, starred) =
        refresh_github_and_gitlab(Some(&gh), Some(&glab), true, Cancellation::default()).unwrap();

    assert!(starred.is_empty());
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].provider, ProviderId::GITLAB);
    assert_eq!(inbox[0].repo_slug, "group/proj");
    assert_eq!(inbox[0].number, 42);
    assert_eq!(inbox[0].bucket, QueueBucket::NeedsReview);
}

#[cfg(unix)]
#[test]
fn check_upstream_freshness_validates_oids_before_compare() {
    use diffz_adapters::{github::GithubReader, home::check_upstream_freshness};
    use diffz_core::{domain::SnapshotId, provider::RecentSession};

    let dir = tempfile::tempdir().unwrap();
    let gh_path = dir.path().join("fake-gh");
    let log_path = dir.path().join("calls.log");

    write_fake_cli(
        &gh_path,
        &format!(
            r#"#!/bin/sh
echo "$*" >> "{}"
printf 'HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n'
case "$*" in
  *"/pulls/10"*)
    printf '{{"head":{{"sha":"abcdef1234567890"}}}}'
    ;;
  *"/compare/"*)
    printf '{{"ahead_by":3}}'
    ;;
  *)
    printf '{{}}'
    ;;
esac
"#,
            log_path.display()
        ),
    );

    let gh = GithubReader::new(gh_path);
    let valid = RecentSession {
        id: SnapshotId("s-valid".into()),
        title: "Valid".into(),
        updated_at: 100,
        draft_count: 0,
        reviewed_files: 0,
        total_files: 1,
        provider: Some(ProviderId::GITHUB),
        repo_slug: Some("owner/repo".into()),
        pr_number: Some(10),
        head_oid: Some("11111112222222".into()),
        local_path: None,
    };
    let invalid = RecentSession {
        id: SnapshotId("s-evil".into()),
        title: "Evil".into(),
        head_oid: Some("../evil".into()),
        ..valid.clone()
    };

    let res = check_upstream_freshness(Some(&gh), &[valid, invalid], Cancellation::default());
    assert_eq!(res.len(), 2);
    assert!(res[0].newer_available);
    assert_eq!(res[0].ahead_commits, Some(3));
    assert!(res[1].newer_available);
    assert_eq!(res[1].ahead_commits, None);

    let calls = std::fs::read_to_string(&log_path).unwrap();
    assert!(
        !calls.contains("../evil"),
        "invalid OID leaked into compare call: {calls}"
    );
}
