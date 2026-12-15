//! Read the viewer and the PR in one operation on each side of the
//! unpinned reads. The closing query alone needs the description.
use super::{Cancellation, GithubReader, PrAddress, Result, Value, joined, oid};
use serde_json::json;

const QUERY: &str = r#"
query DiffzSnapshot($owner:String!, $name:String!, $number:Int!, $details:Boolean!, $files:Boolean!, $parents:Boolean!) {
  viewer { login }
  repository(owner:$owner, name:$name) {
    databaseId name owner { login } visibility @include(if:$details)
    pullRequest(number:$number) {
      number baseRefOid headRefOid changedFiles
      comments { totalCount }
      reviewThreads { totalCount }
      reviews { totalCount }
      pending: reviews(states:[PENDING]) { totalCount }
      commits(last:1) @include(if:$parents) {
        totalCount nodes { commit { oid parents(first:1) { totalCount nodes { oid } } } }
      }
      files(first:100) @include(if:$files) {
        totalCount pageInfo { hasNextPage }
        nodes { path changeType additions deletions }
      }
      ... @include(if:$details) {
        title body author { login } state merged isDraft
      }
    }
  }
}"#;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Query {
    Open,
    Close,
    CloseWithFiles,
    Reopen,
}

pub(super) struct Capture {
    pub account: String,
    pub metadata: Value,
    pub no_reviews: bool,
    pub base_is_parent: bool,
    pub single_commit: bool,
    pub received_commits: bool,
}

impl GithubReader {
    pub(super) fn close_capture(
        &self,
        a: &PrAddress,
        batched: bool,
        cancel: &Cancellation,
    ) -> Result<Capture> {
        if batched && let Some(c) = self.capture(a, Query::Close, cancel.clone()) {
            return Ok(c);
        }
        std::thread::scope(|s| {
            let still = s.spawn(|| self.account(&a.host, cancel.clone()));
            Ok(Capture {
                metadata: self.metadata(a, cancel.clone())?,
                account: joined(still)?,
                // REST metadata alone cannot attest to an empty review list.
                no_reviews: false,
                base_is_parent: false,
                single_commit: false,
                received_commits: false,
            })
        })
    }

    pub(super) fn capture(
        &self,
        a: &PrAddress,
        query: Query,
        cancel: Cancellation,
    ) -> Option<Capture> {
        if a.host != "github.com" || a.number > i32::MAX as u64 {
            return None;
        }
        let details = query != Query::Open;
        let body = json!({"query": QUERY, "variables": {
            "owner":a.owner,"name":a.repo,"number":a.number,"details":details,
            "files":matches!(query, Query::CloseWithFiles | Query::Reopen),
            "parents":matches!(query, Query::Open | Query::Reopen),
        }});
        let response = self
            .request(
                &a.host,
                "graphql",
                "POST",
                Some(&body),
                "Accept: application/vnd.github+json",
                cancel,
            )
            .ok()?;
        if response.status != 200 {
            return None;
        }
        parse(a, details, serde_json::from_slice(&response.body).ok()?)
    }
}

// REST remains the fallback for unavailable GraphQL, including partial
// results. An unknown count cannot establish that a list is empty.
fn parse(a: &PrAddress, details: bool, mut v: Value) -> Option<Capture> {
    if v.get("errors").is_some() {
        return None;
    }
    let data = v.get_mut("data")?;
    let account = data["viewer"]["login"]
        .as_str()
        .filter(|s| !s.is_empty())?
        .to_owned();
    let repo = data.get_mut("repository")?;
    let id = repo["databaseId"].as_u64()?;
    let name = repo["name"].as_str()?;
    let owner = repo["owner"]["login"].as_str()?;
    if !name.eq_ignore_ascii_case(&a.repo) || !owner.eq_ignore_ascii_case(&a.owner) {
        return None;
    }
    let pr = &repo["pullRequest"];
    if pr["number"].as_u64()? != a.number {
        return None;
    }
    // A direct parent is necessarily the merge base. A sole PR commit
    // without this exact parent proof is insufficient on a diverged base.
    let received_commits = pr.get("commits").is_some();
    let commit = &pr["commits"]["nodes"][0]["commit"];
    let base_is_parent = commit["oid"] == pr["headRefOid"]
        && commit["parents"]["nodes"][0]["oid"] == pr["baseRefOid"];
    let single_commit = base_is_parent
        && pr["commits"]["totalCount"].as_u64() == Some(1)
        && commit["parents"]["totalCount"].as_u64() == Some(1);
    let no_reviews =
        pr["reviews"]["totalCount"].as_u64()? == 0 && pr["pending"]["totalCount"].as_u64()? == 0;
    // A thread count is only useful for proving zero. The REST endpoint
    // counts individual comments, including replies.
    let mut metadata = json!({
        "base": {"repo":{"id":id, "owner":{"login":owner}, "name":name},
                 "sha":oid(pr,"/baseRefOid").ok()?},
        "head": {"sha":oid(pr,"/headRefOid").ok()?},
        "changed_files":pr["changedFiles"],
        "comments":pr["comments"]["totalCount"].as_u64()?,
        "review_comments":pr["reviewThreads"]["totalCount"].as_u64()?,
    });
    if details {
        metadata["github_public"] = (repo["visibility"] == "PUBLIC").into();
        metadata["state"] = match pr["state"].as_str()? {
            "OPEN" => "open",
            "CLOSED" | "MERGED" => "closed",
            _ => return None,
        }
        .into();
        metadata["merged"] = pr["merged"].as_bool()?.into();
        metadata["draft"] = pr["isDraft"].as_bool()?.into();
        metadata["changed_files"] = pr["changedFiles"].as_u64()?.into();
        metadata["title"] = pr["title"].as_str()?.into();
        metadata["user"] = json!({"login":pr["author"]["login"].as_str()?});
        pr["body"].as_str()?;
        metadata["body"] = repo["pullRequest"]["body"].take();
        if let Some(files) = repo["pullRequest"].get_mut("files") {
            metadata["files"] = files.take();
        }
    }
    Some(Capture {
        account,
        metadata,
        no_reviews,
        base_is_parent,
        single_commit,
        received_commits,
    })
}
