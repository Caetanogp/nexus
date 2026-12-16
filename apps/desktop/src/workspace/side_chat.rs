//! The window's side of its side chats (`crates/nexus-desktop-side-chat`): opening and binding one beside a session,
//! creating one, keeping them across a window's closure, their dictation and their budget. The window is each side
//! chat's host (`host.rs`).
mod budget;
mod creation;
mod host;
mod retention;
mod workspace;
use super::{View, Workspace};
pub(in crate::workspace) use creation::Creation;
use gpui_kit::component::input::TextareaState;
use gpui_kit::*;
use nexus_desktop_sessions::runs::Runs;
use nexus_desktop_side_chat::host::SideHost;
use nexus_desktop_side_chat::operations;
pub(in crate::workspace) use nexus_desktop_side_chat::{RetainedChat, SideChat, SideEvent, side_question};
use nexus_workbench::event::ThreadSummary;
pub(in crate::workspace) use retention::RetainedSides;
use serde_json::json;
use std::collections::HashMap;

#[cfg(test)]
mod window_tests;
