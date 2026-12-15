//! The branches a session's agent pushed from its shell. `git push` names the remote (`To <url>`) and each branch it
//! updated (`* [new branch] feat -> feat`, `a1b2c3d..e4f5g6h feat -> feat`), and GitHub adds a hint with the branch's
//! new pull request page (`remote: … /pull/new/feat`). The session saves each branch in its store
//! (`Workbench::remember_pushed`), so the pull request watch can look up the pull request opened from it later, even
//! when the URL that opened it was never shown to the session (a script, an output nobody read).
//!
//! The command's words are checked by created_pulls.rs, which reads the same tool results.

use serde::{Deserialize, Serialize};

/// A branch pushed to a repository: `github.com`, `o/r`, `feat`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushedBranch {
    pub host: String,
    pub repository: String,
    pub branch: String,
}

impl PushedBranch {
    /// The repository as `gh --repo` takes it: `github.com/o/r`.
    pub fn repo_arg(&self) -> String {
        format!("{}/{}", self.host, self.repository)
    }
}

/// A pushed branch and when it was first pushed (ms since the epoch), as `wb_pushed_branches` answers it: the pull
/// request watch on another computer reads a machine session's branches this way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pushed {
    #[serde(flatten)]
    pub branch: PushedBranch,
    pub at: i64,
}

impl Pushed {
    /// The answer's branches as the store keeps them.
    pub fn pairs(list: Vec<Pushed>) -> Vec<(PushedBranch, i64)> {
        list.into_iter().map(|pushed| (pushed.branch, pushed.at)).collect()
    }
}

/// The branches `git push` printed that it pushed: each ref line under a `To` line, and each pull request hint.
pub fn pushed_in(output: &str) -> Vec<PushedBranch> {
    let mut found: Vec<PushedBranch> = Vec::new();
    let mut remote: Option<(String, String)> = None;
    let mut add = |branch: PushedBranch| {
        if !found.contains(&branch) {
            found.push(branch);
        }
    };
    for line in output.lines() {
        let line = line.trim();
        if let Some(url) = line.strip_prefix("To ") {
            remote = repository_of(url.trim());
            continue;
        }
        if let Some(hint) = line.strip_prefix("remote:") {
            if let Some(branch) = new_pull_hint(hint.trim()) {
                add(branch);
            }
            continue;
        }
        if let (Some((host, repository)), Some(branch)) = (&remote, pushed_ref(line)) {
            add(PushedBranch {
                host: host.clone(),
                repository: repository.clone(),
                branch,
            });
        }
    }
    found
}

/// The host and `owner/repo` of a remote URL: `https://github.com/o/r.git`, `git@github.com:o/r.git`,
/// `ssh://git@github.com:22/o/r`. None for a local path, or a path with no owner and repository.
pub fn repository_of(url: &str) -> Option<(String, String)> {
    let (host, path) = if let Some(rest) = ["https://", "http://", "ssh://", "git://"]
        .iter()
        .find_map(|scheme| url.strip_prefix(scheme))
    {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next().unwrap_or(authority);
        (host.split(':').next().unwrap_or(host), path)
    } else {
        // scp-like: `[user@]host:path`, never a Windows drive or a local path.
        let (authority, path) = url.split_once(':')?;
        if authority.contains('/') || authority.len() < 2 {
            return None;
        }
        (authority.rsplit('@').next().unwrap_or(authority), path)
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<&str> = path.split('/').collect();
    if host.is_empty() || parts.len() != 2 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    Some((host.to_ascii_lowercase(), path.to_string()))
}

/// The branch a ref line of `git push` updated: `* [new branch] a -> b`, `a1..b2 a -> b`, `+ a1...b2 a -> b (forced
/// update)`. None for a rejected, deleted or up-to-date ref, and for a tag.
fn pushed_ref(line: &str) -> Option<String> {
    let rest = line.strip_prefix(['*', '+']).map(str::trim_start).unwrap_or(line);
    let rest = match rest.strip_prefix("[new branch]") {
        Some(rest) => rest,
        None => {
            let (summary, rest) = rest.split_once(char::is_whitespace)?;
            let (from, to) = summary.split_once("..")?;
            let to = to.strip_prefix('.').unwrap_or(to);
            let hex = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit());
            if !hex(from) || !hex(to) {
                return None;
            }
            rest
        }
    };
    let (_, target) = rest.split_once(" -> ")?;
    let branch = target.split_whitespace().next()?;
    let branch = branch.strip_prefix("refs/heads/").unwrap_or(branch);
    (!branch.is_empty() && !branch.starts_with("refs/")).then(|| branch.to_string())
}

/// GitHub's hint after a push: `https://github.com/o/r/pull/new/feat`.
fn new_pull_hint(text: &str) -> Option<PushedBranch> {
    let rest = text.strip_prefix("https://")?;
    if rest.contains(char::is_whitespace) {
        return None;
    }
    let (repository, branch) = rest.split_once("/pull/new/")?;
    let (host, repository) = repository.split_once('/')?;
    let parts: Vec<&str> = repository.split('/').collect();
    if parts.len() != 2 || parts.iter().any(|part| part.is_empty()) || branch.is_empty() {
        return None;
    }
    Some(PushedBranch {
        host: host.to_ascii_lowercase(),
        repository: repository.to_string(),
        branch: branch.to_string(),
    })
}

#[cfg(test)]
#[path = "pushed_branches_tests.rs"]
mod tests;
