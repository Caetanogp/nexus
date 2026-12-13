//! New session (`apps/desktop/ARCHITECTURE.md`, step 8): the screen that starts a Code session. It starts with the
//! workspace menu's two pickers, the base branch of a new worktree (`base_pick.rs`) and the pull request to review
//! (`review_pick.rs`): their state and the rules for what a search shows. The app's `workspace/new_code.rs`,
//! `base_pick.rs` and `review_pick.rs` still draw the screen and re-export what moved here at the old paths.

pub mod base_pick;
pub mod review_pick;
