//! The sidebar: for now its rows (`rows.rs`), the session tree's rules (`session_tree.rs`) and a Gateway project's
//! rows and menu (`gateway_rows.rs`). The app's `workspace/sidebar*.rs` still hold the sidebar's state and its
//! view, and re-export what moved here at the old paths.

pub mod gateway_rows;
pub mod rows;
pub mod session_tree;
