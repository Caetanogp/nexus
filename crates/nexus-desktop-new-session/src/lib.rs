//! New session (`apps/desktop/ARCHITECTURE.md`, step 8): the screen that starts a Code session. It starts with the
//! workspace menu's two pickers, the base branch of a new worktree (`base_pick.rs`) and the pull request to review
//! (`review_pick.rs`): their state and the rules for what a search shows. What its drawing asks of the app's window (`host.rs`), the effort menu, the section chip, "Runs on", the workspace menu and the model panel's frame, rows and detail pane drawn through it (`effort_menu.rs`, `section_chip.rs`, `machine_menu.rs`, `workspace_menu.rs`, `model_panel.rs`, `model_rows.rs`, `model_row.rs`, `model_detail.rs`), and the where line that holds the chips (`where_line.rs`). Where a session runs is one value (`place.rs`). Its menus' placement (`menus.rs`, `menu_side.rs`) and small drawing pieces (`chips.rs`). Then whether each agent can run where the
//! session starts (`harness.rs`) and the rows for those that can't (`missing_agents.rs`). The app's `workspace/new_code.rs`, `base_pick.rs`, `review_pick.rs` and
//! `harness.rs` still draw the screen and re-export what moved here at the old paths.

pub mod base_pick;
pub mod chips;
pub mod effort_menu;
pub mod focus_hint;
pub mod form;
pub mod harness;
pub mod host;
pub mod machine_menu;
pub mod menu_side;
pub mod menus;
pub mod missing_agents;
pub mod model_detail;
pub mod model_panel;
pub mod model_row;
pub mod model_rows;
// The panel's state machine lives with its shared parts, so the side chat runs it too.
pub use nexus_desktop_ui::panel_state;
pub mod place;
pub mod review_pick;
pub mod section_chip;
#[cfg(test)]
mod test_host;
pub mod unavailable;
pub mod where_line;
pub mod workspace_menu;
