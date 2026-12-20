//! Deleting the sessions picked in the sidebar's select mode, once the person confirmed (`sidebar_select.rs`).
//!
//! The confirmation is the only question. Each local session goes through the runner with `discardUncommitted`, so a
//! dirty worktree does not ask again; each cloud session goes with its machine, forced past commits on no remote. The
//! answers come back as one notice for the batch, and only the rows whose delete failed come back.
//!
//! The calls and the rules live here; `Workspace::delete_confirmed` (`session_menu.rs`) runs them. A row's own Delete
//! there still asks about uncommitted changes: nobody confirmed those yet.

use futures::FutureExt as _;
use futures::channel::oneshot;
use futures::future::{self, BoxFuture};
use nexus_task::SpawnBoxed;

use super::row_exit;
use super::runs::Runs;
use crate::machines::NOT_HERE;

/// What a delete says when its answer never came.
const LOST: &str = "The command's answer was lost.";

/// How the host's answer starts when the session went but something stayed (`delete_thread_and_attachments`).
const DELETED_PREFIX: &str = "The session is deleted. ";

/// One session's delete, as it answered.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Deleted {
    pub id: String,
    pub title: String,
    /// A cloud session's machine, which has its rows (`cloud_ending.rs`).
    pub machine: Option<String>,
    /// Ok(None): it all went. Ok(Some): it went, and this stayed. Err: it stayed, and why.
    pub answer: Result<Option<String>, String>,
}

/// The confirmation's lines under its title: what goes, with the cloud machines of `machines` sessions, then how many
/// worktrees go with it (None: no worktree).
pub(super) fn confirm_lines(count: usize, worktrees: usize, machines: usize) -> (String, Option<String>) {
    let what = match (count, machines) {
        (1, 0) => "The session and its history go away for everyone.".to_string(),
        (1, _) => "The session, its history and its cloud machine go away for everyone.".to_string(),
        (_, 0) => "The sessions and their history go away for everyone.".to_string(),
        (_, 1) => "The sessions, their history and 1 cloud machine go away for everyone.".to_string(),
        (_, n) => format!("The sessions, their history and {n} cloud machines go away for everyone."),
    };
    let worktrees = match worktrees {
        0 => None,
        1 if count == 1 => Some("Its worktree is removed too, with any uncommitted changes.".to_string()),
        1 => Some("1 worktree is removed too, with any uncommitted changes.".to_string()),
        n => Some(format!("{n} worktrees are removed too, with any uncommitted changes.")),
    };
    (format!("{what} Branches and pull requests stay on GitHub."), worktrees)
}

/// The one notice for a batch, and whether anything failed.
pub(super) fn batch_notice(done: &[Deleted]) -> (String, bool) {
    let failed: Vec<&Deleted> = done.iter().filter(|d| d.answer.is_err()).collect();
    if let [only] = done {
        let text = match &only.answer {
            Ok(None) => row_exit::deleted_text(&only.title),
            Ok(Some(left)) => left.clone(),
            Err(error) => row_exit::delete_failed_text(&only.title, error),
        };
        return (text, !failed.is_empty());
    }
    let (total, gone) = (done.len(), done.len() - failed.len());
    let reasons = failed
        .iter()
        .map(|d| {
            format!(
                "\u{201c}{}\u{201d} ({})",
                d.title,
                d.answer.as_ref().err().map_or("", String::as_str)
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let mut text = if failed.is_empty() {
        format!("Deleted {total} sessions.")
    } else if gone == 0 {
        format!("Couldn\u{2019}t delete {total} sessions: {reasons}.")
    } else {
        format!("Deleted {gone} of {total} sessions. Couldn\u{2019}t delete {reasons}.")
    };
    for d in done {
        if let Ok(Some(left)) = &d.answer {
            let left = left.strip_prefix(DELETED_PREFIX).unwrap_or(left);
            text.push_str(&format!(" \u{201c}{}\u{201d}: {left}", d.title));
        }
    }
    (text, !failed.is_empty())
}

/// The rows to bring back: the local sessions whose delete failed. A cloud one's come back with its machine.
pub(super) fn brought_back(done: &[Deleted]) -> Vec<String> {
    done.iter()
        .filter(|d| d.answer.is_err() && d.machine.is_none())
        .map(|d| d.id.clone())
        .collect()
}

/// The runner's arguments for a confirmed delete: discard what the worktree holds, and do not ask.
pub(super) fn confirmed_args(id: &str) -> serde_json::Value {
    serde_json::json!({
        "threadId": id,
        "discardUncommitted": true,
        "offerDiscardUncommitted": false,
    })
}

/// A delete on its way: what [`Deleted::answer`] will hold.
pub(super) type Answer = BoxFuture<'static, Result<Option<String>, String>>;

/// The runner's answer to a confirmed delete (`wb_thread_delete`), as a [`Deleted::answer`].
pub(super) fn runner_delete(runs: &Runs, id: &str) -> Answer {
    runs.call("wb_thread_delete", confirmed_args(id))
        .map(|answer| match answer {
            Ok(Ok(value)) => Ok(value.as_str().map(str::to_owned)),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(LOST.to_string()),
        })
        .boxed()
}

/// Waits for every delete of a batch, in its order.
pub(super) async fn answered(mut done: Vec<Deleted>, answers: Vec<Answer>) -> Vec<Deleted> {
    for (deleted, answer) in done.iter_mut().zip(future::join_all(answers).await) {
        deleted.answer = answer;
    }
    done
}

/// Deletes the cloud machine `machine` with its session, forced past commits on no remote: the person confirmed.
/// It waits `wait` first, for the row to fold.
pub(super) fn cloud_delete(machine: String, wait: std::time::Duration) -> Answer {
    let Some(cloud) = crate::cloud::get() else {
        return future::ready(Err(NOT_HERE.to_string())).boxed();
    };
    let (answer, answered) = oneshot::channel();
    crate::code_run::runtime().spawn_boxed(async move {
        tokio::time::sleep(wait).await;
        let machines = crate::machines::get();
        let _ = answer
            .send(crate::cloud::end_session(&machines, &cloud, &machine, crate::cloud::words::End::Delete, true).await);
    });
    async move {
        match answered.await {
            Ok(Ok(crate::cloud::Ended::Gone)) => Ok(None),
            Ok(Ok(crate::cloud::Ended::Unpushed(_))) => Err("its machine still holds unpushed commits".to_string()),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(LOST.to_string()),
        }
    }
    .boxed()
}

#[cfg(test)]
#[path = "bulk_delete_tests.rs"]
mod tests;
