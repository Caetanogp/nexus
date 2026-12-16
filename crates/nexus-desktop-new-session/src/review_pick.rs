//! New session's "Review a pull request": whether it is picked, the pull request, the picker's search and list, and
//! what a search shows. The app's `workspace/review_pick.rs` reads the list and draws the menu.

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use nexus_workbench::git::PullRequestInfo;
use nexus_workbench::pull_link::pull_number;

/// The review choice of the form: whether it is picked, the pull request, and the picker's search and list.
#[derive(Default)]
pub struct ReviewPick {
    /// "Review a pull request" is the workspace.
    pub on: bool,
    /// The pull request to check out, once picked.
    pub number: Option<u64>,
    /// The search field, made when the menu first opens, and its listener.
    pub input: Option<(Entity<InputState>, Subscription)>,
    /// The words typed in the search.
    pub query: String,
    /// The open pull requests of `project`; None while they are read.
    pub pulls: Option<Result<Vec<PullRequestInfo>, String>>,
    /// The project the list is for.
    pub project: Option<String>,
    /// The list being read.
    pub read: Option<Task<()>>,
}

impl ReviewPick {
    /// Back to no review: another project, or the folder or a worktree picked.
    pub fn clear(&mut self) {
        self.on = false;
        self.number = None;
    }
}

/// What the list shows for `query`: the number typed or pasted (None for a link to another repository), whether that
/// is why it is None, and the pull requests that match. The repository comes from the project remotes, independent of the list.
pub fn matches<'a>(
    pulls: &'a [PullRequestInfo],
    query: &str,
    repo: Option<&str>,
) -> (Option<u64>, bool, Vec<&'a PullRequestInfo>) {
    let bare = query
        .trim()
        .trim_start_matches(['#', '!'])
        .bytes()
        .all(|byte| byte.is_ascii_digit());
    let typed = if repo.is_none() && !bare {
        None
    } else {
        pull_number(query, repo)
    };
    let other_repo = typed.is_none() && pull_number(query, None).is_some();
    let words = query.trim().to_lowercase();
    let shown = pulls
        .iter()
        .filter(|pull| {
            words.is_empty()
                || typed == Some(pull.number)
                || format!("{} {} {}", pull.title, pull.author, pull.head)
                    .to_lowercase()
                    .contains(&words)
        })
        .collect();
    (typed, other_repo, shown)
}

#[cfg(test)]
mod tests {
    use super::matches;
    use nexus_workbench::git::PullRequestInfo;

    fn pull(number: u64, title: &str) -> PullRequestInfo {
        PullRequestInfo {
            number,
            title: title.into(),
            url: format!("https://github.com/acme/nexus/pull/{number}"),
            author: "ana".into(),
            head: format!("ana/branch-{number}"),
            base: "main".into(),
            host: Default::default(),
        }
    }

    #[test]
    fn empty_or_failed_lists_cannot_accept_another_repositories_link() {
        let (typed, other, _) = matches(&[], "https://github.com/other/repo/pull/42", Some("acme/nexus"));
        assert_eq!((typed, other), (None, true));
        let (typed, other, _) = matches(&[], "https://github.com/acme/nexus/pull/42", None);
        assert_eq!((typed, other), (None, true));
        assert_eq!(matches(&[], "#42", None).0, Some(42));
        assert_eq!(
            matches(&[], "https://github.com/acme/nexus/pull/42", Some("acme/nexus")).0,
            Some(42)
        );
    }

    #[test]
    fn the_list_matches_words_numbers_and_this_repositorys_links() {
        let pulls = [pull(7, "Fix the retry"), pull(12, "Add a filter")];
        let numbers = |query| {
            let (typed, other, shown) = matches(&pulls, query, Some("acme/nexus"));
            (typed, other, shown.iter().map(|pull| pull.number).collect::<Vec<_>>())
        };
        assert_eq!(numbers(""), (None, false, vec![7, 12]));
        assert_eq!(numbers("RETRY"), (None, false, vec![7]));
        assert_eq!(numbers("branch-12"), (None, false, vec![12]));
        assert_eq!(numbers("#12"), (Some(12), false, vec![12]));
        assert_eq!(numbers("99"), (Some(99), false, vec![]));
        assert_eq!(
            numbers("https://github.com/acme/nexus/pull/7"),
            (Some(7), false, vec![7])
        );
        assert_eq!(numbers("https://github.com/other/repo/pull/7"), (None, true, vec![]));
    }
}
