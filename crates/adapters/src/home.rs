//! Read-only discovery adapters and pure parsers for Git Home.
use crate::{
    Result,
    github::{GithubReader, encode_path},
    gitlab::GitlabReader,
    local_git::LocalGit,
    process::{ProcessRequest, Runner},
};
use diffz_core::{
    domain::ProviderId,
    home::{
        BriefingFile, ChecksState, LocalRepoSummary, ProviderHealth, QueueBucket, RemotePrBriefing,
        RemotePrSummary, SavedRepo, StarredRepo, ToolStatus, UpstreamFreshness,
    },
    provider::{Cancellation, RecentSession},
};
use serde_json::Value;
use std::{collections::HashMap, path::Path, thread, time::Duration};

const HEALTH_TIMEOUT: Duration = Duration::from_secs(10);
const BRIEFING_EXCERPT_CHARS: usize = 600;
const MAX_BRIEFING_FILES: usize = 20;
const MAX_LOCAL_FILES: usize = 15;
const MAX_FRESHNESS_CHECKS: usize = 5;

fn extract_account_token(line: &str) -> Option<&str> {
    for marker in ["account ", "as "] {
        if let Some(rest) = line.split(marker).nth(1) {
            let token = rest
                .split_whitespace()
                .next()?
                .trim_matches(|c: char| matches!(c, '(' | ')' | ',' | '.' | '\'' | '"'));
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    None
}

pub fn parse_gh_auth_status(stdout: &[u8], stderr: &[u8], success: bool) -> ProviderHealth {
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    );
    if success {
        let detail = combined
            .lines()
            .find_map(extract_account_token)
            .map_or_else(|| "ready".into(), |u| format!("@{u}"));
        ProviderHealth {
            tool: "gh".into(),
            status: ToolStatus::Ready,
            detail,
            fix_command: None,
        }
    } else {
        let lower = combined.to_ascii_lowercase();
        let status = if lower.contains("network")
            || lower.contains("timeout")
            || lower.contains("could not resolve")
            || lower.contains("connection")
        {
            ToolStatus::Offline
        } else if lower.contains("rate limit") {
            // gh calls the token invalid when GitHub refuses the check itself.
            ToolStatus::Error
        } else {
            ToolStatus::Unauthenticated
        };
        ProviderHealth {
            tool: "gh".into(),
            status,
            detail: match status {
                ToolStatus::Offline => "offline",
                ToolStatus::Error => "rate limited",
                _ => "sign in needed",
            }
            .into(),
            fix_command: (status == ToolStatus::Unauthenticated).then(|| "gh auth login".into()),
        }
    }
}

pub fn parse_glab_auth_status(stdout: &[u8], stderr: &[u8], success: bool) -> ProviderHealth {
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(stdout),
        String::from_utf8_lossy(stderr)
    );
    if success {
        let detail = combined
            .lines()
            .find_map(extract_account_token)
            .map_or_else(|| "gitlab.com".into(), |u| format!("@{u}"));
        ProviderHealth {
            tool: "glab".into(),
            status: ToolStatus::Ready,
            detail,
            fix_command: None,
        }
    } else {
        let lower = combined.to_ascii_lowercase();
        let status = if lower.contains("network")
            || lower.contains("timeout")
            || lower.contains("could not resolve")
        {
            ToolStatus::Offline
        } else {
            ToolStatus::Unauthenticated
        };
        ProviderHealth {
            tool: "glab".into(),
            status,
            detail: if status == ToolStatus::Offline {
                "offline".into()
            } else {
                "optional".into()
            },
            fix_command: (status == ToolStatus::Unauthenticated).then(|| "glab auth login".into()),
        }
    }
}

pub fn parse_git_version(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    text.split_whitespace()
        .find(|w| w.bytes().next().is_some_and(|b| b.is_ascii_digit()))
        .unwrap_or("ready")
        .to_string()
}

fn slug_from_repository_url(url: &str) -> Option<String> {
    let (_, tail) = url.split_once("/repos/")?;
    SavedRepo::normalize_slug(tail)
}

pub fn parse_github_search_prs(value: &Value, bucket: QueueBucket) -> Vec<RemotePrSummary> {
    let Some(items) = value.get("items").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let repo_slug = item
                .get("repository_url")
                .and_then(Value::as_str)
                .and_then(slug_from_repository_url)?;
            let number = item.get("number").and_then(Value::as_u64)?;
            let title = item.get("title").and_then(Value::as_str)?.to_string();
            let author = item
                .pointer("/user/login")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            let updated_at = item
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let draft = item.get("draft").and_then(Value::as_bool).unwrap_or(false);
            Some(RemotePrSummary {
                provider: ProviderId::GITHUB,
                address: format!("{repo_slug}#{number}"),
                repo_slug,
                number,
                title,
                author,
                updated_at,
                bucket,
                draft,
                checks: ChecksState::Unknown,
                decision: None,
                additions: None,
                deletions: None,
                changed_files: None,
                head_ref: None,
                base_ref: None,
                head_oid: None,
            })
        })
        .collect()
}

/// Deduplicates PRs across buckets, keeping the highest-priority `QueueBucket`.
pub fn merge_inbox(lists: Vec<Vec<RemotePrSummary>>) -> Vec<RemotePrSummary> {
    let mut index_by_key: HashMap<(String, String, u64), usize> = HashMap::new();
    let mut out: Vec<RemotePrSummary> = Vec::new();
    for list in lists {
        for pr in list {
            let key = (
                pr.provider.as_str().to_ascii_lowercase(),
                pr.repo_slug.to_ascii_lowercase(),
                pr.number,
            );
            if let Some(&idx) = index_by_key.get(&key) {
                if pr.bucket.rank() > out[idx].bucket.rank() {
                    out[idx].bucket = pr.bucket;
                }
            } else {
                index_by_key.insert(key, out.len());
                out.push(pr);
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

pub fn parse_github_repo_prs(value: &Value, repo_slug: &str) -> Vec<RemotePrSummary> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let normalized = SavedRepo::normalize_slug(repo_slug).unwrap_or_else(|| repo_slug.to_string());
    items
        .iter()
        .filter_map(|item| {
            let number = item.get("number").and_then(Value::as_u64)?;
            let title = item.get("title").and_then(Value::as_str)?.to_string();
            let author = item
                .pointer("/user/login")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            let updated_at = item
                .get("updated_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let draft = item.get("draft").and_then(Value::as_bool).unwrap_or(false);
            Some(RemotePrSummary {
                provider: ProviderId::GITHUB,
                address: format!("{normalized}#{number}"),
                repo_slug: normalized.clone(),
                number,
                title,
                author,
                updated_at,
                bucket: QueueBucket::RepoOpen,
                draft,
                checks: ChecksState::Unknown,
                decision: None,
                additions: None,
                deletions: None,
                changed_files: None,
                head_ref: item
                    .pointer("/head/ref")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                base_ref: item
                    .pointer("/base/ref")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                head_oid: item
                    .pointer("/head/sha")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
        })
        .collect()
}

pub fn parse_github_starred(value: &Value) -> Vec<StarredRepo> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let slug = item
                .get("full_name")
                .and_then(Value::as_str)
                .and_then(SavedRepo::normalize_slug)?;
            Some(StarredRepo {
                provider: ProviderId::GITHUB,
                slug,
                description: item
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                language: item
                    .get("language")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                stars: item
                    .get("stargazers_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                default_branch: item
                    .get("default_branch")
                    .and_then(Value::as_str)
                    .unwrap_or("main")
                    .to_string(),
            })
        })
        .collect()
}

fn truncate_excerpt(body: &str, max_chars: usize) -> String {
    let trimmed = body.trim();
    if let Some((idx, _)) = trimmed.char_indices().nth(max_chars) {
        return format!("{}…", without_cut_markup(&trimmed[..idx]).trim_end());
    }
    trimmed.to_string()
}

/// Drop a tag or link destination the cut left open, which would render as raw source.
fn without_cut_markup(cut: &str) -> &str {
    if let Some(at) = cut.rfind('<')
        && !cut[at..].contains('>')
        && cut[at + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!')
    {
        return &cut[..at];
    }
    if let Some(at) = cut.rfind("](")
        && !cut[at..].contains([')', '\n'])
        && let Some(open) = cut[..at].rfind('[')
    {
        return cut[..open].trim_end_matches('!');
    }
    cut
}

#[cfg(test)]
mod excerpt_tests {
    use super::truncate_excerpt;

    #[test]
    fn a_cut_inside_markup_drops_the_unfinished_piece() {
        let cut = |body: &str, at: &str| truncate_excerpt(body, body.find(at).unwrap() + at.len());
        assert_eq!(
            cut("Read <a href=\"https://x.org\">it</a>", "https"),
            "Read…"
        );
        assert_eq!(cut("Read [notes](https://x.org) now", "https"), "Read…");
        assert_eq!(cut("See ![shot](https://x.org/a.png) now", "https"), "See…");
        assert_eq!(
            cut("Keep a < b when it is short", "when"),
            "Keep a < b when…"
        );
        assert_eq!(
            cut("Read [notes](https://x.org) now and then", "now"),
            "Read [notes](https://x.org) now…"
        );
    }
}

pub fn parse_github_pr_briefing(
    pr_json: &Value,
    files_json: Option<&Value>,
    repo_slug: &str,
) -> Result<RemotePrBriefing> {
    let normalized = SavedRepo::normalize_slug(repo_slug).ok_or("invalid repository slug")?;
    let number = pr_json
        .get("number")
        .and_then(Value::as_u64)
        .ok_or("GitHub PR response is missing number")?;
    let title = pr_json
        .get("title")
        .and_then(Value::as_str)
        .ok_or("GitHub PR response is missing title")?
        .to_string();
    let files = files_json
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(MAX_BRIEFING_FILES)
                .filter_map(|f| {
                    Some(BriefingFile {
                        path: f.get("filename").and_then(Value::as_str)?.to_string(),
                        additions: f.get("additions").and_then(Value::as_u64).unwrap_or(0) as usize,
                        deletions: f.get("deletions").and_then(Value::as_u64).unwrap_or(0) as usize,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let summary = RemotePrSummary {
        provider: ProviderId::GITHUB,
        address: format!("{normalized}#{number}"),
        repo_slug: normalized,
        number,
        title,
        author: pr_json
            .pointer("/user/login")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        updated_at: pr_json
            .get("updated_at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        bucket: QueueBucket::RepoOpen,
        draft: pr_json
            .get("draft")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        checks: ChecksState::Unknown,
        decision: None,
        additions: pr_json
            .get("additions")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
        deletions: pr_json
            .get("deletions")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
        changed_files: pr_json
            .get("changed_files")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
        head_ref: pr_json
            .pointer("/head/ref")
            .and_then(Value::as_str)
            .map(str::to_string),
        base_ref: pr_json
            .pointer("/base/ref")
            .and_then(Value::as_str)
            .map(str::to_string),
        head_oid: pr_json
            .pointer("/head/sha")
            .and_then(Value::as_str)
            .map(str::to_string),
    };
    let body_excerpt = pr_json
        .get("body")
        .and_then(Value::as_str)
        .map_or_else(String::new, |b| {
            truncate_excerpt(
                &crate::github::description::for_home(b),
                BRIEFING_EXCERPT_CHARS,
            )
        });
    Ok(RemotePrBriefing {
        summary,
        body_excerpt,
        checks_summary: String::new(),
        files,
    })
}

fn gitlab_slug_from_item(item: &Value, default_slug: Option<&str>) -> Option<String> {
    if let Some(full) = item.pointer("/references/full").and_then(Value::as_str)
        && let Some((proj, _)) = full.split_once('!')
        && let Some(norm) = SavedRepo::normalize_slug(proj)
    {
        return Some(norm);
    }
    if let Some(web_url) = item.get("web_url").and_then(Value::as_str)
        && let Ok(parsed) = url::Url::parse(web_url)
        && let Some((proj, _)) = parsed.path().trim_start_matches('/').split_once("/-/")
        && let Some(norm) = SavedRepo::normalize_slug(proj)
    {
        return Some(norm);
    }
    default_slug.and_then(SavedRepo::normalize_slug)
}

pub fn parse_gitlab_mrs(
    value: &Value,
    bucket: QueueBucket,
    default_slug: Option<&str>,
) -> Vec<RemotePrSummary> {
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let repo_slug = gitlab_slug_from_item(item, default_slug)?;
            let number = item.get("iid").and_then(Value::as_u64)?;
            let title = item.get("title").and_then(Value::as_str)?.to_string();
            let draft = item
                .get("draft")
                .and_then(Value::as_bool)
                .or_else(|| item.get("work_in_progress").and_then(Value::as_bool))
                .unwrap_or(false);
            Some(RemotePrSummary {
                provider: ProviderId::GITLAB,
                address: format!("{repo_slug}!{number}"),
                repo_slug,
                number,
                title,
                author: item
                    .pointer("/author/username")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
                updated_at: item
                    .get("updated_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                bucket,
                draft,
                checks: ChecksState::Unknown,
                decision: None,
                additions: None,
                deletions: None,
                changed_files: None,
                head_ref: item
                    .get("source_branch")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                base_ref: item
                    .get("target_branch")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                head_oid: item.get("sha").and_then(Value::as_str).map(str::to_string),
            })
        })
        .collect()
}

pub fn parse_porcelain_v2(bytes: &[u8]) -> (String, usize, usize, usize, Vec<String>) {
    let text = String::from_utf8_lossy(bytes);
    let mut branch = String::from("HEAD");
    let mut ahead = 0usize;
    let mut dirty = 0usize;
    let mut staged = 0usize;
    let mut files = Vec::new();

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                branch = trimmed.to_string();
            }
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            if let Some(token) = rest.split_whitespace().next()
                && let Some(num) = token.strip_prefix('+')
            {
                ahead = num.parse().unwrap_or(0);
            }
        } else if let Some(path) = line.strip_prefix("? ") {
            dirty += 1;
            files.push(format!("?? {path}"));
        } else if line.starts_with("1 ") || line.starts_with("2 ") {
            let xy = line.split_whitespace().nth(1).unwrap_or("..");
            let mut chars = xy.chars();
            let x = chars.next().unwrap_or('.');
            let y = chars.next().unwrap_or('.');
            if x != '.' {
                staged += 1;
            }
            if y != '.' {
                dirty += 1;
            }
            let path = if line.starts_with("2 ") {
                line.split('\t')
                    .next()
                    .and_then(|head| head.splitn(10, ' ').nth(9))
                    .unwrap_or("")
            } else {
                line.splitn(9, ' ').nth(8).unwrap_or("")
            };
            let code = if x != '.' { x } else { y };
            if !path.is_empty() {
                files.push(format!("{code} {path}"));
            }
        } else if line.starts_with("u ") {
            dirty += 1;
            let path = line.splitn(11, ' ').nth(10).unwrap_or("");
            if !path.is_empty() {
                files.push(format!("U {path}"));
            }
        }
    }

    if files.len() > MAX_LOCAL_FILES {
        let extra = files.len() - MAX_LOCAL_FILES;
        files.truncate(MAX_LOCAL_FILES);
        files.push(format!("…{extra} more"));
    }

    (branch, dirty, staged, ahead, files)
}

pub fn check_health(
    gh: Option<&Path>,
    glab: Option<&Path>,
    git: Option<&LocalGit>,
    cancel: Cancellation,
) -> Vec<ProviderHealth> {
    let gh_health = || match gh {
        None => ProviderHealth {
            tool: "gh".into(),
            status: ToolStatus::Missing,
            detail: "not installed".into(),
            fix_command: Some("gh auth login".into()),
        },
        Some(prog) => {
            let mut req = ProcessRequest::github(prog.to_path_buf(), "github.com").args([
                "auth",
                "status",
                "--hostname",
                "github.com",
            ]);
            req.deadline = HEALTH_TIMEOUT;
            match Runner::run(req, cancel.clone()) {
                Ok(output) => {
                    parse_gh_auth_status(&output.stdout, &output.stderr, output.status.success())
                }
                Err(e) => ProviderHealth {
                    tool: "gh".into(),
                    status: ToolStatus::Error,
                    detail: e.to_string(),
                    fix_command: Some("gh auth login".into()),
                },
            }
        }
    };

    let glab_health = || match glab {
        None => ProviderHealth {
            tool: "glab".into(),
            status: ToolStatus::Missing,
            detail: "optional".into(),
            fix_command: None,
        },
        Some(prog) => {
            let mut req = ProcessRequest::new(prog.to_path_buf()).args([
                "auth",
                "status",
                "--hostname",
                "gitlab.com",
            ]);
            req.deadline = HEALTH_TIMEOUT;
            match Runner::run(req, cancel.clone()) {
                Ok(output) => {
                    parse_glab_auth_status(&output.stdout, &output.stderr, output.status.success())
                }
                Err(e) => ProviderHealth {
                    tool: "glab".into(),
                    status: ToolStatus::Error,
                    detail: e.to_string(),
                    fix_command: Some("glab auth login".into()),
                },
            }
        }
    };

    let git_health = || match git {
        None => ProviderHealth {
            tool: "git".into(),
            status: ToolStatus::Missing,
            detail: "not installed".into(),
            fix_command: None,
        },
        Some(git) => {
            let mut req = ProcessRequest::new(git.program().to_path_buf()).args(["--version"]);
            req.deadline = HEALTH_TIMEOUT;
            match Runner::run(req, cancel.clone()) {
                Ok(output) if output.status.success() => ProviderHealth {
                    tool: "git".into(),
                    status: ToolStatus::Ready,
                    detail: parse_git_version(&output.stdout),
                    fix_command: None,
                },
                Ok(_) | Err(_) => ProviderHealth {
                    tool: "git".into(),
                    status: ToolStatus::Error,
                    detail: "unavailable".into(),
                    fix_command: None,
                },
            }
        }
    };

    thread::scope(|scope| {
        [
            scope.spawn(gh_health),
            scope.spawn(glab_health),
            scope.spawn(git_health),
        ]
        .map(|read| read.join().unwrap())
        .into()
    })
}

pub fn refresh_github_and_gitlab(
    gh: Option<&GithubReader>,
    glab: Option<&GitlabReader>,
    include_gitlab: bool,
    cancel: Cancellation,
) -> Result<(Vec<RemotePrSummary>, Vec<StarredRepo>)> {
    let (github, stars, gitlab) = thread::scope(|scope| {
        let cancel = &cancel;
        let github = gh.map(|gh| {
            [
                (
                    "search/issues?q=is:pr+is:open+review-requested:@me&sort=updated&per_page=30",
                    QueueBucket::NeedsReview,
                ),
                (
                    "search/issues?q=is:pr+is:open+author:@me&sort=updated&per_page=30",
                    QueueBucket::MyPrs,
                ),
                (
                    "search/issues?q=is:pr+is:open+mentions:@me&sort=updated&per_page=20",
                    QueueBucket::Mentioned,
                ),
            ]
            .map(|(endpoint, bucket)| {
                scope.spawn(move || {
                    gh.get_json("github.com", endpoint, cancel.clone())
                        .map(|json| parse_github_search_prs(&json, bucket))
                })
            })
        });
        let stars = gh.map(|gh| {
            scope.spawn(move || {
                gh.get_json(
                    "github.com",
                    "user/starred?sort=updated&per_page=50",
                    cancel.clone(),
                )
                .map(|json| parse_github_starred(&json))
            })
        });
        let gitlab = glab.filter(|_| include_gitlab).map(|glab| {
            [
                (
                    "merge_requests?state=opened&scope=reviews_for_me&per_page=30",
                    QueueBucket::NeedsReview,
                ),
                (
                    "merge_requests?state=opened&scope=created_by_me&per_page=30",
                    QueueBucket::MyPrs,
                ),
            ]
            .map(|(endpoint, bucket)| {
                scope.spawn(move || {
                    glab.get_host_json("gitlab.com", endpoint, cancel.clone())
                        .map(|json| parse_gitlab_mrs(&json, bucket, None))
                })
            })
        });
        (
            github.map(|reads| reads.map(|read| read.join().unwrap())),
            stars.map(|read| read.join().unwrap()),
            gitlab.map(|reads| reads.map(|read| read.join().unwrap())),
        )
    });
    let attempted = github.is_some() || gitlab.is_some();
    let mut any_ok = stars.as_ref().is_some_and(Result::is_ok);
    let mut lists = Vec::new();
    let mut first_err = None;
    for result in github
        .into_iter()
        .flatten()
        .chain(gitlab.into_iter().flatten())
    {
        match result {
            Ok(list) => {
                any_ok = true;
                lists.push(list);
            }
            Err(err) => {
                first_err.get_or_insert(err);
            }
        }
    }
    if attempted && !any_ok {
        return Err(first_err.unwrap_or_else(|| "Home refresh failed".into()));
    }

    let starred = stars.and_then(Result::ok).unwrap_or_default();
    Ok((merge_inbox(lists), starred))
}

pub fn fetch_repo_prs(
    gh: Option<&GithubReader>,
    glab: Option<&GitlabReader>,
    provider: &ProviderId,
    slug: &str,
    cancel: Cancellation,
) -> Result<Vec<RemotePrSummary>> {
    let normalized = SavedRepo::normalize_slug(slug).ok_or("invalid repository slug")?;
    if *provider == ProviderId::GITHUB {
        let gh = gh.ok_or("gh was not found")?;
        let endpoint = format!("repos/{normalized}/pulls?state=open&per_page=30");
        let json = gh.get_json("github.com", &endpoint, cancel)?;
        Ok(parse_github_repo_prs(&json, &normalized))
    } else if *provider == ProviderId::GITLAB {
        let glab = glab.ok_or("glab was not found")?;
        let encoded = encode_path(&normalized).replace('/', "%2F");
        let endpoint = format!("projects/{encoded}/merge_requests?state=opened&per_page=30");
        let json = glab.get_host_json("gitlab.com", &endpoint, cancel)?;
        Ok(parse_gitlab_mrs(
            &json,
            QueueBucket::RepoOpen,
            Some(&normalized),
        ))
    } else {
        Err(format!("Discovery is not supported for {provider}").into())
    }
}

pub fn fetch_pr_briefing(
    gh: Option<&GithubReader>,
    glab: Option<&GitlabReader>,
    provider: &ProviderId,
    slug: &str,
    number: u64,
    cancel: Cancellation,
) -> Result<RemotePrBriefing> {
    if number == 0 {
        return Err("PR number must be positive".into());
    }
    let normalized = SavedRepo::normalize_slug(slug).ok_or("invalid repository slug")?;
    if *provider == ProviderId::GITHUB {
        let gh = gh.ok_or("gh was not found")?;
        let (pr, files) = thread::scope(|scope| {
            let files = scope.spawn(|| {
                gh.get_json(
                    "github.com",
                    &format!("repos/{normalized}/pulls/{number}/files?per_page=30"),
                    cancel.clone(),
                )
            });
            let pr = gh.get_json(
                "github.com",
                &format!("repos/{normalized}/pulls/{number}"),
                cancel.clone(),
            );
            (pr, files.join().unwrap().ok())
        });
        parse_github_pr_briefing(&pr?, files.as_ref(), &normalized)
    } else if *provider == ProviderId::GITLAB {
        let glab = glab.ok_or("glab was not found")?;
        let encoded = encode_path(&normalized).replace('/', "%2F");
        let mr = glab.get_host_json(
            "gitlab.com",
            &format!("projects/{encoded}/merge_requests/{number}"),
            cancel,
        )?;
        let mut items = parse_gitlab_mrs(
            &Value::Array(vec![mr.clone()]),
            QueueBucket::RepoOpen,
            Some(&normalized),
        );
        let summary = items
            .pop()
            .ok_or("GitLab merge request response was incomplete")?;
        let body_excerpt = mr
            .get("description")
            .and_then(Value::as_str)
            .map_or_else(String::new, |b| truncate_excerpt(b, BRIEFING_EXCERPT_CHARS));
        Ok(RemotePrBriefing {
            summary,
            body_excerpt,
            checks_summary: String::new(),
            files: Vec::new(),
        })
    } else {
        Err(format!("Briefing is not supported for {provider}").into())
    }
}

pub fn summarize_local_repo(
    git: Option<&LocalGit>,
    path: &Path,
    cancel: Cancellation,
) -> LocalRepoSummary {
    let Some(git) = git else {
        return LocalRepoSummary {
            path: path.to_path_buf(),
            branch: String::new(),
            dirty_count: 0,
            staged_count: 0,
            ahead_count: 0,
            changed_files: Vec::new(),
            error: Some("Git was not found".into()),
        };
    };
    match git.status_porcelain(path, cancel) {
        Ok(bytes) => {
            let (branch, dirty_count, staged_count, ahead_count, changed_files) =
                parse_porcelain_v2(&bytes);
            LocalRepoSummary {
                path: path.to_path_buf(),
                branch,
                dirty_count,
                staged_count,
                ahead_count,
                changed_files,
                error: None,
            }
        }
        Err(e) => LocalRepoSummary {
            path: path.to_path_buf(),
            branch: String::new(),
            dirty_count: 0,
            staged_count: 0,
            ahead_count: 0,
            changed_files: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

fn is_git_sha(s: &str) -> bool {
    (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn check_upstream_freshness(
    gh: Option<&GithubReader>,
    sessions: &[RecentSession],
    cancel: Cancellation,
) -> Vec<UpstreamFreshness> {
    let Some(gh) = gh else {
        return Vec::new();
    };
    thread::scope(|scope| {
        let reads: Vec<_> = sessions
            .iter()
            .filter(|s| {
                s.provider.as_ref().is_some_and(ProviderId::is_github)
                    && s.repo_slug.is_some()
                    && s.pr_number.is_some_and(|n| n > 0)
                    && s.head_oid.is_some()
            })
            .take(MAX_FRESHNESS_CHECKS)
            .take_while(|_| !cancel.cancelled())
            .map(|session| {
                let cancel = &cancel;
                scope.spawn(move || check_session_freshness(gh, session, cancel))
            })
            .collect();
        reads
            .into_iter()
            .filter_map(|read| read.join().unwrap())
            .collect()
    })
}

fn check_session_freshness(
    gh: &GithubReader,
    session: &RecentSession,
    cancel: &Cancellation,
) -> Option<UpstreamFreshness> {
    let slug = SavedRepo::normalize_slug(session.repo_slug.as_deref()?)?;
    let num = session.pr_number?;
    let old_oid = session.head_oid.as_deref()?;
    if cancel.cancelled() {
        return None;
    }
    let pr = gh
        .get_json(
            "github.com",
            &format!("repos/{slug}/pulls/{num}"),
            cancel.clone(),
        )
        .ok()?;
    let remote_head = pr.pointer("/head/sha")?.as_str()?;
    let newer = !remote_head.eq_ignore_ascii_case(old_oid);
    let ahead_commits = if !newer {
        Some(0)
    } else if is_git_sha(old_oid) && is_git_sha(remote_head) && !cancel.cancelled() {
        gh.get_json(
            "github.com",
            &format!("repos/{slug}/compare/{old_oid}...{remote_head}"),
            cancel.clone(),
        )
        .ok()
        .and_then(|v| v.get("ahead_by").and_then(Value::as_u64))
    } else {
        None
    };
    Some(UpstreamFreshness {
        snapshot_id: session.id.clone(),
        remote_head_oid: remote_head.to_string(),
        newer_available: newer,
        ahead_commits,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::fake_cli;

    fn fake_readers(script: &str, tools: &[&str]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            r#"#!/bin/sh
set -eu
cd "$(dirname "$0")"
barrier() {{
    touch "started-$1"
    for attempt in $(seq 1 250); do
        set -- started-*
        [ "$#" -lt "$expected" ] || return 0
        sleep 0.02
    done
    echo "expected $expected overlapping requests, saw $#" >&2
    exit 1
}}
http() {{
    printf 'HTTP/2 %s\r\n\r\n%s' "$1" "$2"
}}
for endpoint do :; done
{script}
"#
        );
        for tool in tools {
            fake_cli::write_executable(&dir.path().join(tool), &script);
        }
        dir
    }

    #[test]
    fn refresh_overlaps_all_queries_and_keeps_partial_results() {
        let dir = fake_readers(
            r#"
expected="$(cat expected)"
status=200
case "$endpoint" in
    *review-requested*) id=review; status=403; body='{}' ;;
    *author:*) id=author; body='{"items":[{"number":2,"title":"PR","repository_url":"https://api.github.com/repos/o/r"}]}' ;;
    *mentions:*) id=mentions; body='{"items":[]}' ;;
    user/starred*) id=starred; body='[{"full_name":"o/r"}]' ;;
    *reviews_for_me*) id=gl-review; body='[{"iid":3,"title":"MR","web_url":"https://gitlab.com/o/r/-/merge_requests/3"}]' ;;
    *created_by_me*) id=gl-mine; status=500; body='{}' ;;
    *) exit 2 ;;
esac
barrier "$id"
[ ! -f "fail-$id" ] || status=503
http "$status" "$body"
"#,
            &["gh", "glab"],
        );
        let gh = GithubReader::new(dir.path().join("gh"));
        let glab = GitlabReader::new(dir.path().join("glab"));
        let refresh = |include_gitlab| {
            refresh_github_and_gitlab(
                Some(&gh),
                Some(&glab),
                include_gitlab,
                Cancellation::default(),
            )
        };
        let mark = |name: &str, value: &str| std::fs::write(dir.path().join(name), value).unwrap();
        mark("expected", "6");
        let (inbox, stars) = refresh(true).unwrap();
        assert_eq!(
            inbox
                .iter()
                .map(|item| item.address.as_str())
                .collect::<Vec<_>>(),
            ["o/r#2", "o/r!3"],
        );
        assert_eq!(stars.len(), 1);

        mark("fail-starred", "");
        let (inbox, stars) = refresh(true).unwrap();
        assert_eq!(inbox.len(), 2);
        assert!(stars.is_empty());

        for id in ["author", "mentions"] {
            mark(&format!("fail-{id}"), "");
        }
        let (inbox, _) = refresh(true).unwrap();
        assert_eq!(inbox[0].provider, ProviderId::GITLAB);

        mark("fail-gl-review", "");
        assert!(refresh(true).unwrap_err().to_string().contains("HTTP 403"));

        for id in ["gl-review", "gl-mine"] {
            std::fs::remove_file(dir.path().join(format!("started-{id}"))).unwrap();
        }
        std::fs::remove_file(dir.path().join("fail-starred")).unwrap();
        mark("expected", "4");
        let (inbox, stars) = refresh(false).unwrap();
        assert!(inbox.is_empty());
        assert_eq!(stars.len(), 1);
        assert!(!dir.path().join("started-gl-review").exists());
        assert!(!dir.path().join("started-gl-mine").exists());
    }

    #[test]
    fn health_overlaps_tools_and_preserves_order() {
        let dir = fake_readers(
            r#"
expected=3
barrier "${0##*/}"
case "$endpoint" in
    github.com) echo 'Logged in as octocat' ;;
    gitlab.com) echo 'Logged in as gluser' ;;
    --version) echo 'git version 2.50.0' ;;
    *) exit 2 ;;
esac
"#,
            &["gh", "glab", "git"],
        );
        let health = check_health(
            Some(&dir.path().join("gh")),
            Some(&dir.path().join("glab")),
            Some(&LocalGit::new(dir.path().join("git"))),
            Cancellation::default(),
        );
        assert_eq!(
            health
                .iter()
                .map(|item| item.tool.as_str())
                .collect::<Vec<_>>(),
            ["gh", "glab", "git"],
        );
        assert!(
            health.iter().all(|item| item.status == ToolStatus::Ready),
            "{health:?}"
        );
    }

    #[test]
    fn briefing_overlaps_metadata_and_optional_files() {
        let dir = fake_readers(
            r#"
expected=2
case "$endpoint" in
    repos/o/r/pulls/1)
        barrier metadata
        http 200 '{"number":1,"title":"Briefing"}'
        ;;
    repos/o/r/pulls/1/files?per_page=30)
        barrier files
        if [ -f fail-files ]; then http 500 '{}'
        else http 200 '[{"filename":"file.rs"}]'; fi
        ;;
    *) exit 2 ;;
esac
"#,
            &["gh"],
        );
        let gh = GithubReader::new(dir.path().join("gh"));
        let briefing = || {
            fetch_pr_briefing(
                Some(&gh),
                None,
                &ProviderId::GITHUB,
                "o/r",
                1,
                Cancellation::default(),
            )
            .unwrap()
        };
        let loaded = briefing();
        assert_eq!(loaded.summary.title, "Briefing");
        assert_eq!(loaded.files[0].path, "file.rs");
        std::fs::write(dir.path().join("fail-files"), "").unwrap();
        assert!(briefing().files.is_empty());
    }

    #[test]
    fn freshness_overlaps_capped_sessions_in_input_order_and_honors_cancel() {
        let dir = fake_readers(
            r#"
expected=5
case "$endpoint" in
    repos/o/r/pulls/*)
        barrier "${endpoint##*/}"
        http 200 '{"head":{"sha":"bbbbbbb"}}'
        ;;
    repos/o/r/compare/aaaaaaa...bbbbbbb) http 200 '{"ahead_by":2}' ;;
    *) exit 2 ;;
esac
"#,
            &["gh"],
        );
        let gh = GithubReader::new(dir.path().join("gh"));
        let sessions: Vec<_> = (1..=MAX_FRESHNESS_CHECKS + 1)
            .map(|number| RecentSession {
                id: diffz_core::domain::SnapshotId(number.to_string()),
                title: "PR".into(),
                updated_at: 0,
                draft_count: 0,
                reviewed_files: 0,
                total_files: 0,
                provider: Some(ProviderId::GITHUB),
                repo_slug: Some("o/r".into()),
                pr_number: Some(number as u64),
                head_oid: Some("aaaaaaa".into()),
                local_path: None,
            })
            .collect();
        let cancel = Cancellation::default();
        cancel.cancel();
        assert!(check_upstream_freshness(Some(&gh), &sessions, cancel).is_empty());
        assert!(!dir.path().join("started-1").exists());

        let found = check_upstream_freshness(Some(&gh), &sessions, Cancellation::default());
        assert_eq!(found.len(), MAX_FRESHNESS_CHECKS);
        for (freshness, session) in found.iter().zip(&sessions) {
            assert_eq!(freshness.snapshot_id, session.id);
            assert!(freshness.newer_available);
            assert_eq!(freshness.ahead_commits, Some(2));
        }
        assert!(
            !dir.path()
                .join(format!("started-{}", MAX_FRESHNESS_CHECKS + 1))
                .exists()
        );
    }
}
