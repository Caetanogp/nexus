//! Helpers for the review-session tests: a bare origin that serves pull request 17, and a review session on it.

use std::path::Path;

use nexus_workbench::event::{PermissionMode, ThreadSummary};
use nexus_workbench::{Config, Limits, NewReview, NewWorktree};

use super::{Setup, git, new_root, root, setup_with};

pub const PROJECT_FOLDER_TEXT: &str = "Instructions from the project folder.";
pub const PULL_REQUEST_TEXT: &str = "Instructions from the pull request.";

/// A workbench that makes review worktrees, with cross-project starts on or off.
pub fn setup_reviews(name: &str, limits: Limits, cross_project: bool) -> Setup {
    setup_with(name, limits, true, |config| {
        let fixture = config
            .worktrees
            .as_deref()
            .and_then(Path::parent)
            .expect("fixture root")
            .to_path_buf();
        Config {
            reviews: Some(fixture.join("reviews")),
            cross_project_on: cross_project,
            ..config
        }
    })
}

fn path(path: &Path) -> &str {
    path.to_str().expect("UTF-8 path")
}

/// A root review session on pull request 17 of `project_id`, in `mode`. The pull request adds a `CLAUDE.md`, and the
/// project folder's own `CLAUDE.md` says something else. The base branch is `release`.
pub async fn review_session(s: &Setup, project_id: &str, mode: PermissionMode) -> ThreadSummary {
    let project = s.workbench.project(project_id).expect("review project");
    let repo = Path::new(&project.path);
    let origin = s.root.join("origin.git");
    git(repo, &["branch", "release"]);
    git(repo, &["switch", "--quiet", "-c", "pr-author"]);
    std::fs::write(repo.join("CLAUDE.md"), PULL_REQUEST_TEXT).expect("write pull request instructions");
    git(repo, &["add", "CLAUDE.md"]);
    git(repo, &["commit", "--quiet", "-m", "Add pull request instructions"]);
    git(repo, &["switch", "--quiet", "main"]);
    std::fs::write(repo.join("CLAUDE.md"), PROJECT_FOLDER_TEXT).expect("write project instructions");
    git(&s.root, &["clone", "--bare", "--quiet", &project.path, path(&origin)]);
    git(&origin, &["update-ref", "refs/pull/17/head", "refs/heads/pr-author"]);
    git(repo, &["remote", "add", "origin", path(&origin)]);
    let mut new = new_root(project_id, "Review this change");
    new.permission_mode = mode;
    new.worktree = Some(NewWorktree {
        review: Some(NewReview {
            number: 17,
            url: "https://github.com/example/repository/pull/17".into(),
            base: "release".into(),
            tool_path: std::env::var("PATH").unwrap_or_default(),
            commit: None,
        }),
        ..Default::default()
    });
    root(s, new).await
}

/// The author pushes another commit to pull request 17 on the origin.
pub fn author_pushes(s: &Setup) {
    let work = s.root.join("author");
    let origin = s.root.join("origin.git");
    git(&s.root, &["clone", "--quiet", path(&origin), path(&work)]);
    git(&work, &["fetch", "--quiet", "origin", "refs/pull/17/head:pushed"]);
    git(&work, &["switch", "--quiet", "pushed"]);
    std::fs::write(work.join("pushed.txt"), "A later commit.").expect("write pushed file");
    git(&work, &["add", "pushed.txt"]);
    git(&work, &["commit", "--quiet", "-m", "A later commit"]);
    git(&work, &["push", "--quiet", path(&origin), "pushed:refs/pull/17/head"]);
}
