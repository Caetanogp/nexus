//! The open Code session (`apps/desktop/ARCHITECTURE.md`, step 8). It starts with what the transcript shows while the
//! reader is scrolled up (`scrollback.rs`) and the keys that move from prompt to prompt (`nav.rs`), which reach the
//! app's `CodeView` through [`nav::NavView`]. Then the view's small states (`state.rs`) and a jump to an event
//! (`jump.rs`). The app's `workspace/code_view.rs` still holds the view and its state, and
//! `code_nav.rs` and `code_scrollback.rs` re-export what moved here at the old paths.

pub mod jump;
pub mod nav;
pub mod scrollback;
pub mod state;
