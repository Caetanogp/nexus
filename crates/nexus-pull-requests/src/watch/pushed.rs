//! Links the pull requests opened from the branches a session's agent pushed (nexus-workbench's `pushed_branches`).
//! The session may never have seen the URL: a script ran `gh pr create`, or a background command's output went unread.
//! A session in a shared folder, or one whose agent made its own worktree elsewhere, has no branch the watch reads, so
//! this is how it gets those links.
//!
//! At a turn's end and at each watch read, each branch pushed in the last day that has no pull request found yet is
//! looked up: `gh pr list --repo host/o/r --head <branch> --state all`. A pull request links only when the signed-in
//! `gh` user opened it after the session started, and the agent did not detach it. The whole look runs under a
//! deadline, and each `gh` under its own.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use nexus_workbench::event::ThreadSummary;
use nexus_workbench::pushed_branches::PushedBranch;
use serde_json::Value;

use super::{Shell, auto_wake, registry};
use crate::pull_request::{self, GhFailure};

/// The longest a whole look takes: below the watch's read interval, so a slow GitHub never piles looks up.
const SWEEP_DEADLINE: Duration = Duration::from_secs(30);
/// The longest one `gh` takes.
const GH_DEADLINE: Duration = Duration::from_secs(7);
/// A branch pushed longer ago than this is no longer looked up.
const FRESH_MS: i64 = 24 * 60 * 60 * 1000;

/// Looks up the pull requests of the branches the session pushed, and links its own. One look per session at a time.
pub(super) async fn sweep(shell: &impl Shell, session: &ThreadSummary) {
    let claimed = registry(shell).is_some_and(|mut registry| registry.sweeping.insert(session.id.clone()));
    if !claimed {
        return;
    }
    let _ = tokio::time::timeout(SWEEP_DEADLINE, sweep_now(shell, session)).await;
    if let Some(mut registry) = registry(shell) {
        registry.sweeping.remove(&session.id);
    }
}

async fn sweep_now(shell: &impl Shell, session: &ThreadSummary) {
    let now = nexus_workbench::now_ms();
    let pending: Vec<PushedBranch> = shell
        .pushed_branches(&session.id)
        .await
        .into_iter()
        .filter(|(branch, at)| now - at < FRESH_MS && looked_up(branch))
        .map(|(branch, _)| branch)
        .filter(|branch| !done(shell, &session.id, branch))
        .collect();
    if pending.is_empty() {
        return;
    }
    let path = shell.agent_path();
    let detached = auto_wake(shell, &session.id).detached;
    for branch in pending {
        let Some(login) = login(&branch.host, &path).await else {
            // Not signed in on that host: nothing can be told apart from someone else's.
            continue;
        };
        let args = [
            "pr",
            "list",
            "--repo",
            &branch.repo_arg(),
            "--head",
            &branch.branch,
            "--state",
            "all",
            "--json",
            "url,author,createdAt",
        ];
        let Ok(listed) = gh(&path, &args).await else {
            continue;
        };
        let Ok(listed) = serde_json::from_slice::<Value>(&listed) else {
            continue;
        };
        let opened = listed.as_array().is_some_and(|list| !list.is_empty());
        let pulls = session.pulls();
        let urls: Vec<String> = own(&listed, &login, session.created_at)
            .into_iter()
            .filter(|url| !pulls.contains(&url.as_str()) && !detached.contains(url))
            .collect();
        if !urls.is_empty()
            && let Err(error) = shell.attach_pull_requests(&session.id, &urls).await
        {
            eprintln!("nexus-desktop: pull request watch: linking a pushed branch's pull request: {error}");
            continue;
        }
        // The branch has its pull request, the session's or someone else's: it is not looked up again.
        if opened && let Some(mut registry) = registry(shell) {
            registry.swept.insert(key(&session.id, &branch));
        }
    }
}

/// Whether the branch's host is looked up with `gh`: GitLab's merge requests are not.
fn looked_up(branch: &PushedBranch) -> bool {
    !branch.host.contains("gitlab")
}

fn key(thread_id: &str, branch: &PushedBranch) -> String {
    format!("{thread_id}\n{}\n{}", branch.repo_arg(), branch.branch)
}

fn done(shell: &impl Shell, thread_id: &str, branch: &PushedBranch) -> bool {
    registry(shell).is_some_and(|registry| registry.swept.contains(&key(thread_id, branch)))
}

/// The URLs in `gh pr list`'s JSON that `login` opened at or after `since` (ms since the epoch).
pub(super) fn own(listed: &Value, login: &str, since: i64) -> Vec<String> {
    listed
        .as_array()
        .into_iter()
        .flatten()
        .filter(|pull| {
            pull.pointer("/author/login")
                .and_then(Value::as_str)
                .is_some_and(|author| author.eq_ignore_ascii_case(login))
        })
        .filter(|pull| {
            pull.get("createdAt")
                .and_then(Value::as_str)
                .and_then(epoch_ms)
                .is_some_and(|created| created >= since)
        })
        .filter_map(|pull| pull.get("url").and_then(Value::as_str).map(str::to_string))
        .collect()
}

/// GitHub's UTC time, `2026-12-14T10:30:00Z`, as ms since the epoch.
pub(super) fn epoch_ms(text: &str) -> Option<i64> {
    let text = text.strip_suffix('Z')?;
    let (date, time) = text.split_once('T')?;
    let number = |part: &str| part.parse::<i64>().ok();
    let date: Vec<i64> = date.split('-').map(number).collect::<Option<_>>()?;
    let time = time.split('.').next()?;
    let time: Vec<i64> = time.split(':').map(number).collect::<Option<_>>()?;
    let ([year, month, day], [hour, minute, second]) = (date.as_slice(), time.as_slice()) else {
        return None;
    };
    if !(1..=12).contains(month) || !(1..=31).contains(day) {
        return None;
    }
    // Days from the civil date (Howard Hinnant's algorithm).
    let year = if *month <= 2 { year - 1 } else { *year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (month + if *month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_cycle - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000)
}

/// The signed-in `gh` user on `host`, asked once per run.
async fn login(host: &str, path: &str) -> Option<String> {
    static LOGINS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let logins = LOGINS.get_or_init(Mutex::default);
    if let Some(login) = logins.lock().ok()?.get(host) {
        return Some(login.clone());
    }
    let out = gh(path, &["api", "user", "--hostname", host, "--jq", ".login"])
        .await
        .ok()?;
    let login = String::from_utf8_lossy(&out).trim().to_string();
    if login.is_empty() {
        return None;
    }
    logins.lock().ok()?.insert(host.to_string(), login.clone());
    Some(login)
}

/// `gh` with `args`, by repository name: it needs no folder.
async fn gh(path: &str, args: &[&str]) -> Result<Vec<u8>, GhFailure> {
    pull_request::run(OsStr::new("gh"), &std::env::temp_dir(), path, args, GH_DEADLINE).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn github_times_read_as_epoch_ms() {
        assert_eq!(epoch_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_ms("2026-12-14T10:30:00Z"), Some(1_797_244_200_000));
        assert_eq!(epoch_ms("2024-02-29T23:59:59Z"), Some(1_709_251_199_000));
        assert_eq!(epoch_ms("2026-12-14T10:30:00.5Z"), Some(1_797_244_200_000));
        assert_eq!(epoch_ms("2026-12-14T10:30:00+01:00"), None);
        assert_eq!(epoch_ms("2026-13-01T00:00:00Z"), None);
        assert_eq!(epoch_ms("yesterday"), None);
    }

    #[test]
    fn only_the_signed_in_user_s_pull_requests_since_the_session_started_link() {
        let since = 1_797_242_400_000; // 2026-12-14T10:00:00Z
        let listed = json!([
            {"url": "https://github.com/o/r/pull/1", "author": {"login": "Me"}, "createdAt": "2026-12-14T10:05:00Z"},
            {"url": "https://github.com/o/r/pull/2", "author": {"login": "me"}, "createdAt": "2026-12-13T09:00:00Z"},
            {"url": "https://github.com/o/r/pull/3", "author": {"login": "someone"}, "createdAt": "2026-12-14T11:00:00Z"},
            {"url": "https://github.com/o/r/pull/4", "author": {"login": "me"}},
        ]);
        assert_eq!(own(&listed, "me", since), ["https://github.com/o/r/pull/1"]);
        assert!(own(&json!({"message": "Not Found"}), "me", since).is_empty());
    }

    #[test]
    fn gitlab_branches_are_not_looked_up_with_gh() {
        let branch = |host: &str| PushedBranch {
            host: host.into(),
            repository: "o/r".into(),
            branch: "feat".into(),
        };
        assert!(looked_up(&branch("github.com")));
        assert!(looked_up(&branch("github.example.com")));
        assert!(!looked_up(&branch("gitlab.com")));
    }
}
