//! The agent's tools that change which pull requests its session has: `list_pull_requests`, `attach_pull_requests`
//! and `detach_pull_requests` (nexus-workbench's `app_tools`). One session may work on a pull request another session
//! opened. Attaching saves the link on the session where it runs (nexus-workbench's `session_pulls.rs`), so the
//! sidebar and the top bar show it and the watch reads it. Detaching takes the link off, and keeps it in the session's
//! `AutoWake::detached`: the watch then neither reads it nor saves it again when it finds it on the session's branch.
//! Nothing changes on GitHub or GitLab.

use nexus_workbench::app_tools::{MAX_PULLS_PER_CALL, PULL_WATCH_TOOL_NAMES};
use serde_json::{Value, json};

use super::{
    AutoWake, NOT_LOCAL, PullRequestStatus, PullWatch, Shell, auto_wake, change, edit_wake, focus, linked, read_target,
    registry, target, thread, upsert, watchable,
};
use crate::pull_request;

const LIST: &str = PULL_WATCH_TOOL_NAMES[2];
const ATTACH: &str = PULL_WATCH_TOOL_NAMES[3];
const DETACH: &str = PULL_WATCH_TOOL_NAMES[4];

const REVIEW: &str = "This session reviews someone else's pull request. Its pull requests can't change.";

/// Whether `name` is one of this module's tools.
pub(super) fn handles(name: &str) -> bool {
    [LIST, ATTACH, DETACH].contains(&name)
}

/// The answer to a call of one of this module's tools.
pub(super) async fn answer(shell: &impl Shell, thread_id: &str, name: &str, args: &Value) -> Result<String, String> {
    match name {
        LIST => list(shell, thread_id),
        ATTACH => attach(shell, thread_id, args).await,
        _ => detach(shell, thread_id, args).await,
    }
}

/// The pull requests a call names, each as `watch_pull_request` takes one: a URL, or a number.
fn named(args: &Value) -> Result<Vec<String>, String> {
    let items = args["pull_requests"]
        .as_array()
        .ok_or("pull_requests must be a list of pull request URLs or numbers.")?;
    if items.is_empty() {
        return Err("Name at least one pull request in pull_requests.".into());
    }
    if items.len() > MAX_PULLS_PER_CALL {
        return Err(format!("Name at most {MAX_PULLS_PER_CALL} pull requests per call."));
    }
    let mut named: Vec<String> = Vec::new();
    for item in items {
        let args = match item {
            Value::String(text) if text.trim().starts_with("https://") => json!({ "url": text }),
            Value::String(_) | Value::Number(_) => json!({ "number": item }),
            _ => return Err("Each pull request is a URL or a number.".into()),
        };
        let one = target(&args)?.ok_or("Each pull request is a URL or a number.")?;
        if !named.contains(&one) {
            named.push(one);
        }
    }
    Ok(named)
}

fn is_url(named: &str) -> bool {
    named.starts_with("https://")
}

/// The number at the end of a pull request's URL (`…/pull/42`, `…/-/merge_requests/42`).
fn number_of(url: &str) -> Option<u64> {
    url.trim_end_matches('/').rsplit('/').next()?.parse().ok()
}

/// What the watch last read of the session's pull requests.
fn known(shell: &impl Shell, thread_id: &str) -> Vec<PullRequestStatus> {
    registry(shell)
        .and_then(|registry| registry.states.get(thread_id).map(|state| state.pulls.clone()))
        .unwrap_or_default()
}

/// One pull request in words: `#42 "Title" (open) https://…`, or the URL alone before a read.
fn line(url: &str, known: &[PullRequestStatus]) -> String {
    match known.iter().find(|status| status.url == url) {
        Some(status) => {
            let state = if status.draft && status.state == "OPEN" {
                "draft".to_string()
            } else {
                status.state.to_lowercase()
            };
            format!(
                "{} \u{201c}{}\u{201d} ({state}) {url}",
                status.host.reference(status.number),
                status.title
            )
        }
        None => format!("{url} (not read yet)"),
    }
}

/// `list_pull_requests`' answer: the attached ones, the branch's when the session has not saved it, and the detached.
fn list_text(saved: &[&str], known: &[PullRequestStatus], detached: &[String], review: Option<&str>) -> String {
    if let Some(review) = review {
        return format!("This session reviews {review}. Its pull requests can't change.");
    }
    let mut said = Vec::new();
    if saved.is_empty() {
        said.push("No pull requests are attached to this session.".to_string());
    } else {
        said.push("Attached to this session:".to_string());
        said.extend(saved.iter().map(|url| format!("- {}", line(url, known))));
    }
    let unsaved: Vec<&PullRequestStatus> = known
        .iter()
        .filter(|status| !saved.contains(&status.url.as_str()) && !detached.contains(&status.url))
        .collect();
    if !unsaved.is_empty() {
        said.push("Found on this session's branch, shown too:".to_string());
        said.extend(unsaved.iter().map(|status| format!("- {}", line(&status.url, known))));
    }
    if !detached.is_empty() {
        said.push("Detached (attach one again to undo):".to_string());
        said.extend(detached.iter().map(|url| format!("- {url}")));
    }
    said.join("\n")
}

fn list(shell: &impl Shell, thread_id: &str) -> Result<String, String> {
    let session = thread(shell, thread_id).ok_or(NOT_LOCAL)?;
    let review = session
        .worktree
        .as_ref()
        .and_then(|worktree| worktree.review.as_ref())
        .map(|review| review.url.as_str());
    let detached = auto_wake(shell, thread_id).detached;
    Ok(list_text(&session.pulls(), &known(shell, thread_id), &detached, review))
}

fn reviews(session: &nexus_workbench::event::ThreadSummary) -> bool {
    session
        .worktree
        .as_ref()
        .is_some_and(|worktree| worktree.review.is_some())
}

/// Takes `urls` off the session's detached list: attached again, the watch reads them.
fn reattach(entry: &mut AutoWake, urls: &[String]) {
    entry.detached.retain(|url| !urls.contains(url));
}

/// Puts `urls` on the session's detached list, once each. An agent's watch on one of them ends.
fn detach_in(entry: &mut AutoWake, urls: &[String]) {
    for url in urls {
        if !entry.detached.contains(url) {
            entry.detached.push(url.clone());
        }
    }
    let watched = entry.target.as_deref().is_some_and(|target| {
        urls.iter()
            .any(|url| url == target || number_of(url).is_some_and(|number| number.to_string() == target))
    });
    if watched {
        entry.target = None;
        entry.agent = false;
    }
}

/// `attach_pull_requests`: reads each one to learn its URL and state, saves the ones found, and starts the watch.
async fn attach(shell: &impl Shell, thread_id: &str, args: &Value) -> Result<String, String> {
    let named = named(args)?;
    let session = thread(shell, thread_id).ok_or(NOT_LOCAL)?;
    if reviews(&session) {
        return Err(REVIEW.into());
    }
    let mut urls: Vec<String> = Vec::new();
    let mut reads: Vec<PullRequestStatus> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    let mut unread = false;
    for one in named {
        match read_target(shell, thread_id, Some(&one)).await {
            Ok(status) => {
                if !urls.contains(&status.url) {
                    urls.push(status.url.clone());
                }
                reads.push(status);
            }
            // Without gh (or glab) a URL is still saved: the watch reads it once the CLI is there.
            Err(error) if is_url(&one) && pull_request::is_unavailable(&error) => {
                unread = true;
                if !urls.contains(&one) {
                    urls.push(one);
                }
            }
            Err(error) => refused.push(format!("- {one}: {error}")),
        }
    }
    if urls.is_empty() {
        return Err(format!("No pull request was attached.\n{}", refused.join("\n")));
    }
    shell.attach_pull_requests(thread_id, &urls).await?;
    if auto_wake(shell, thread_id)
        .detached
        .iter()
        .any(|url| urls.contains(url))
    {
        edit_wake(shell, thread_id, |entry| reattach(entry, &urls))?;
    }
    change(shell, thread_id, |state| {
        for status in &reads {
            upsert(&mut state.pulls, status);
        }
        focus(state);
    });
    if watchable(&session) {
        // The watch reads them now, and from then on with the session's others.
        linked(shell, thread_id);
    }
    let known = known(shell, thread_id);
    let mut said = vec![format!(
        "Attached {} to this session. The app shows and watches {}:",
        count(urls.len()),
        if urls.len() == 1 { "it" } else { "them" }
    )];
    said.extend(urls.iter().map(|url| format!("- {}", line(url, &known))));
    if unread {
        said.push(
            "The GitHub CLI (gh), or the GitLab CLI (glab), is missing here, so some were not read. The watch reads \
             them once it is installed."
                .into(),
        );
    }
    if !refused.is_empty() {
        said.push("Not attached:".into());
        said.extend(refused);
    }
    Ok(said.join("\n"))
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 pull request".into()
    } else {
        format!("{n} pull requests")
    }
}

/// The URL a `detach_pull_requests` call means: a URL as given, or the session's one pull request with that number.
fn resolve_saved(one: &str, candidates: &[&str]) -> Result<String, String> {
    if is_url(one) {
        return Ok(one.to_string());
    }
    let number: u64 = one.parse().map_err(|_| format!("{one} is not a pull request."))?;
    let matches: Vec<&str> = candidates
        .iter()
        .copied()
        .filter(|url| number_of(url) == Some(number))
        .collect();
    match matches.as_slice() {
        [url] => Ok(url.to_string()),
        [] => Err(format!(
            "No pull request numbered {number} is attached to this session."
        )),
        _ => Err(format!(
            "More than one attached pull request is numbered {number}. Give its URL: {}",
            matches.join(", ")
        )),
    }
}

/// `detach_pull_requests`: takes each one off the session and keeps it off.
async fn detach(shell: &impl Shell, thread_id: &str, args: &Value) -> Result<String, String> {
    let named = named(args)?;
    let session = thread(shell, thread_id).ok_or(NOT_LOCAL)?;
    if reviews(&session) {
        return Err(REVIEW.into());
    }
    let known = known(shell, thread_id);
    let saved = session.pulls();
    let mut candidates: Vec<&str> = saved.clone();
    candidates.extend(
        known
            .iter()
            .map(|status| status.url.as_str())
            .filter(|url| !saved.contains(url)),
    );
    let mut urls: Vec<String> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for one in named {
        match resolve_saved(&one, &candidates) {
            Ok(url) if candidates.contains(&url.as_str()) => {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
            Ok(url) => refused.push(format!("- {url}: not attached to this session.")),
            Err(error) => refused.push(format!("- {error}")),
        }
    }
    if urls.is_empty() {
        return Err(format!("No pull request was detached.\n{}", refused.join("\n")));
    }
    let lines: Vec<String> = urls.iter().map(|url| format!("- {}", line(url, &known))).collect();
    shell.detach_pull_requests(thread_id, &urls).await?;
    edit_wake(shell, thread_id, |entry| detach_in(entry, &urls))?;
    change(shell, thread_id, |state| drop_from(state, &urls));
    let mut said = vec![format!(
        "Detached {} from this session. The app no longer shows or watches {} here, and nothing changed on the \
         host:",
        count(urls.len()),
        if urls.len() == 1 { "it" } else { "them" }
    )];
    said.extend(lines);
    if !refused.is_empty() {
        said.push("Not detached:".into());
        said.extend(refused);
    }
    Ok(said.join("\n"))
}

/// What the windows show of the session, without `urls`.
fn drop_from(state: &mut PullWatch, urls: &[String]) {
    super::forget(state, urls);
    focus(state);
    if state.pulls.is_empty() {
        state.needs_you = false;
    }
}

#[cfg(test)]
#[path = "session_tools_tests.rs"]
mod tests;
