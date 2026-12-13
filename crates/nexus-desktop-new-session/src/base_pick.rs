//! New session's "New worktree … from": the branch picked and the picker's search and list, and which branches a search
//! keeps. The app's `workspace/base_pick.rs` reads the list and draws the menu.

use gpui_kit::component::input::InputState;
use gpui_kit::*;

/// The most branches the menu shows at once; the search narrows the rest.
pub const SHOWN: usize = 60;

/// The base choice of the form: the branch picked, and the picker's search and list.
#[derive(Default)]
pub struct BasePick {
    /// The branch picked, for `project`; None: main, else the repository's default base.
    pub picked: Option<String>,
    /// The search field, made when the menu first opens, and its listener.
    pub input: Option<(Entity<InputState>, Subscription)>,
    /// The words typed in the search.
    pub query: String,
    /// What `project`'s repository can start a worktree from, default first; None while it is read.
    pub bases: Option<Result<Vec<String>, String>>,
    /// The project the list and the pick are for.
    pub project: Option<String>,
    /// The list being read.
    pub read: Option<Task<()>>,
}

impl BasePick {
    /// The branch to start from in `project`: the pick, when it was made for that project.
    pub fn for_project(&self, project: &str) -> Option<String> {
        self.picked.clone().filter(|_| self.project.as_deref() == Some(project))
    }

    /// Whether the branch search has the keys, as the test reads it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        self.input
            .as_ref()
            .is_some_and(|(input, _)| input.read(cx).focus_handle(cx).is_focused(window))
    }
}

/// The bases whose name holds every word of `query` (any case), in the list's order.
pub fn matches<'a>(bases: &'a [String], query: &str) -> Vec<&'a String> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    bases
        .iter()
        .filter(|base| {
            let name = base.to_lowercase();
            words.iter().all(|word| name.contains(word))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn every_word_narrows_the_bases_in_order() {
        let bases: Vec<String> = ["origin/main", "main", "ada/worktrees", "origin/ada/fix"]
            .map(String::from)
            .to_vec();
        assert_eq!(matches(&bases, "").len(), 4);
        assert_eq!(matches(&bases, "ADA"), [&bases[2], &bases[3]]);
        assert_eq!(matches(&bases, "origin fix"), [&bases[3]]);
        assert!(matches(&bases, "nope").is_empty());
    }
}
