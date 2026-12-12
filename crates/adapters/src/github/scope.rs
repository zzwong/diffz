//! GitHub only serves a merge-base diff. A direct range therefore needs proof
//! of both endpoints and ancestry before asking for the second representation.
use super::*;
use diffz_core::{
    patch::PatchReport,
    scope::{Oid, ScopeCommit, ScopeResult, Unavailable::*},
};
use std::collections::{HashMap, HashSet};

mod files;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GithubKey {
    pub host: String,
    pub repository: u64,
    pub pr: u64,
    pub reviewer: String,
}
impl GithubKey {
    pub(crate) fn new(t: &RemoteTarget) -> ScopeResult<Self> {
        if !t.provider.is_github() || t.compare.is_some() || t.entire.is_some() {
            return Err(Unsupported);
        }
        let mut a = PrAddress::from_target(t);
        a.host.make_ascii_lowercase();
        let url = format!(
            "https://{}/{}/{}/pull/{}",
            a.host, a.owner, a.repo, a.number
        );
        if a.host.starts_with('-')
            || a.host.len() > 253
            || PrAddress::parse(&url).ok().as_ref() != Some(&a)
            || t.repository.id == 0
            || t.account.is_empty()
            || t.account.len() > 256
            || t.account
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(MissingIdentity);
        }
        let head = Oid::parse(&t.head)?;
        for pin in [&t.target_tip, &t.comparison_base, &t.head] {
            if Oid::parse(pin)?.as_str() != pin || pin.len() != head.as_str().len() {
                return Err(Changed);
            }
        }
        Ok(Self {
            host: a.host,
            repository: t.repository.id,
            pr: t.pr,
            reviewer: t.account.clone(),
        })
    }
}

pub(crate) struct GithubScope<'a> {
    pub reader: &'a GithubReader,
    pub target: &'a RemoteTarget,
    pub cancel: &'a Cancellation,
    pub started: std::time::Instant,
}
impl GithubScope<'_> {
    pub fn verify(&self) -> ScopeResult<()> {
        let t = self.target;
        let a = PrAddress::from_target(t);
        if self.json("user")?["login"] != t.account {
            return Err(Changed);
        }
        let meta = self.json(&a.root())?;
        if meta["number"] != t.pr
            || meta["base"]["repo"]["id"] != t.repository.id
            || meta["base"]["repo"]["owner"]["login"] != a.owner
            || meta["base"]["repo"]["name"] != a.repo
        {
            return Err(Changed);
        }
        Ok(())
    }
    fn get(&self, path: &str, accept: &str) -> ScopeResult<Vec<u8>> {
        let mut request = self
            .reader
            .api_command(&self.target.repository.host, path, "GET", accept)
            .map_err(|_| Changed)?;
        request.deadline = Duration::from_secs(60)
            .checked_sub(self.started.elapsed())
            .ok_or(Limit)?
            .min(Duration::from_secs(20));
        if accept != ACCEPT_DIFF {
            request.stdout_limit = 8 * 1024 * 1024;
        }
        let output = Runner::run_capped(request, self.cancel.clone())
            .map_err(|_| Read)?
            .ok_or(Limit)?;
        let response = decode_http(&output.stdout).map_err(|_| Read)?;
        if !output.status.success() || response.status != 200 {
            return Err(Read);
        }
        for line in response.headers.lines().skip(1) {
            let Some((name, value)) = line.split_once(':') else {
                return Err(Unverified);
            };
            if (name.eq_ignore_ascii_case("link") && value.contains("rel=\"next\""))
                || (name.eq_ignore_ascii_case("content-length")
                    && value.trim().parse::<usize>().ok() != Some(response.body.len()))
            {
                return Err(Incomplete);
            }
        }
        Ok(response.body)
    }
    fn json(&self, path: &str) -> ScopeResult<Value> {
        serde_json::from_slice(&self.get(path, "Accept: application/vnd.github+json")?)
            .map_err(|_| Unverified)
    }
    fn endpoint(&self, left: &Oid, right: &Oid) -> String {
        let r = &self.target.repository;
        format!(
            "repos/{}/{}/compare/{}...{}",
            r.owner,
            r.name,
            left.as_str(),
            right.as_str()
        )
    }
    pub fn commits(&self) -> ScopeResult<Vec<ScopeCommit>> {
        let tip = Oid::parse(&self.target.target_tip)?;
        let head = Oid::parse(&self.target.head)?;
        let base = Oid::parse(&self.target.comparison_base)?;
        let meta = self.json(&self.endpoint(&tip, &head))?;
        self.checked_graph(&meta, &tip, &base, &head)
    }
    fn checked_graph(
        &self,
        meta: &Value,
        tip: &Oid,
        base: &Oid,
        head: &Oid,
    ) -> ScopeResult<Vec<ScopeCommit>> {
        let commits = graph(meta, tip, base, head)?;
        // A side branch can fork before the selected base. Distinguish a real
        // excluded ancestor from a missing node, without walking arbitrary history.
        let included: HashSet<_> = commits.iter().map(|c| &c.oid).collect();
        let excluded: HashSet<_> = commits
            .iter()
            .flat_map(|c| &c.parents)
            .filter(|p| *p != base && !included.contains(p))
            .collect();
        if excluded.len() > 4 {
            return Err(Incomplete);
        }
        for parent in excluded {
            let proof = self.json(&self.endpoint(parent, base))?;
            graph(&proof, parent, parent, base).map_err(|_| Incomplete)?;
        }
        Ok(commits)
    }
    pub fn prove(&self, from: &Oid, to: &Oid, full: Option<&[ScopeCommit]>) -> ScopeResult<Value> {
        if from.as_str().len() != to.as_str().len() || to.as_str().len() != self.target.head.len() {
            return Err(Changed);
        }
        let meta = self.json(&self.endpoint(from, to))?;
        let pair = self.checked_graph(&meta, from, from, to)?;
        // The selected graph cannot contradict the graph that supplied the choices.
        if let Some(rows) = full {
            let parents: HashMap<_, _> = rows.iter().map(|c| (&c.oid, &c.parents)).collect();
            if pair
                .iter()
                .any(|c| parents.get(&c.oid).copied() != Some(&c.parents))
            {
                return Err(Changed);
            }
        }
        files::listing(&meta, from, to)?;
        Ok(meta)
    }
    pub fn patch(
        &self,
        from: &Oid,
        to: &Oid,
        full: Option<&[ScopeCommit]>,
    ) -> ScopeResult<PatchReport> {
        let meta = self.prove(from, to, full)?;
        self.verify()?;
        let bytes = self.get(&self.endpoint(from, to), ACCEPT_DIFF)?;
        let patch = files::check(&meta, &bytes)?;
        self.verify()?;
        Ok(patch)
    }
}

fn pin(row: &Value, width: usize) -> ScopeResult<Oid> {
    let value = row["sha"]
        .as_str()
        .filter(|s| s.len() == width)
        .ok_or(Incomplete)?;
    Oid::parse(value).map_err(|_| Incomplete)
}

fn graph(meta: &Value, tip: &Oid, base: &Oid, head: &Oid) -> ScopeResult<Vec<ScopeCommit>> {
    let width = head.as_str().len();
    if pin(&meta["base_commit"], width)? != *tip
        || meta
            .get("head_commit")
            .is_some_and(|v| pin(v, width).as_ref() != Ok(head))
    {
        return Err(Changed);
    }
    if pin(&meta["merge_base_commit"], width)? != *base {
        return Err(NotAncestor);
    }
    if tip == base && meta["base_commit"]["parents"] != meta["merge_base_commit"]["parents"] {
        return Err(Incomplete);
    }
    let rows = meta["commits"].as_array().ok_or(Incomplete)?;
    let ahead = rows.len() as u64;
    let behind = meta["behind_by"].as_u64().ok_or(Incomplete)?;
    let status = match (tip == base, base == head) {
        (true, true) => "identical",
        (true, false) => "ahead",
        (false, true) => "behind",
        (false, false) => "diverged",
    };
    if rows.len() > 250
        || meta["truncated"] == true
        || meta["total_commits"] != ahead
        || meta["ahead_by"] != ahead
        || (behind == 0) != (tip == base)
        || meta["status"] != status
        || (ahead == 0) != (base == head)
        || (tip == head && base != head)
    {
        return Err(Incomplete);
    }
    let mut commits = Vec::new();
    let mut indices = HashMap::new();
    for row in rows {
        let oid = pin(row, width)?;
        let parents = row["parents"]
            .as_array()
            .filter(|p| !p.is_empty() && p.len() <= 32)
            .ok_or(Incomplete)?
            .iter()
            .map(|p| pin(p, width))
            .collect::<ScopeResult<Vec<_>>>()?;
        if oid == *base
            || oid == *tip
            || indices.insert(oid.clone(), commits.len()).is_some()
            || parents.iter().collect::<HashSet<_>>().len() != parents.len()
        {
            return Err(Incomplete);
        }
        let message = row["commit"]["message"].as_str().ok_or(Incomplete)?;
        commits.push(ScopeCommit {
            oid,
            subject: message
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(512)
                .collect(),
            parents,
        });
    }
    // Walk back from the exact head. A merge can also have parents excluded by
    // the base; they cannot prove ancestry or become selectable endpoints.
    let mut reachable = HashSet::from([head]);
    for (i, node) in commits.iter().enumerate().rev() {
        if !reachable.contains(&node.oid) {
            return Err(Incomplete);
        }
        for parent in &node.parents {
            if indices.get(parent).is_some_and(|j| *j >= i) || (tip != base && parent == tip) {
                return Err(Incomplete);
            }
            reachable.insert(parent);
        }
    }
    if let Some(parents) = meta["merge_base_commit"]["parents"].as_array() {
        for parent in parents {
            let oid = pin(parent, width)?;
            if oid == *base || indices.contains_key(&oid) {
                return Err(Incomplete);
            }
        }
    }
    if !reachable.contains(base) {
        return Err(Incomplete);
    }
    Ok(commits)
}
