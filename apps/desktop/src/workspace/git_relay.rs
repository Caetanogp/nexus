//! A [`GitCall`] on the machine a session runs on: a server or a cloud machine takes the same `wb_*` git commands as
//! this computer's workbench (`nexus_workbench::api`), with the same arguments. The pull request form uses it, so
//! "Push changes" commits and pushes in the machine's worktree, with the machine's own git and GitHub sign-in.

use futures::FutureExt;
use futures::future::BoxFuture;
use serde_json::{Value, json};

use super::super::git_panel::{GitAnswer, GitCall};
use crate::workspace::runs::Runs;

/// What a relayed command answers, by the call that asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Git,
    Opened,
    Pulled,
}

impl GitCall {
    /// The workbench command and its arguments for session `thread`'s folder, or `repo` inside it.
    fn wire(&self, thread: &str, repo: Option<&str>) -> (&'static str, Value, Answer) {
        match self {
            GitCall::State => ("wb_git_state", json!({ "threadId": thread, "repo": repo }), Answer::Git),
            GitCall::Fetch => ("wb_git_fetch", json!({ "threadId": thread, "repo": repo }), Answer::Git),
            GitCall::Commit { message, push } => (
                "wb_commit",
                json!({ "threadId": thread, "repo": repo, "message": message, "push": push }),
                Answer::Git,
            ),
            GitCall::PullRequest { title, body, footer } => (
                "wb_pull_request",
                json!({ "threadId": thread, "title": title, "body": body, "footer": footer }),
                Answer::Opened,
            ),
            GitCall::Switch { branch } => (
                "wb_switch_branch",
                json!({ "threadId": thread, "repo": repo, "branch": branch }),
                Answer::Git,
            ),
            GitCall::Create { branch } => (
                "wb_branch_create",
                json!({ "threadId": thread, "repo": repo, "branch": branch }),
                Answer::Git,
            ),
            GitCall::Pull { rebase } => (
                "wb_git_pull",
                json!({ "threadId": thread, "repo": repo, "rebase": rebase }),
                Answer::Pulled,
            ),
        }
    }

    /// Ask session `thread`'s folder, or `repo` inside it, wherever the session runs: this computer's runner, or its
    /// machine. A machine's command has no time limit, since a sleeping cloud machine wakes first.
    pub(in crate::workspace) fn send_on(
        self,
        runs: &Runs,
        thread: String,
        repo: Option<String>,
    ) -> BoxFuture<'static, Result<GitAnswer, String>> {
        let answer = match runs {
            Runs::Here(runner) => self.send(runner, thread, repo),
            Runs::There(_) => {
                let (name, args, kind) = self.wire(&thread, repo.as_deref());
                let read = runs.call_unbounded(name, args);
                return async move {
                    let value = read
                        .await
                        .unwrap_or_else(|_| Err("The machine's answer was lost.".into()))?;
                    answer_of(kind, value)
                }
                .boxed();
            }
        };
        async move { answer.await.unwrap_or_else(|_| Err("It was cancelled.".into())) }.boxed()
    }
}

/// A relayed command's answer as the runner's would be.
fn answer_of(kind: Answer, value: Value) -> Result<GitAnswer, String> {
    let read = |error: serde_json::Error| format!("The machine's answer could not be read: {error}");
    match kind {
        Answer::Git => serde_json::from_value(value).map(GitAnswer::Git).map_err(read),
        Answer::Opened => Ok(GitAnswer::Opened),
        Answer::Pulled => serde_json::from_value(value).map(GitAnswer::Pulled).map_err(read),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pull_request_form_sends_the_workbenchs_own_command_and_arguments() {
        let footer = nexus_workbench::attribution::PrFooter {
            text: "Made with Nexus".into(),
            own_repos_only: true,
        };
        let call = GitCall::PullRequest {
            title: "Add the meter".into(),
            body: "Why".into(),
            footer: Some(footer),
        };
        let (name, args, kind) = call.wire("t1", None);
        assert_eq!(name, "wb_pull_request");
        assert_eq!(kind, Answer::Opened);
        assert_eq!(args["threadId"], "t1");
        assert_eq!(args["title"], "Add the meter");
        assert_eq!(args["body"], "Why");
        assert_eq!(args["footer"]["text"], "Made with Nexus");
        let (name, args, kind) = GitCall::State.wire("t1", Some("inner"));
        assert_eq!((name, kind), ("wb_git_state", Answer::Git));
        assert_eq!(args, json!({ "threadId": "t1", "repo": "inner" }));
    }

    #[test]
    fn a_push_and_a_pull_carry_their_switches() {
        let (name, args, _) = GitCall::Commit {
            message: String::new(),
            push: true,
        }
        .wire("t1", None);
        assert_eq!(name, "wb_commit");
        assert_eq!(args["push"], true);
        let (name, args, kind) = GitCall::Pull { rebase: true }.wire("t1", None);
        assert_eq!((name, kind), ("wb_git_pull", Answer::Pulled));
        assert_eq!(args["rebase"], true);
    }

    #[test]
    fn an_opened_pull_request_needs_no_answer_and_a_bad_state_says_so() {
        assert!(matches!(answer_of(Answer::Opened, Value::Null), Ok(GitAnswer::Opened)));
        let error = answer_of(Answer::Git, json!("nonsense"))
            .err()
            .expect("not a git state");
        assert!(error.starts_with("The machine's answer could not be read"), "{error}");
    }
}
