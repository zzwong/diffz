use diffz_adapters::github::{PrAddress, decode_http, encode_path};
#[cfg(unix)]
#[path = "support/fake_cli.rs"]
mod fake_cli;
#[test]
fn strict_url() {
    let a = PrAddress::parse("https://github.com/o/r/pull/123/files").unwrap();
    assert_eq!(a.number, 123);
    assert_eq!(a.host, "github.com");
    for bad in [
        "https://github.com/o/r/pull/12evil",
        "http://github.com/o/r/pull/1",
        "https://user:pass@github.com/o/r/pull/1",
        "https://github.com/o/r/pull/0",
        "https://github.com/o/r/pull/1/../../other",
        "https://github.com/o/r/pull/1?host=evil",
    ] {
        assert!(PrAddress::parse(bad).is_err(), "{bad}");
    }
}
#[test]
fn explicit_slug_only() {
    assert!(PrAddress::parse("o/r#42").is_ok());
    assert!(PrAddress::parse("42").is_err());
}
#[test]
fn http_is_parsed_not_grepped() {
    let x = decode_http(b"HTTP/2.0 200 OK\r\nContent-Type: text/plain\r\n\r\nbody contains 404")
        .unwrap();
    assert_eq!(x.status, 200);
    assert_eq!(x.body, b"body contains 404");
}
#[test]
fn reject_non_http() {
    assert!(decode_http(b"arbitrary error").is_err());
}
#[test]
fn path_encoder() {
    assert_eq!(
        encode_path("dir with space/naïve+file#1.rs"),
        "dir%20with%20space/na%C3%AFve%2Bfile%231.rs"
    );
}

#[test]
fn check_metadata_distinguishes_running_and_completed() {
    let running = diffz_adapters::github::check_row(
        &serde_json::json!({"id":1,"name":"Build","status":"in_progress","conclusion":null}),
        "Workflow",
    )
    .unwrap();
    assert_eq!(running.status, "in_progress");
    assert!(running.conclusion.is_none());
    let failed = diffz_adapters::github::check_row(
        &serde_json::json!({"id":2,"context":"Tests","state":"failure"}),
        "Status",
    )
    .unwrap();
    assert_eq!(failed.conclusion.as_deref(), Some("failure"));
}

#[test]
#[cfg(unix)]
fn failed_gh_run_reports_its_redacted_stderr() {
    let temp = tempfile::tempdir().unwrap();
    let gh = temp.path().join("gh");
    fake_cli::write_executable(
        &gh,
        "#!/bin/sh\nprintf 'mise ERROR no tasks defined in ~\\ntoken ghp_abcdefghijklmnopqrstuvwxyz0123\\n' >&2\nexit 1\n",
    );
    let err = diffz_adapters::github::GithubReader::new(gh)
        .account("github.com", diffz_core::provider::Cancellation::default())
        .unwrap_err()
        .to_string();
    assert_eq!(
        err,
        "gh exited before a full HTTP response arrived (exit 1). gh reported: mise ERROR no tasks defined in ~ token [redacted]. Verify that gh auth status covers this host."
    );
}

#[test]
#[cfg(unix)]
fn a_truncated_cli_diagnostic_ends_with_only_an_ellipsis() {
    let temp = tempfile::tempdir().unwrap();
    let gh = temp.path().join("gh");
    fake_cli::write_executable(&gh, "#!/bin/sh\nprintf '%0400d' 0 >&2\nexit 1\n");
    let err = diffz_adapters::github::GithubReader::new(gh)
        .account("github.com", diffz_core::provider::Cancellation::default())
        .unwrap_err()
        .to_string();
    assert!(
        err.ends_with("… Verify that gh auth status covers this host."),
        "{err}"
    );
}

#[cfg(unix)]
fn review_reader(dir: &std::path::Path) -> diffz_adapters::github::GithubReader {
    let gh = dir.join("gh");
    fake_cli::write_executable(
        &gh,
        r#"#!/bin/sh
set -eu
cd "$(dirname "$0")"
for endpoint do :; done
if [ "$endpoint" = "-" ]; then endpoint=graphql; fi
if [ -f trace ]; then printf '%s\n' "$endpoint" >>trace; fi
if [ -f limited ]; then
    printf 'HTTP/2 429\r\nRetry-After: 300\r\n\r\n{}'
    exit 1
fi
case "$*" in
    *application/vnd.github.diff*)
        if [ -f pinned ] && [ "${endpoint#*/commits/}" != "$endpoint" ]; then
            if [ ! -s pinned ]; then printf 'HTTP/2 406\r\n\r\n{}'; exit 1; fi
            printf 'HTTP/2 200\r\n\r\n'; cat pinned; exit
        fi
        if [ ! -s diff ]; then printf 'HTTP/2 406\r\n\r\n{}'; exit 1; fi
        printf 'HTTP/2 200\r\n\r\n'; cat diff; exit ;;
esac
printf 'HTTP/2 200\r\n\r\n'
case "$endpoint" in
    graphql)
        query=$(cat)
        case "$query" in
            *DiffzSnapshot*'"files":true'*)
                case "$query" in
                    *'"details":false'*) exit 1 ;;
                    *'"parents":true'*) echo full >>parent-reads; cat combined ;;
                    *) echo listing >>parent-reads; cat with-files ;;
                esac ;;
            *DiffzSnapshot*'"details":true'*) cat closing ;;
            *DiffzSnapshot*'"details":false'*) cat opening ;;
            *) exit 1 ;;
        esac
        exit ;;
    */pulls/1)
        if [ -s metadata ]; then
            cat metadata
            if [ -s changed ]; then mv changed metadata; fi
            exit
        fi ;;
    */pulls/1/reviews\?*) if [ -s reviews ]; then cat reviews; exit; fi ;;
    */issues/1/comments\?*) if [ -s issues ]; then cat issues; exit; fi ;;
    */files\?*) if [ -s files ]; then cat files; exit; fi ;;
    */check-runs\?*)
        i=0
        while [ -f hold-checks ] && [ "$i" -lt 500 ]; do
            sleep .01
            i=$((i+1))
        done
        if [ -s checks ]; then cat checks; exit; fi ;;
    */actions/runs\?*) echo '{"workflow_runs":[]}'; exit ;;
    */status\?*) echo '{"statuses":[]}'; exit ;;
esac
case "$endpoint" in
    user) echo '{"login":"demo"}' ;;
    */pulls/1) echo '{"title":"Demo","changed_files":1,"state":"open","base":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","repo":{"name":"r","id":1,"owner":{"login":"o"}}},"head":{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}' ;;
    */compare/*) echo '{"merge_base_commit":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}' ;;
    */files\?*) printf '%s' '[{"filename":"f","status":"modified","changes":1,"additions":0,"deletions":1,"sha":"e69de29bb2d1d6434b8b29ae775ad8c2e48c5391","patch":"@@ -1 +0,0 @@\n-value"}]' ;;
    */pulls/1/comments\?*) cat comments ;;
    *) echo '[]' ;;
esac
"#,
    );
    diffz_adapters::github::GithubReader::new(gh)
}

#[cfg(unix)]
#[test]
fn rest_fallback_skips_only_confirmed_empty_comment_lists() {
    use diffz_core::provider::Cancellation;
    use std::fs::{read_to_string, write};
    let address = PrAddress::parse("https://git.example.org/o/r/pull/1").unwrap();
    let meta = |count| {
        serde_json::json!({
            "title":"Test", "changed_files":1, "state":"open", "comments":count,
            "review_comments":count, "head":{"sha":"b".repeat(40)},
            "base":{"sha":"a".repeat(40),"repo":{"name":"r","id":1,"owner":{"login":"o"}}}
        })
        .to_string()
    };
    for mode in ["empty", "missing", "new", "pending"] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let reader = review_reader(dir);
        write(dir.join("trace"), "").unwrap();
        write(dir.join("comments"), "[]").unwrap();
        if mode != "missing" {
            write(dir.join("metadata"), meta(0)).unwrap();
        }
        if mode == "pending" {
            write(
                dir.join("reviews"),
                r#"[{"state":"PENDING","user":{"login":"demo"}}]"#,
            )
            .unwrap();
        }
        if mode == "new" {
            write(dir.join("changed"), meta(1)).unwrap();
            write(
                dir.join("issues"),
                r#"[{"id":1,"body":"hello","user":{"login":"reviewer"}}]"#,
            )
            .unwrap();
        }
        let snapshot = reader.snapshot(&address, Cancellation::default()).unwrap();
        let trace = read_to_string(dir.join("trace")).unwrap();
        let count = |path: &str| trace.lines().filter(|l| l.starts_with(path)).count();
        assert_eq!(
            count("repos/o/r/pulls/1/comments?"),
            usize::from(mode != "empty")
        );
        assert_eq!(
            count("repos/o/r/issues/1/comments?"),
            usize::from(matches!(mode, "missing" | "new"))
        );
        assert_eq!(count("user"), if mode == "new" { 3 } else { 2 });
        assert_eq!(snapshot.remote.unwrap().pending_review, mode == "pending");
        assert_eq!(
            snapshot.overview.conversation.len(),
            usize::from(mode == "new")
        );
        if mode == "empty" {
            assert_eq!(trace.lines().count(), 11);
        }
    }
}

#[cfg(unix)]
#[test]
fn snapshot_batches_only_confirmed_empty_reviews_and_checks_both_identities() {
    use diffz_core::provider::Cancellation;
    use serde_json::json;
    use std::fs::{read_to_string, write};
    let address = PrAddress::parse("o/r#1").unwrap();
    let response = json!({"data":{
        "viewer":{"login":"demo"},
        "repository":{"name":"r","databaseId":1,"owner":{"login":"o"},"pullRequest":{
            "number":1,"baseRefOid":"a".repeat(40),"headRefOid":"b".repeat(40),
            "comments":{"totalCount":0},"reviewThreads":{"totalCount":0},
            "reviews":{"totalCount":0},"pending":{"totalCount":0},
            "title":"Demo","body":"Description","author":{"login":"author"},
            "state":"MERGED","isDraft":false,"merged":true,"changedFiles":1
        }}
    }});
    for mode in [
        "empty",
        "direct",
        "diverged",
        "wrong-head",
        "pending",
        "new",
        "account",
        "partial",
        "missing",
        "head",
        "denied",
        "closing-error",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let reader = review_reader(dir);
        write(dir.join("trace"), "").unwrap();
        write(dir.join("comments"), "[]").unwrap();
        let empty = matches!(mode, "empty" | "direct" | "diverged" | "wrong-head");
        let mut first = response.clone();
        if matches!(mode, "direct" | "diverged" | "wrong-head") {
            let head = if mode == "wrong-head" { "c" } else { "b" };
            let parent = if mode == "diverged" { "d" } else { "a" };
            first["data"]["repository"]["pullRequest"]["commits"] = json!({
                "nodes":[{"commit":{"oid":head.repeat(40),"parents":{"nodes":[{"oid":parent.repeat(40)}]}}}]
            });
        }
        let mut last = response.clone();
        let pr = &mut last["data"]["repository"]["pullRequest"];
        match mode {
            "pending" => {
                first["data"]["repository"]["pullRequest"]["pending"]["totalCount"] = json!(1);
                pr["pending"]["totalCount"] = json!(1);
            }
            "new" => pr["reviews"]["totalCount"] = json!(1),
            "head" => pr["headRefOid"] = json!("c".repeat(40)),
            "account" => last["data"]["viewer"]["login"] = json!("other"),
            "partial" => first["errors"] = json!([{"message":"partial"}]),
            "missing" => first["data"]["repository"]["pullRequest"]["reviews"] = json!(null),
            "denied" => first = json!({"errors":[{"message":"unavailable"}]}),
            "closing-error" => last = json!({"errors":[{"message":"unavailable"}]}),
            _ => {}
        }
        if !empty {
            write(
                dir.join("reviews"),
                r#"[{"state":"PENDING","user":{"login":"demo"}}]"#,
            )
            .unwrap();
        }
        write(dir.join("opening"), first.to_string()).unwrap();
        write(dir.join("closing"), last.to_string()).unwrap();
        let result = reader.snapshot(&address, Cancellation::default());
        let trace = read_to_string(dir.join("trace")).unwrap();
        let calls = |s: &str| trace.lines().filter(|l| l.starts_with(s)).count();
        assert_eq!(
            calls("graphql"),
            if matches!(mode, "partial" | "missing" | "denied") {
                1
            } else {
                2
            },
            "{mode}: {trace}"
        );
        if mode == "account" {
            assert!(result.unwrap_err().to_string().contains("account changed"));
            continue;
        }
        let snapshot = result.unwrap();
        let remote = snapshot.remote.unwrap();
        assert_eq!(remote.account, "demo");
        assert_eq!(remote.pending_review, !empty, "{mode}: {trace}");
        assert_eq!(calls("repos/o/r/pulls/1/reviews?"), usize::from(!empty));
        assert_eq!(calls("repos/o/r/pulls/1/comments?"), usize::from(!empty));
        if empty {
            assert_eq!(
                calls("repos/o/r/compare/"),
                usize::from(mode != "direct"),
                "{mode}: {trace}"
            );
            assert_eq!(remote.comparison_base, "a".repeat(40));
            assert_eq!(
                trace.lines().count(),
                if mode == "direct" { 7 } else { 8 },
                "{trace}"
            );
            assert_eq!(calls("user"), 0);
            assert!(remote.merged && !remote.open);
            assert_eq!(snapshot.overview.author.as_deref(), Some("author"));
            assert_eq!(
                snapshot.overview.description.as_deref(),
                Some("Description")
            );
        }
    }
}

#[cfg(unix)]
const TEXT_PATCH: &str =
    "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n same\n-old\n+new\n";

#[cfg(unix)]
fn pinned_response() -> serde_json::Value {
    use serde_json::json;
    let head = "b".repeat(40);
    json!({"data":{
        "viewer":{"login":"demo"},
        "repository":{"name":"r","databaseId":1,"owner":{"login":"o"},"pullRequest":{
            "number":1,"baseRefOid":"a".repeat(40),"headRefOid":head,
            "comments":{"totalCount":0},"reviewThreads":{"totalCount":0},
            "reviews":{"totalCount":0},"pending":{"totalCount":0},
            "commits":{"totalCount":1,"nodes":[{"commit":{"oid":head,
                "parents":{"totalCount":1,"nodes":[{"oid":"a".repeat(40)}]}}}]},
            "title":"Demo","body":"Description","author":{"login":"author"},
            "state":"OPEN","isDraft":false,"merged":false,"changedFiles":1,
            "files":{"totalCount":1,"pageInfo":{"hasNextPage":false},"nodes":[
                {"path":"f","changeType":"MODIFIED","additions":1,"deletions":1}]}
        }}
    }})
}

#[cfg(unix)]
#[test]
fn pinned_patch_needs_an_exact_pr_listing_and_an_unchanged_capture() {
    use diffz_core::provider::Cancellation;
    use serde_json::json;
    use std::fs::{read_to_string, write};
    let address = PrAddress::parse("o/r#1").unwrap();
    let head = "b".repeat(40);
    let response = pinned_response();
    let patch = TEXT_PATCH;
    for mode in [
        "exact", "merge", "multiple", "large", "partial", "path", "kind", "lines", "missing",
        "binary", "failed", "account", "pushed", "review", "repo",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let reader = review_reader(dir);
        write(dir.join("trace"), "").unwrap();
        write(dir.join("comments"), "[]").unwrap();
        write(dir.join("reviews"), "[]").unwrap();
        write(dir.join("diff"), patch).unwrap();
        write(dir.join("pinned"), patch.replace("+new", "+candidate")).unwrap();
        let mut opening = response.clone();
        let first = &mut opening["data"]["repository"]["pullRequest"];
        let mut last = response.clone();
        let pr = &mut last["data"]["repository"]["pullRequest"];
        match mode {
            "merge" => first["commits"]["nodes"][0]["commit"]["parents"]["totalCount"] = json!(2),
            "multiple" => first["commits"]["totalCount"] = json!(2),
            "large" => first["changedFiles"] = json!(101),
            "partial" => pr["files"]["pageInfo"]["hasNextPage"] = json!(true),
            "path" => pr["files"]["nodes"][0]["path"] = json!("other"),
            "kind" => pr["files"]["nodes"][0]["changeType"] = json!("RENAMED"),
            "lines" => pr["files"]["nodes"][0]["deletions"] = json!(2),
            "missing" => pr["files"] = json!(null),
            "failed" => write(dir.join("pinned"), "").unwrap(),
            "binary" => write(
                dir.join("pinned"),
                "diff --git a/f b/f\nBinary files a/f and b/f differ\n",
            )
            .unwrap(),
            "account" => last["data"]["viewer"]["login"] = json!("other"),
            "pushed" => pr["headRefOid"] = json!("c".repeat(40)),
            "repo" => last["data"]["repository"]["databaseId"] = json!(2),
            "review" => pr["pending"]["totalCount"] = json!(1),
            _ => {}
        }
        write(dir.join("opening"), opening.to_string()).unwrap();
        write(dir.join("closing"), response.to_string()).unwrap();
        write(dir.join("with-files"), last.to_string()).unwrap();
        let result = reader.snapshot(&address, Cancellation::default());
        let trace = read_to_string(dir.join("trace")).unwrap();
        let pinned = trace
            .lines()
            .any(|l| l == format!("repos/o/r/commits/{head}"));
        assert_eq!(
            pinned,
            !matches!(mode, "merge" | "multiple" | "large"),
            "{mode}: {trace}"
        );
        if mode == "account" {
            assert!(result.unwrap_err().to_string().contains("account changed"));
            continue;
        }
        let snapshot = result.unwrap();
        assert_eq!(
            snapshot.patch.files[0].hunks[0].rows[2].text.as_ref(),
            if mode == "exact" { "candidate" } else { "new" },
            "{mode}: {trace}"
        );
        assert_eq!(
            trace.contains("/pulls/1/files?"),
            mode != "exact",
            "{mode}: {trace}"
        );
        assert_eq!(trace.matches("/check-runs?").count(), 1, "{mode}: {trace}");
        if mode == "exact" {
            assert_eq!(trace.lines().count(), 6, "{trace}");
            assert_eq!(trace.lines().filter(|l| *l == "graphql").count(), 2);
            assert!(!trace.contains("/pulls/"));
        }
    }
}

#[cfg(unix)]
#[test]
fn reopening_a_pinned_pr_reuses_only_the_patch_after_a_live_proof() {
    use diffz_adapters::{github::GithubProvider, provider::ReviewProvider, store::Store};
    use diffz_core::{provider::Cancellation, review_details::CheckCollection};
    use serde_json::json;
    use std::{
        fs::{read_to_string, write},
        sync::Arc,
    };

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let store = Arc::new(Store::open(dir).unwrap());
    let provider =
        GithubProvider::new(Some(Arc::new(review_reader(dir)))).with_store(store.clone());
    let open = || provider.open("o/r#1", Cancellation::default()).unwrap();
    let checks = |name| {
        write(
            dir.join("checks"),
            json!({"check_runs":[
                {"id":1,"name":name,"status":"queued"}
            ]})
            .to_string(),
        )
        .unwrap();
    };
    for file in ["opening", "with-files"] {
        write(dir.join(file), pinned_response().to_string()).unwrap();
    }
    write(dir.join("pinned"), TEXT_PATCH).unwrap();
    checks("Old");
    let saved = open();
    assert_eq!(
        saved.overview.github_single_parent.as_ref(),
        Some(&saved.id)
    );
    assert_eq!(saved.overview.checks[0].name, "Old");
    store.put_snapshot(&saved).unwrap();

    // A fresh diff is deliberately distinguishable even with identical line counts.
    for file in ["pinned", "diff"] {
        write(dir.join(file), TEXT_PATCH.replace("+new", "+fresh")).unwrap();
    }
    checks("Live");
    write(dir.join("comments"), "[]").unwrap();
    write(
        dir.join("reviews"),
        r#"[{"state":"PENDING","user":{"login":"demo"}}]"#,
    )
    .unwrap();
    write(
        dir.join("issues"),
        r#"[{"id":2,"user":{"login":"demo"},"body":"Reply"}]"#,
    )
    .unwrap();
    for mode in [
        "hit", "repo", "viewer", "head", "partial", "parent", "pending", "reply",
    ] {
        let mut response = pinned_response();
        let pr = &mut response["data"]["repository"]["pullRequest"];
        pr["title"] = json!("Updated");
        pr["body"] = json!("Current description");
        pr["isDraft"] = json!(true);
        match mode {
            "repo" => response["data"]["repository"]["databaseId"] = json!(2),
            "viewer" => response["data"]["viewer"]["login"] = json!("other"),
            "head" => {
                pr["headRefOid"] = json!("c".repeat(40));
                pr["commits"]["nodes"][0]["commit"]["oid"] = json!("c".repeat(40));
            }
            "partial" => pr["files"]["pageInfo"]["hasNextPage"] = json!(true),
            "parent" => pr["commits"]["nodes"][0]["commit"]["parents"]["totalCount"] = json!(2),
            "pending" => pr["pending"]["totalCount"] = json!(1),
            "reply" => pr["comments"]["totalCount"] = json!(1),
            _ => {}
        }
        // A shortened query returns no commit information. An unexpected
        // contradictory parent response must still revoke the fast path.
        if mode != "parent" {
            response["data"]["repository"]["pullRequest"]
                .as_object_mut()
                .unwrap()
                .remove("commits");
        }
        write(dir.join("parent-reads"), "").unwrap();
        write(dir.join("with-files"), response.to_string()).unwrap();
        write(dir.join("combined"), response.to_string()).unwrap();
        if mode != "hit" {
            for file in ["opening", "closing", "with-files"] {
                write(dir.join(file), response.to_string()).unwrap();
            }
        }
        write(dir.join("trace"), "").unwrap();
        let current = open();
        assert!(
            read_to_string(dir.join("parent-reads"))
                .unwrap()
                .starts_with("listing\n")
        );
        let trace = read_to_string(dir.join("trace")).unwrap();
        let target = current.remote.as_ref().unwrap();
        assert!(current.verify_identity());
        assert_eq!(
            target.repository.id,
            response["data"]["repository"]["databaseId"]
        );
        assert_eq!(target.account, response["data"]["viewer"]["login"]);
        let head = &target.head;
        assert_eq!(
            target.head,
            response["data"]["repository"]["pullRequest"]["headRefOid"]
        );
        assert!(trace.contains(&format!("/commits/{head}/check-runs?")));
        assert_eq!(target.pending_review, mode == "pending", "{mode}: {trace}");
        assert_eq!(
            current.overview.conversation.len(),
            usize::from(mode == "reply")
        );
        if mode != "hit" {
            assert_eq!(
                current.patch.files[0].hunks[0].rows[2].text.as_ref(),
                "fresh",
                "{mode}: {trace}"
            );
            continue;
        }
        assert_eq!(
            current.overview.github_single_parent.as_ref(),
            Some(&saved.id)
        );
        assert_eq!(current.id, saved.id);
        assert_eq!(current.patch, saved.patch);
        assert!(target.draft);
        assert_eq!(current.title, "Updated · o/r #1");
        assert_eq!(
            current.overview.description.as_deref(),
            Some("Current description")
        );
        assert_eq!(
            current.overview.check_collection,
            Some(CheckCollection::Complete)
        );
        assert_eq!(current.overview.checks.len(), 1);
        assert_eq!(current.overview.checks[0].name, "Live");
        assert_eq!(trace.lines().count(), 4, "{trace}");
        assert!(trace.lines().any(|l| l == "graphql"));
        assert!(trace.contains(&format!("/commits/{head}/status?")));
        assert!(trace.contains(&format!("/actions/runs?head_sha={head}")));
    }
}

#[cfg(unix)]
#[test]
fn unknown_or_mismatched_parent_proof_needs_the_full_query() {
    use diffz_adapters::{github::GithubProvider, provider::ReviewProvider, store::Store};
    use std::{
        fs::{read_to_string, write},
        sync::Arc,
    };
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let store = Arc::new(Store::open(dir).unwrap());
    let provider =
        GithubProvider::new(Some(Arc::new(review_reader(dir)))).with_store(store.clone());
    for file in ["opening", "with-files", "combined"] {
        write(dir.join(file), pinned_response().to_string()).unwrap();
    }
    write(dir.join("pinned"), TEXT_PATCH).unwrap();
    let open = || provider.open("o/r#1", Default::default()).unwrap();
    let mut saved = open();
    let mut wrong = saved.id.clone();
    wrong.0.push('0');
    for proof in [None, Some(wrong)] {
        saved.overview.github_single_parent = proof;
        store.put_snapshot(&saved).unwrap();
        write(dir.join("parent-reads"), "").unwrap();
        let current = open();
        assert_eq!(read_to_string(dir.join("parent-reads")).unwrap(), "full\n");
        assert_eq!(
            current.overview.github_single_parent.as_ref(),
            Some(&saved.id)
        );
    }
}

#[cfg(unix)]
#[test]
fn github_com_never_uses_an_enterprise_head_for_the_same_slug_and_number() {
    use diffz_adapters::{github::GithubProvider, provider::ReviewProvider, store::Store};
    use diffz_core::provider::Cancellation;
    use std::{
        fs::{read_to_string, write},
        sync::Arc,
    };

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let store = Arc::new(Store::open(dir).unwrap());
    let provider =
        GithubProvider::new(Some(Arc::new(review_reader(dir)))).with_store(store.clone());
    write(dir.join("diff"), TEXT_PATCH).unwrap();
    write(dir.join("comments"), "[]").unwrap();
    let enterprise = provider
        .open(
            "https://git.example.org/o/r/pull/1",
            Cancellation::default(),
        )
        .unwrap();
    store.put_snapshot(&enterprise).unwrap();
    let private_head = enterprise.remote.unwrap().head;
    let public_head = "c".repeat(40);
    let response = pinned_response()
        .to_string()
        .replace(&private_head, &public_head);
    for file in ["combined", "opening", "with-files"] {
        write(dir.join(file), &response).unwrap();
    }
    write(dir.join("pinned"), TEXT_PATCH).unwrap();
    write(dir.join("trace"), "").unwrap();
    let current = provider.open("o/r#1", Cancellation::default()).unwrap();
    assert_eq!(current.remote.unwrap().head, public_head);
    let trace = read_to_string(dir.join("trace")).unwrap();
    assert!(!trace.contains(&private_head), "{trace}");
}

#[cfg(unix)]
#[test]
fn rate_limited_reader_clones_do_not_launch_more_commands() {
    use diffz_core::provider::Cancellation;
    let temp = tempfile::tempdir().unwrap();
    let reader = review_reader(temp.path());
    let copy = reader.clone();
    for name in ["trace", "limited"] {
        std::fs::write(temp.path().join(name), "").unwrap();
    }
    for r in [&reader, &copy] {
        let err = r
            .account("github.com", Cancellation::default())
            .unwrap_err();
        assert!(err.to_string().contains("rate limit"));
    }
    assert_eq!(
        std::fs::read_to_string(temp.path().join("trace")).unwrap(),
        "user\n"
    );
}

#[test]
#[cfg(unix)]
fn web_threads_follow_the_current_github_line_after_a_push_and_resume() {
    use diffz_adapters::store::Store;
    use diffz_core::{
        domain::Side,
        review_details::{ThreadIndex, ThreadLocation},
    };
    use serde_json::json;
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let reader = review_reader(dir);
    let addr = PrAddress::parse("o/r#1").unwrap();
    let store = Store::open(dir).unwrap();
    let before = "@@ -1,2 +1,2 @@\n context\n-old\n+price";
    let after = "@@ -1,2 +1,3 @@\n context\n-old\n+audit\n+price";
    for (head, hunk, line) in [("b", before, 2), ("c", after, 3)] {
        let head = head.repeat(40);
        fs::write(
            dir.join("metadata"),
            json!({"title":"Demo", "changed_files":1,"state":"open",
            "base":{"sha":"a".repeat(40),"repo":{"name":"r","id":1,"owner":{"login":"o"}}},
            "head":{"sha":head}})
            .to_string(),
        )
        .unwrap();
        fs::write(
            dir.join("diff"),
            format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n{hunk}\n"),
        )
        .unwrap();
        let files = json!([{"filename":"f","status":"modified","patch":hunk,
            "changes":line,"deletions":1,"additions":line-1}]);
        fs::write(dir.join("files"), files.to_string()).unwrap();
        let note = json!({"id":1,"user":{"login":"Bo"},"body":"Keep","path":"f","side":"RIGHT",
            "line":line,"commit_id":head,"original_commit_id":"b".repeat(40),"original_line":2,"diff_hunk":before});
        let mut notes = vec![note.clone()];
        for (id, key, value) in [
            (2, "commit_id", json!("d".repeat(40))),
            (3, "line", json!(null)),
            (4, "line", json!(99)),
            (5, "path", json!("elsewhere")),
            (6, "commit_id", json!(null)),
            (7, "side", json!(null)),
            (8, "start_line", json!(1)),
            (9, "start_side", json!("RIGHT")),
        ] {
            let mut invalid = note.clone();
            invalid["id"] = json!(id);
            invalid[key] = value;
            notes.push(invalid);
        }
        fs::write(dir.join("comments"), json!(notes).to_string()).unwrap();
        let snapshot = reader.snapshot(&addr, Default::default()).unwrap();
        store.put_snapshot(&snapshot).unwrap();
        for review in [&snapshot, &store.snapshot(&snapshot.id).unwrap()] {
            let index = ThreadIndex::new(review);
            let ThreadLocation::Line(point) = index.location(1) else {
                panic!("missing line {line}")
            };
            assert_eq!((point.side, point.line), (Side::Right, line));
            assert_eq!(&*review.validate_point(&point).unwrap().text, "price");
            assert_eq!(index.roots_at(review, &point), [1]);
            assert_eq!(index.markers(&point.file), [(Side::Right, line)].into());
            for id in 2..=9 {
                assert_eq!(index.location(id), ThreadLocation::Outdated);
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn stable_head_rejects_only_threads_on_conflicting_blobs_even_after_resume() {
    use diffz_adapters::store::Store;
    use diffz_core::{
        domain::{Side, SourcePoint},
        review_details::{ThreadIndex, ThreadLocation},
    };
    use serde_json::json;
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let reader = review_reader(dir);
    let addr = PrAddress::parse("o/r#1").unwrap();
    let head = "c".repeat(40);
    let write = |name: &str, data: serde_json::Value| {
        fs::write(dir.join(name), data.to_string()).unwrap();
    };
    write(
        "metadata",
        json!({"title":"Totals","changed_files":2,"state":"open",
            "base":{"sha":"a".repeat(40),"repo":{"name":"r","id":1,"owner":{"login":"o"}}},
            "head":{"sha":head}}),
    );
    let original = "@@ -1,4 +1,4 @@\n fn total() -> u32 {\n-    0\n+    price()";
    let stale = format!("{original}\n }}\n \n");
    let current = stale
        .replace("+1,4", "+1,5")
        .replace("+    price", "+    audit();\n+    price");
    let removed = "@@ -1 +0,0 @@\n-old\n";
    write(
        "comments",
        json!([
            {"id":1,"user":{"login":"River"},"body":"Tax?","path":"a.rs","side":"RIGHT",
             "line":3,"commit_id":head,"original_commit_id":"b".repeat(40),"original_line":2,"diff_hunk":original},
            {"id":2,"user":{"login":"Sam"},"body":"Keep","path":"gone","side":"LEFT",
             "line":1,"commit_id":head}
        ]),
    );
    let before = "70854dd92568e5c3705cce45ff4f1c93a4f35174";
    let after = "2a054b7b26a758cc0ffda605d983a8d5d9afefe8";
    let deleted = "3367afdbbf91e638efe983616377c60477cc6612";
    // The listing names the new blob for a modification and the old one for a deletion.
    for (oid, old, listed_old, place_new, place_old) in [
        (before, "3367AFD", Some(deleted), false, true),
        ("2A054B7", "1234567", Some(deleted), true, false),
        (after, "3367afd", None, true, true),
        (after, "3367afd", Some(""), true, true),
        ("", "", Some(deleted), true, true), // HTTP 406, no raw index
    ] {
        write(
            "files",
            json!([
                {"filename":"gone","status":"removed","sha":listed_old,"patch":removed,"changes":1,"deletions":1,"additions":0},
                {"filename":"a.rs","status":"modified","sha":after,"patch":current,"changes":3,"deletions":1,"additions":2}
            ]),
        );
        let hunk = if oid == before { &stale } else { &current };
        let diff = format!(
            "diff --git a/a.rs b/a.rs\nindex abcdef0..{oid} 100644\n--- a/a.rs\n+++ b/a.rs\n{hunk}\
             diff --git a/gone b/gone\ndeleted file mode 100644\nindex {old}..0000000\n--- a/gone\n+++ /dev/null\n{removed}"
        );
        fs::write(dir.join("diff"), if oid.is_empty() { "" } else { &diff }).unwrap();
        let snapshot = reader.snapshot(&addr, Default::default()).unwrap();
        Store::open(dir).unwrap().put_snapshot(&snapshot).unwrap();
        let saved = Store::open(dir).unwrap().snapshot(&snapshot.id).unwrap();
        for review in [&snapshot, &saved] {
            assert_eq!(review.remote.as_ref().unwrap().head, head);
            let index = ThreadIndex::new(review);
            let third = if oid == before { "}" } else { "    price()" };
            for (id, path, side, line, text, placed) in [
                (1, "a.rs", Side::Right, 3, third, place_new),
                (2, "gone", Side::Left, 1, "old", place_old),
            ] {
                let file = review
                    .patch
                    .files
                    .iter()
                    .find(|f| f.path().bytes() == path.as_bytes())
                    .unwrap();
                let point = SourcePoint {
                    snapshot: review.id.clone(),
                    file: file.id.clone(),
                    side,
                    line,
                    byte_column: 0,
                };
                assert_eq!(&*review.validate_point(&point).unwrap().text, text);
                if placed {
                    assert_eq!(index.location(id), ThreadLocation::Line(point.clone()));
                    assert_eq!(index.markers(&file.id), [(side, line)].into());
                    assert_eq!(index.roots_at(review, &point), [id]);
                } else {
                    assert_eq!(
                        index.location(id),
                        ThreadLocation::Outdated,
                        "{path}: {text}"
                    );
                    assert!(index.markers(&file.id).is_empty());
                    assert!(index.roots_at(review, &point).is_empty());
                }
            }
        }
    }
}

#[cfg(unix)]
mod stable_listing {
    use super::{PrAddress, review_reader};
    use diffz_adapters::store::Store;
    use diffz_core::{
        domain::{Side, SourcePoint},
        review_details::{ThreadIndex, ThreadLocation},
    };
    use serde_json::{Value, json};
    use std::fs;

    const HEAD_BLOB: &str = "020e5cd7c0da347094abbf1110e22b3f969f8593";
    const HUNK: &str = "@@ -1,5 +1,5 @@\n fn total() -> u32 {\n-    price()\n+    final_price()\n }\n \n // end of calculation";

    fn entry(status: &str, previous: Option<&str>) -> Value {
        json!({"filename":"a.rs","status":status,"previous_filename":previous,
            "sha":HEAD_BLOB,"patch":HUNK,"changes":2,"additions":1,"deletions":1})
    }

    fn raw(source: &str, movement: &str, old: &str) -> String {
        let oid = if old == "price" {
            "396d39050d277ffa2ae15abe82316bfd0ce89e99"
        } else {
            "43bb8b626a0f42283dc97b54c83de03af7f523b9"
        };
        let hunk = HUNK.replace("    price()", &format!("    {old}()"));
        format!(
            "diff --git a/{source} b/a.rs\n{movement}index {oid}..{HEAD_BLOB} 100644\n--- a/{source}\n+++ b/a.rs\n{hunk}\n"
        )
    }

    // Use a fresh reader and database for every split response, even when
    // the raw patch and both metadata samples stay exactly the same.
    fn check(diff: &str, files: &[Value], left: bool, right: bool) {
        check_range(diff, files, left, right, left);
    }

    fn check_range(diff: &str, files: &[Value], left: bool, right: bool, range_valid: bool) {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let reader = review_reader(dir);
        let head = "b".repeat(40);
        let note = |id, side, line| {
            json!({"id":id,"user":{"login":"River"},"body":"Why remove price()?","path":"a.rs",
                "side":side,"line":line,"commit_id":head,"original_commit_id":"c".repeat(40),
                "original_line":2,"diff_hunk":"@@ -1,5 +1,5 @@\n fn total() -> u32 {\n-    price()"})
        };
        let mut range = note(13, "LEFT", 3);
        range["start_side"] = json!("LEFT");
        range["start_line"] = json!(1);
        let notes = [note(11, "LEFT", 2), note(12, "RIGHT", 2), range];
        fs::write(dir.join("comments"), json!(notes).to_string()).unwrap();
        fs::write(dir.join("files"), json!(files).to_string()).unwrap();
        fs::write(dir.join("diff"), diff).unwrap();
        let addr = PrAddress::parse("o/r#1").unwrap();
        let snapshot = reader.snapshot(&addr, Default::default()).unwrap();
        Store::open(dir).unwrap().put_snapshot(&snapshot).unwrap();
        let saved = Store::open(dir).unwrap().snapshot(&snapshot.id).unwrap();
        for review in [&snapshot, &saved] {
            let index = ThreadIndex::new(review);
            let file = &review.patch.files[0];
            let markers = index.markers(&file.id);
            for (id, side, line, valid) in [
                (11, Side::Left, 2, left),
                (12, Side::Right, 2, right),
                (
                    13,
                    Side::Left,
                    3,
                    range_valid && file.line(Side::Left, 3).is_some(),
                ),
            ] {
                let point = SourcePoint {
                    snapshot: review.id.clone(),
                    file: file.id.clone(),
                    side,
                    line,
                    byte_column: 0,
                };
                if valid {
                    assert_eq!(
                        index.location(id),
                        ThreadLocation::Line(point.clone()),
                        "{files:?}"
                    );
                    assert!(markers.contains(&(side, line)));
                    assert!(index.roots_at(review, &point).contains(&id));
                    if line == 2 {
                        let expected = if side == Side::Left {
                            "    price()"
                        } else {
                            "    final_price()"
                        };
                        assert_eq!(&*review.validate_point(&point).unwrap().text, expected);
                    }
                } else {
                    assert_eq!(
                        index.location(id),
                        ThreadLocation::Outdated,
                        "{side:?} {line}: {files:?}"
                    );
                    assert!(!markers.contains(&(side, line)));
                    assert!(index.roots_at(review, &point).is_empty());
                }
            }
        }
    }

    #[test]
    fn rename_and_copy_require_the_listed_source_on_the_left() {
        for (verb, status) in [("rename", "renamed"), ("copy", "copied")] {
            let movement =
                |source| format!("similarity index 71%\n{verb} from {source}\n{verb} to a.rs\n");
            let listed = entry(status, Some("price.rs"));
            let stale = raw("tax.rs", &movement("tax.rs"), "tax");
            let current = raw("price.rs", &movement("price.rs"), "price");
            check(&stale, std::slice::from_ref(&listed), false, true);
            // The old path alone contradicts placement, even without a patch.
            let mut other = entry(status, Some("tax.rs"));
            other["patch"] = Value::Null;
            check(&current, &[other], false, true);
            check(&current, std::slice::from_ref(&listed), true, true);
            check(&current, &[entry(status, None)], true, true);
            check(&current, &[entry("modified", None)], false, false);
            check(
                &raw("price.rs", "", "price"),
                std::slice::from_ref(&listed),
                true,
                true,
            );
            check("", &[listed], true, true);
            for previous in [None, Some(""), Some("a.rs")] {
                check("", &[entry(status, previous)], false, true);
            }
        }
    }

    #[test]
    fn matching_paths_and_head_do_not_override_conflicting_source_text() {
        let current = raw("a.rs", "", "price");
        let stale = raw("a.rs", "", "tax");
        let mut listed = entry("modified", None);
        check(&stale, std::slice::from_ref(&listed), false, true);
        listed["patch"] = json!("@@ -2 +2 @@ smaller context\n-    price()\n+    different()");
        check(&current, std::slice::from_ref(&listed), true, false);
        listed["patch"] = json!("@@ -2 +2 @@\n-    price()\n+    final_price()");
        check(&current, std::slice::from_ref(&listed), true, true);
        for patch in [
            Value::Null,
            json!("@@ -2,3 +2,3 @@\n-    pri"),
            json!("@@ -9 +9 @@\n-x\n+y"),
        ] {
            listed["patch"] = patch;
            check(&current, std::slice::from_ref(&listed), true, true);
        }
        check(&current, &[], true, true);
        check(&current, &[json!({"filename":"a.rs"})], true, true);
        check(&current, &[entry("modified", Some("tax.rs"))], false, true);
    }

    #[test]
    fn current_listing_checks_row_kind_and_paired_context_coordinates() {
        let current = raw("a.rs", "", "price");
        let mut listed = entry("modified", None);
        listed["patch"] = json!("@@ -2 +9 @@\n     price()");
        check(&current, &[listed.clone()], false, true);
        listed["patch"] = json!("@@ -9 +2 @@\n     final_price()");
        check(&current, &[listed.clone()], true, false);
        listed["patch"] = json!("@@ -9 +3 @@\n }");
        check_range(&current, &[listed], true, true, false);
    }

    #[test]
    fn explicit_eof_rules_out_a_moved_line_but_not_earlier_context_after_resume() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let reader = review_reader(dir);
        let addr = PrAddress::parse("o/r#1").unwrap();
        let head = "b".repeat(40);
        let notes = json!([
            {"id":11,"user":{"login":"River"},"body":"Why remove this?","path":"a.rs",
             "side":"LEFT","line":3,"commit_id":head,"original_commit_id":"a".repeat(40),
             "original_line":2,"diff_hunk":"@@ -1,2 +1,2 @@\n fn init() {}\n-fn price() {}"},
            {"id":12,"user":{"login":"Sam"},"body":"Keep","path":"a.rs",
             "side":"RIGHT","line":1,"commit_id":head}
        ]);
        fs::write(dir.join("comments"), notes.to_string()).unwrap();
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,2 @@\n fn init() {}\n-fn audit() {}\n-fn tax() {}\n+fn total() { price(); }\n";
        fs::write(dir.join("diff"), diff).unwrap();
        for (marker, valid) in [("\\ No newline at end of file\n", false), ("", true)] {
            let patch = format!(
                "@@ -1,2 +1,2 @@\n fn init() {{}}\n-fn audit() {{}}\n{marker}+fn total() {{ price(); }}\n"
            );
            let files = json!([{"filename":"a.rs","status":"modified","patch":patch,
                "additions":1,"deletions":1,"changes":2}]);
            fs::write(dir.join("files"), files.to_string()).unwrap();
            let review = reader.snapshot(&addr, Default::default()).unwrap();
            Store::open(dir).unwrap().put_snapshot(&review).unwrap();
            let saved = Store::open(dir).unwrap().snapshot(&review.id).unwrap();
            for snapshot in [&review, &saved] {
                let index = ThreadIndex::new(snapshot);
                let file = &snapshot.patch.files[0].id;
                assert_eq!(snapshot.comments[0].body, "Why remove this?");
                for (id, side, line, placed) in
                    [(11, Side::Left, 3, valid), (12, Side::Right, 1, true)]
                {
                    let point = SourcePoint {
                        snapshot: snapshot.id.clone(),
                        file: file.clone(),
                        side,
                        line,
                        byte_column: 0,
                    };
                    let expected = if placed {
                        ThreadLocation::Line(point.clone())
                    } else {
                        ThreadLocation::Outdated
                    };
                    assert_eq!(index.location(id), expected);
                    assert_eq!(index.markers(file).contains(&(side, line)), placed);
                    assert_eq!(index.roots_at(snapshot, &point).contains(&id), placed);
                }
            }
        }
    }

    #[test]
    fn explicit_eof_conflicts_only_with_continuation_on_the_same_side() {
        let current = raw("a.rs", "", "price");
        let eof = "\\ No newline at end of file\n";
        let listed = |patch: &str| json!({"filename":"a.rs","patch":patch});
        // Both sides continue on a context row. Its left coordinate cannot
        // support a range when the right coordinate is past the end.
        let right = format!("@@ -2 +2 @@\n-    price()\n+    final_price()\n{eof}");
        check_range(&current, &[listed(&right)], true, false, false);
        let left = format!("@@ -2 +2 @@\n-    price()\n{eof}+    final_price()");
        check(&current, &[listed(&left)], false, true);
        let short = format!("diff --git a/a.rs b/a.rs\n{left}\n");
        check(&short, &[listed(HUNK)], false, true);
        // A counted raw patch can itself contradict its marker in a later hunk.
        check(
            &format!("{short}@@ -9 +9 @@\n-old\n+new\n"),
            &[],
            false,
            true,
        );
        // Neither a missing marker nor a different amount of context proves continuation.
        check(&short, &[listed(&left)], true, true);
        check(&short, &[listed(&left.replace(eof, ""))], true, true);
        check(
            &current,
            &[listed(&left.replace("+2 @@", "+2,2 @@"))],
            true,
            true,
        );
    }

    #[test]
    fn current_listing_empty_blob_cannot_supply_a_line() {
        let current = raw("a.rs", "", "price");
        let no_index = current
            .lines()
            .filter(|line| !line.starts_with("index "))
            .collect::<Vec<_>>()
            .join("\n");
        let empty = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
        check_range(
            &no_index,
            &[json!({"filename":"a.rs","sha":empty})],
            true,
            false,
            false,
        );
        check(
            &no_index,
            &[json!({"filename":"a.rs","sha":&empty[..7]})],
            true,
            true,
        );
        let raw_empty = current.replace(HEAD_BLOB, empty);
        check_range(&raw_empty, &[], true, false, false);
    }

    #[test]
    fn incompatible_status_and_ambiguous_listings_cannot_supply_lines() {
        let current = raw("a.rs", "", "price");
        check(&current, &[entry("removed", None)], false, false);
        check(&current, &[entry("added", None)], false, false);
        check(
            &current,
            &[entry("modified", None), entry("renamed", Some("price.rs"))],
            false,
            false,
        );
        let deleted = "diff --git a/a.rs b/a.rs\ndeleted file mode 100644\n--- a/a.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-first\n-    price()\n";
        let mut removed = json!({"filename":"a.rs","status":"removed","patch":"@@ -1,2 +0,0 @@\n-first\n-    price()"});
        check(deleted, &[entry("modified", None)], false, false);
        let bare = deleted.replace("deleted file mode 100644", "index 1234567..0000000");
        removed["sha"] = json!("1234567");
        check(&bare, std::slice::from_ref(&removed), true, false);
        removed["sha"] = json!("7654321");
        check(&bare, std::slice::from_ref(&removed), false, false);
        let added = "diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,2 @@\n+first\n+    final_price()\n";
        let addition = json!({"filename":"a.rs","status":"added","patch":"@@ -0,0 +1,2 @@\n+first\n+    final_price()"});
        check(added, std::slice::from_ref(&addition), false, true);
        check("", &[addition], false, true);
        for diff in [deleted, ""] {
            removed["previous_filename"] = Value::Null;
            check(diff, std::slice::from_ref(&removed), true, false);
            removed["previous_filename"] = json!("tax.rs");
            check(diff, std::slice::from_ref(&removed), false, false);
        }
    }
}

#[test]
#[cfg(unix)]
fn push_after_diff_retries_before_placing_a_moved_thread() {
    check_push_during_capture(false);
}

#[test]
#[cfg(unix)]
fn push_after_diff_and_files_retries_before_placing_a_moved_thread() {
    check_push_during_capture(true);
}

#[cfg(unix)]
fn check_push_during_capture(after_files: bool) {
    use diffz_adapters::{github::GithubReader, store::Store};
    use diffz_core::{
        domain::Side,
        review_details::{ThreadIndex, ThreadLocation},
    };
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let gh = dir.join("gh");
    fake_cli::write_executable(&gh, include_str!("support/fake_github_push.py"));
    if after_files {
        fs::write(dir.join("push-after-files"), "").unwrap();
    }
    let addr = PrAddress::parse("demo/art#7").unwrap();
    let snapshot = GithubReader::new(gh)
        .snapshot(&addr, Default::default())
        .unwrap();
    Store::open(dir).unwrap().put_snapshot(&snapshot).unwrap();
    let saved = Store::open(dir).unwrap().snapshot(&snapshot.id).unwrap();
    for review in [&saved, &snapshot] {
        assert_eq!(review.remote.as_ref().unwrap().head, "c".repeat(40));
        let index = ThreadIndex::new(review);
        let ThreadLocation::Line(point) = index.location(11) else {
            panic!("missing moved thread")
        };
        assert_eq!((point.side, point.line), (Side::Right, 3));
        assert_eq!(index.markers(&point.file), [(Side::Right, 3)].into());
        assert_eq!(index.roots_at(review, &point), [11]);
        assert_eq!(&*review.validate_point(&point).unwrap().text, "    price()");
    }
    let samples = |name| fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(samples("heads"), "bccc");
    assert_eq!(samples("diff-sampled"), "bc");
    assert_eq!(
        samples("files-sampled"),
        if after_files { "bc" } else { "cc" }
    );
}

#[test]
#[cfg(unix)]
fn empty_head_bounds_survive_github_snapshot_and_sqlite_resume() {
    use diffz_adapters::store::Store;
    use diffz_core::{
        domain::{Side, Snapshot, SourcePoint},
        patch::parse_patch,
        review_details::{ThreadIndex, ThreadLocation},
    };
    use std::fs;

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let reader = review_reader(dir);
    let addr = PrAddress::parse("o/r#1").unwrap();
    let store = Store::open(dir).unwrap();
    for index in [
        "index 6d4e150796aec4d9ee5a728616ba079ea2121ab3..e69de29bb2d1d6434b8b29ae775ad8c2e48c5391 100644\n",
        "index 6d4e150..e69de29 100644\n",
        "",
    ] {
        let hunk = "@@ -1 +0,0 @@\n-value";
        let diff = format!("diff --git a/f b/f\n{index}--- a/f\n+++ b/f\n{hunk}\n");
        // The 406 response leaves only the hunk from the file listing, without an index.
        fs::write(dir.join("diff"), if index.is_empty() { "" } else { &diff }).unwrap();
        for (prefix, valid) in [("@@ -1 +1 @@\n-value", false), (hunk, true)] {
            let comments = serde_json::json!([{"id":1,"user":{"login":"Bo"},"body":"Keep",
                "path":"f","side":"LEFT","line":1,"commit_id":"b".repeat(40),
                "original_commit_id":"b".repeat(40),"original_line":1,"diff_hunk":prefix}]);
            fs::write(dir.join("comments"), comments.to_string()).unwrap();
            let snapshot = reader.snapshot(&addr, Default::default()).unwrap();
            let patch = parse_patch(diff.as_bytes(), Default::default()).unwrap();
            let original = Snapshot::new(String::new(), patch, snapshot.remote.clone(), vec![]);
            assert_eq!(snapshot.id, original.id);
            store.put_snapshot(&snapshot).unwrap();
            let saved = store.snapshot(&snapshot.id).unwrap();
            let point = SourcePoint {
                snapshot: original.id,
                file: original.patch.files[0].id.clone(),
                side: Side::Left,
                line: 1,
                byte_column: 0,
            };
            for review in [&snapshot, &saved] {
                let threads = ThreadIndex::new(review);
                assert_eq!(review.comments[0].body, "Keep");
                assert_eq!(review.comments[0].side, valid.then_some(Side::Left));
                assert_eq!(
                    threads.markers(&point.file).contains(&(Side::Left, 1)),
                    valid
                );
                if valid {
                    assert_eq!(threads.location(1), ThreadLocation::Line(point.clone()));
                    assert_eq!(threads.roots_at(review, &point), [1]);
                } else {
                    assert_eq!(threads.location(1), ThreadLocation::Outdated);
                    assert!(threads.roots_at(review, &point).is_empty());
                }
            }
        }
    }
}

#[test]
#[cfg(unix)]
fn pipelined_snapshot_rechecks_head_and_account_and_refetches_after_a_move() {
    use diffz_adapters::github::GithubReader;
    use diffz_core::{provider::Cancellation, review_details::CheckCollection};

    for mode in [
        "head-keeps-moving",
        "account-changes",
        "head-moves-once",
        "http-errors",
        "conversation-error",
        "malformed-lists",
        "mixed-rows",
        "conflicting-results",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let gh = temp.path().join("gh");
        std::fs::write(temp.path().join("mode"), mode).unwrap();
        fake_cli::write_executable(
            &gh,
            r#"#!/bin/sh
set -eu
cd "$(dirname "$0")"
mode="$(cat mode)"
for endpoint do :; done
http() {
    case "$mode:$endpoint" in
        malformed-lists:*/issues/1/comments*|malformed-lists:*/actions/runs*) printf 'HTTP/2 200\r\n\r\n"private"' ;;
        malformed-lists:*/check-runs*) printf 'HTTP/2 200\r\n\r\n{"check_runs":"private"}' ;;
        malformed-lists:*/status*) printf 'HTTP/2 200\r\n\r\n{"statuses": private}' ;;
        conflicting-results:*/check-runs*) printf 'HTTP/2 200\r\n\r\n{"check_runs":[{"id":1,"name":"Build","status":"in_progress","conclusion":"success"},{"id":2,"name":"Test","status":"queued","conclusion":null}]}' ;;
        mixed-rows:*/check-runs*) printf 'HTTP/2 200\r\n\r\n{"check_runs":[null,{"id":1,"name":"Test","status":"queued"},{"id":2,"status":"queued"},{"id":"private","name":"Test","status":"queued"}]}' ;;
        mixed-rows:*/actions/runs*) printf 'HTTP/2 200\r\n\r\n{"workflow_runs":[{"id":3,"name":"Build","status":"completed","conclusion":"success"},{"id":4,"name":"Build"},{"id":5,"name":" ","status":"queued"}]}' ;;
        mixed-rows:*/status*) printf 'HTTP/2 200\r\n\r\n{"statuses":[{"id":6,"context":"CI","state":"pending"},{"id":7,"state":"success"},{"id":8,"context":"CI","state":null}]}' ;;
        conversation-error:*/issues/1/comments*|http-errors:*/issues/1/comments*|http-errors:*/actions/runs*) printf 'HTTP/2 503\r\n\r\nprivate' ;;
        *) printf 'HTTP/2 200\r\n\r\n%s' "$1" ;;
    esac
}
barrier() {
    group="$1"
    touch "$group-$2"
    expected="$3"
    for attempt in $(seq 1 250); do
        set -- "$group"-*
        [ "$#" -lt "$expected" ] || return 0
        sleep 0.02
    done
    echo "capture round $group did not overlap" >&2
    exit 1
}
mark_content() {
    round=$(cat metadata-count)
    expected=5
    if [ "$round" -eq 1 ]; then expected=6; fi
    barrier "content-$round" "$1" "$expected"
    printf '%s\n' "$round" >> "calls-$1"
}
case "$endpoint" in
    user)
        if [ ! -f calls-account ]; then
            mark_content account
            http '{"login":"original"}'
        elif [ "$mode" = account-changes ]; then
            http '{"login":"different"}'
        else
            http '{"login":"original"}'
        fi
        ;;
    repos/o/r/pulls/1)
        case "$*" in
            *application/vnd.github.diff*)
                mark_content raw
                printf 'HTTP/2 200\r\n\r\ndiff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n'
                ;;
            *)
                count=1
                if [ -f metadata-count ]; then count=$(($(cat metadata-count) + 1)); fi
                if [ $((count % 2)) -eq 0 ]; then
                    for part in raw files comments reviews conversation; do
                        [ "$(tail -n 1 "calls-$part")" = "$((count - 1))" ] || exit 1
                    done
                fi
                case "$mode" in
                    head-keeps-moving) head="$count" ;;
                    head-moves-once) if [ "$count" -eq 1 ]; then head=1; else head=2; fi ;;
                    *) head=1 ;;
                esac
                http "$(printf '{"title":"PR","changed_files":1,"state":"open","base":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","repo":{"name":"r","id":1,"owner":{"login":"o"}}},"head":{"sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb%s"}}' "$head")"
                echo "$count" > metadata-count
                ;;
        esac
        ;;
    repos/o/r/pulls/1/files\?*) mark_content files; http '[{"filename":"f","status":"modified","changes":2,"patch":"@@ -1 +1 @@\n-old\n+new"}]' ;;
    repos/o/r/pulls/1/comments\?*) mark_content comments; http '[]' ;;
    repos/o/r/pulls/1/reviews\?*) mark_content reviews; http '[]' ;;
    repos/o/r/issues/1/comments\?*) mark_content conversation; http '[{"id":7,"user":{"login":"reviewer"},"body":"hello"}]' ;;
    repos/o/r/compare/*) barrier sha compare 4; http '{"merge_base_commit":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}' ;;
    repos/o/r/commits/*/check-runs\?*) barrier sha checks 4; http '{"check_runs":[]}' ;;
    repos/o/r/actions/runs\?*) barrier sha workflows 4; http '{"workflow_runs":[]}' ;;
    repos/o/r/commits/*/status\?*) barrier sha statuses 4; http '{"statuses":[]}' ;;
    *) exit 2 ;;
esac
"#,
        );
        let addr = PrAddress::parse("o/r#1").unwrap();
        let reader = GithubReader::new(gh);
        let result = reader.snapshot(&addr, Cancellation::default());
        let expected_captures = match mode {
            "head-keeps-moving" => {
                assert_eq!(
                    result.unwrap_err().to_string(),
                    "the PR moved throughout the snapshot attempt; the old session and its drafts are kept",
                );
                3
            }
            "account-changes" => {
                assert_eq!(
                    result.unwrap_err().to_string(),
                    "the GitHub account changed while the snapshot was captured",
                );
                1
            }
            "conflicting-results" => {
                use diffz_core::review_details::ReviewNotice;
                let overview = result.unwrap().overview;
                assert_eq!(overview.check_collection, Some(CheckCollection::Incomplete));
                assert_eq!(overview.checks.len(), 1);
                assert_eq!(overview.checks[0].name, "Test");
                assert_eq!(overview.checks[0].status, "queued");
                assert_eq!(overview.checks[0].conclusion, None);
                assert_eq!(
                    overview.notices,
                    [ReviewNotice::Error(
                        "Some check metadata could not be read.".into()
                    )]
                );
                1
            }
            "mixed-rows" | "malformed-lists" => {
                use diffz_core::review_details::ReviewNotice;
                let overview = result.unwrap().overview;
                assert_eq!(overview.check_collection, Some(CheckCollection::Incomplete));
                let saved = serde_json::to_string(&overview.notices).unwrap();
                assert!(!saved.contains("private"));
                assert!(
                    overview
                        .notices
                        .iter()
                        .all(|n| matches!(n, ReviewNotice::Error(s) if s.len() < 100))
                );
                if mode == "mixed-rows" {
                    assert_eq!(
                        overview
                            .checks
                            .iter()
                            .map(|c| c.name.as_str())
                            .collect::<Vec<_>>(),
                        ["Test", "Build", "CI"]
                    );
                    assert_eq!(overview.notices.len(), 3);
                } else {
                    assert!(overview.checks.is_empty());
                    assert_eq!(overview.notices.len(), 4);
                }
                1
            }
            "conversation-error" => {
                let overview = result.unwrap().overview;
                assert_eq!(overview.check_collection, Some(CheckCollection::Complete));
                assert!(overview.checks.is_empty());
                assert_eq!(overview.notices.len(), 1);
                1
            }
            "http-errors" => {
                use diffz_core::review_details::ReviewNotice;
                let snapshot = result.unwrap();
                assert_eq!(
                    snapshot.overview.check_collection,
                    Some(CheckCollection::Incomplete)
                );
                let error =
                    "GitHub read failed with HTTP 503; no credentials or content were logged.";
                assert_eq!(
                    snapshot.overview.notices,
                    [
                        ReviewNotice::Error(format!("Workflow metadata unavailable: {error}")),
                        ReviewNotice::Error(format!("Conversation unavailable: {error}")),
                    ]
                );
                1
            }
            _ => {
                let snapshot = result.unwrap();
                assert_eq!(
                    snapshot.remote.unwrap().head,
                    format!("{}2", "b".repeat(39))
                );
                assert_eq!(snapshot.overview.conversation[0].body, "hello");
                assert!(snapshot.overview.notices.is_empty());
                2
            }
        };
        // Odd metadata calls start a capture; even ones close it.
        let rounds: Vec<_> = (0..expected_captures)
            .map(|i| (2 * i + 1).to_string())
            .collect();
        for part in ["raw", "files", "comments", "reviews", "conversation"] {
            let calls = std::fs::read_to_string(temp.path().join(format!("calls-{part}"))).unwrap();
            assert_eq!(calls.lines().collect::<Vec<_>>(), rounds, "{mode}: {part}");
        }
    }
}

#[cfg(unix)]
#[test]
fn saved_excerpt_needs_public_visibility_and_does_not_replace_fresh_capture() {
    use diffz_adapters::{
        github::GithubProvider,
        provider::{ProviderOpen, ReviewProvider},
        store::Store,
    };
    use std::{
        fs::write,
        sync::{Arc, mpsc},
    };

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let store = Arc::new(Store::open(dir).unwrap());
    let provider =
        GithubProvider::new(Some(Arc::new(review_reader(dir)))).with_store(store.clone());
    let long = "中".repeat(200);
    let mut public = pinned_response();
    public["data"]["repository"]["visibility"] = "PUBLIC".into();
    public["data"]["repository"]["pullRequest"]["files"]["nodes"][0]["additions"] = 51.into();
    write(
        dir.join("pinned"),
        format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1 +1,51 @@\n-old\n+{long}\n{}",
            "+row\n".repeat(50)
        ),
    )
    .unwrap();
    for file in ["opening", "with-files"] {
        write(dir.join(file), public.to_string()).unwrap();
    }
    let mut saved = provider.open("o/r#1", Default::default()).unwrap();
    assert!(saved.overview.github_public);
    let mut private = public.clone();
    private["data"]["repository"]["visibility"] = "PRIVATE".into();
    private["data"]["repository"]["pullRequest"]["title"] = "Changed".into();
    write(dir.join("with-files"), private.to_string()).unwrap();

    for visible in [true, false] {
        saved.overview.github_public = visible;
        store.put_snapshot(&saved).unwrap();
        let (tx, rx) = mpsc::channel();
        let current = provider
            .open_with_excerpt(
                "o/r#1",
                Default::default(),
                Some(Box::new(move |excerpt| tx.send(excerpt).unwrap())),
            )
            .unwrap();
        let ProviderOpen::Snapshot(current) = current else {
            panic!("expected a snapshot")
        };
        assert!(!current.overview.github_public);
        assert_eq!(current.title, "Changed · o/r #1");
        assert_eq!(current.patch.files[0].hunks[0].rows[1].text.as_ref(), long);
        if visible {
            let preview = rx.try_recv().unwrap();
            assert_eq!(preview.revision, "o/r #1 · bbbbbbbb");
            assert_eq!(preview.path, "f");
            assert_eq!(preview.rows.len(), 40);
            assert!(preview.rows[1].text.ends_with('…'));
            assert!(preview.rows[1].text.len() <= 515);
        } else {
            assert!(rx.try_recv().is_err());
        }
    }
}

#[cfg(unix)]
#[test]
fn verified_reopen_saves_only_current_check_results_even_when_they_arrive_late() {
    use diffz_adapters::{
        github::GithubProvider,
        provider::{ProviderOpen, ReviewProvider},
        store::Store,
    };
    use diffz_core::review_details::CheckCollection;
    use std::{
        fs::{remove_file, write},
        sync::Arc,
        time::{Duration, Instant},
    };

    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let store = Arc::new(Store::open(dir).unwrap());
    let provider =
        GithubProvider::new(Some(Arc::new(review_reader(dir)))).with_store(store.clone());
    let mut response = pinned_response();
    for file in ["opening", "with-files"] {
        write(dir.join(file), response.to_string()).unwrap();
    }
    write(dir.join("pinned"), TEXT_PATCH).unwrap();
    write(
        dir.join("checks"),
        r#"{"check_runs":[{"id":1,"name":"Old","status":"queued"}]}"#,
    )
    .unwrap();
    let saved = provider.open("o/r#1", Default::default()).unwrap();
    assert_eq!(saved.overview.checks[0].name, "Old");
    store.put_snapshot(&saved).unwrap();
    response["data"]["repository"]["pullRequest"]["title"] = "Fresh".into();
    write(dir.join("with-files"), response.to_string()).unwrap();
    for (extra, collection) in [
        ("", CheckCollection::Complete),
        (",null", CheckCollection::Incomplete),
    ] {
        let rows = r#"{"check_runs":[{"id":2,"name":"New","status":"queued"}EXTRA]}"#;
        write(dir.join("checks"), rows.replace("EXTRA", extra)).unwrap();
        write(dir.join("hold-checks"), "").unwrap();
        let ProviderOpen::Snapshot(current) = provider
            .open_with_excerpt("o/r#1", Default::default(), Some(Box::new(|_| {})))
            .unwrap()
        else {
            panic!("expected snapshot")
        };
        assert_eq!(current.id, saved.id);
        assert_eq!(current.title, "Fresh · o/r #1");
        assert!(current.overview.check_results().is_none());
        store.put_snapshot(&current).unwrap();
        let pending = store.snapshot(&current.id).unwrap().overview;
        assert!(pending.pending_checks.is_none() && pending.checks.is_empty());
        assert_eq!(pending.check_collection, Some(CheckCollection::Incomplete));
        assert!(!pending.notices.is_empty());

        remove_file(dir.join("hold-checks")).unwrap();
        let start = Instant::now();
        while current.overview.check_results().is_none() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
        store.put_snapshot(&current).unwrap();
        let resolved = store.snapshot(&current.id).unwrap().overview;
        assert!(resolved.pending_checks.is_none());
        assert_eq!(resolved.checks.len(), 1);
        assert_eq!(resolved.checks[0].name, "New");
        assert_eq!(resolved.check_collection, Some(collection));
        assert_eq!(resolved.notices.is_empty(), extra.is_empty());
        assert_eq!(resolved.description, saved.overview.description);
    }
}
