//! Which items a session's menu offers, by where the session runs and whether the app has read it yet. The sidebar
//! row, before and after a cloud session is read (`sidebar_machines.rs`), and the top bar's title all draw one menu
//! (`session_menu.rs`); this rule decides its rows.
//!
//! A cloud session is read once its machine answers. Until then (asleep after a restart, connecting, or started on
//! another device) the app knows only what Gateway keeps: its id, its title and its repository. Its menu offers what
//! works from that: Open, Copy session ID, Archive and Delete (they end its machine, `cloud_view.rs`), and Rename and
//! Pin when the machine's own session id is known. Those two go to the machine as a call the person makes, which wakes
//! a sleeping machine (`Machines::call`), as sending does.

use nexus_workbench::event::ThreadSummary;

use crate::code::CodeSession;
use crate::machines::CloudView;

/// Where a session runs, as the menu needs to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuPlace {
    /// On this computer.
    Here,
    Custom,
    /// On a server reached over SSH.
    Server,
    /// On a cloud machine. `read`: the app has the session from its machine. `thread_known`: this device knows the
    /// session's id on its machine (`t_…`), so a change can reach it before it is read.
    Cloud {
        read: bool,
        thread_known: bool,
    },
}

/// The menu's rows, as groups that show or not. Archive and Delete always show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MenuOffer {
    /// "Open": the stand-in row of a cloud session not read yet. A read row opens on a click.
    pub open: bool,
    /// "Open in editor": a folder on this computer, or a server's folder over SSH in an editor that opens one
    /// (`editors::remote_args`). Never a cloud machine's: the app reaches it with its own key at an address that
    /// changes on each wake, which no editor can take (`machines/editor_target.rs`).
    pub open_editor: bool,
    /// Rename and Pin.
    pub change: bool,
    /// What needs the session as its machine reports it: Select, Copy branch name, Move to section, Snooze, Settle,
    /// Fork, Share, Export, Archive with subsessions and the top bar's own rows.
    pub read: bool,
    /// Actions backed by the built-in session engine.
    pub engine_actions: bool,
    /// "Keep awake": it holds this computer awake, so it means nothing for a cloud session.
    pub keep_awake: bool,
    /// "Copy session ID": Gateway's id of a cloud session.
    pub copy_id: bool,
}

/// The rows for a session at `place`, from its row or from the top bar (`in_title`).
pub(super) fn offer(place: MenuPlace, in_title: bool) -> MenuOffer {
    match place {
        MenuPlace::Here | MenuPlace::Server => MenuOffer {
            open: false,
            open_editor: true,
            change: true,
            read: true,
            engine_actions: true,
            keep_awake: true,
            copy_id: false,
        },
        MenuPlace::Custom => MenuOffer {
            open: false,
            open_editor: false,
            change: true,
            read: true,
            engine_actions: false,
            keep_awake: false,
            copy_id: false,
        },
        MenuPlace::Cloud { read: true, .. } => MenuOffer {
            open: false,
            open_editor: false,
            change: true,
            read: true,
            engine_actions: true,
            keep_awake: false,
            copy_id: true,
        },
        MenuPlace::Cloud {
            read: false,
            thread_known,
        } => MenuOffer {
            // From the top bar the session is open already.
            open: !in_title,
            open_editor: false,
            change: thread_known,
            read: false,
            engine_actions: false,
            keep_awake: false,
            copy_id: true,
        },
    }
}

/// A cloud session not read yet, as the menu draws it: the id it is known by (Gateway's `cs_…`), its title, and its
/// machine. Every other field is a session at rest, which the menu's rule does not ask about (`offer`).
pub(super) fn cloud_stand_in(id: &str, machine: &CloudView, title: &str) -> Option<CodeSession> {
    let mut session = stand_in(id, title)?;
    session.machine = Some(machine.id.clone());
    Some(session)
}

/// A session known only by its id and its title, at rest: one being made has no machine yet.
pub(super) fn stand_in(id: &str, title: &str) -> Option<CodeSession> {
    let mut summary = AT_REST.as_ref()?.clone();
    summary.id = id.to_string();
    summary.title = title.to_string();
    Some(CodeSession::of(summary))
}

/// A session at rest with only what a summary requires: the rest takes its defaults. Read once, not on each draw.
static AT_REST: std::sync::LazyLock<Option<ThreadSummary>> = std::sync::LazyLock::new(|| {
    serde_json::from_value(serde_json::json!({
        "id": "",
        "projectId": "",
        "title": "",
        "agent": "claude",
        "model": null,
        "permissionMode": "default",
        "via": "nexus",
        "status": "idle",
        "costUsd": 0.0,
        "nexusSessions": [],
        "contextTokens": null,
        "contextWindow": null,
        "createdAt": 0,
        "updatedAt": 0,
        "archived": false,
    }))
    .inspect_err(|error| eprintln!("nexus-desktop-gpui: a cloud session's stand-in did not build: {error}"))
    .ok()
});

#[cfg(test)]
#[path = "session_menu_offer_tests.rs"]
mod tests;
