//! `project.link_folder` and `project.unlink_folder` for an agent (`WindowCommand::LinkFolder`, `UnlinkFolder`): the
//! window puts a folder on this computer in a Gateway project, or takes it out, as Import's Link does
//! (`sidebar_groups.rs`). The pick goes into `project-groups.json`, then `link_project_folders` sends it to the store as
//! a manual link, so the folder is that project's own copy here.

use crate::project_groups;
use gpui_kit::Context;
use nexus_workbench::linked::{OrchCode, OrchError};
use serde_json::{Value, json};

use super::Workspace;
use crate::code::CodeProject;

/// Why the window refuses to link `local` to `gateway` (None: unlink), given what it knows: whether it is in Gateway
/// mode, whether the organization's `project-groups.json` is read (before the account read it has nowhere to save),
/// the Gateway projects it lists (None before the first list), and this computer's projects. `gateway`'s flag is an
/// undo's restore: it puts back a pick the person had, so the project need not be listed now.
pub(super) fn refusal(
    gateway_mode: bool,
    groups_read: bool,
    listed: Option<&[&str]>,
    projects: &[CodeProject],
    local: &str,
    gateway: Option<(&str, bool)>,
) -> Option<OrchError> {
    let bad = |message: String| Some(OrchError::new(OrchCode::BadInput, message));
    if !gateway_mode {
        return bad("This window shows projects in Local mode: it has no Gateway projects to link to.".into());
    }
    let not_yet = |message: &str| Some(OrchError::new(OrchCode::Failed, message));
    if !groups_read {
        return not_yet(
            "This window has not read its organization yet, so a link could not be saved. Try again in a moment.",
        );
    }
    let restore = gateway.is_some_and(|(_, restore)| restore);
    let listed = match listed {
        Some(listed) => listed,
        None if restore => &[],
        None => return not_yet("The Gateway project list has not loaded yet. Try again in a moment."),
    };
    match projects.iter().find(|project| project.id == local) {
        None => {
            return bad(format!(
                "No project on this computer in this window has the id {local}."
            ));
        }
        Some(project) if project.machine.is_some() => {
            return bad(format!(
                "{local} is on a server, not this computer: only folders here link."
            ));
        }
        Some(_) => {}
    }
    match gateway {
        Some((gateway, false)) if !listed.contains(&gateway) => bad(format!(
            "No Gateway project in this organization has the id {gateway}. The ids: {}.",
            listed.join(", ")
        )),
        _ => None,
    }
}

/// Link `local` to `gateway`, or unlink it with None. `restore` is an undo's: it puts back a pick whose project is no
/// longer listed. `if_rev` is an undo's too: the call changes nothing unless the folder's pick or drop is still at that
/// revision. Answers what changed and the project it was in before.
pub(super) fn link(
    workspace: &mut Workspace,
    local: &str,
    gateway: Option<&String>,
    restore: bool,
    if_rev: Option<u64>,
    cx: &mut Context<Workspace>,
) -> Result<Value, OrchError> {
    let mode = workspace.org_scope.projects_mode.read(cx);
    let scope = mode.scope().map(str::to_string);
    let listed: Option<Vec<&str>> = mode
        .gateway_projects()
        .map(|listed| listed.projects.iter().map(|project| project.id.as_str()).collect());
    let gateway = gateway.map(String::as_str);
    if let Some(refused) = refusal(
        mode.mode().gateway(),
        workspace.groups.loaded(),
        listed.as_deref(),
        &workspace.projects,
        local,
        gateway.map(|id| (id, restore)),
    ) {
        return Err(refused);
    }
    // Another window may have changed the picks since this one read them: start from the file. The folder's project as
    // the file has it is what the call answers as `was`, which its undo goes back to: a pick here whose save failed is
    // on no disk yet.
    let mut on_disk = None;
    let read = |org: &str| {
        let read = project_groups::load(org);
        on_disk = read
            .as_ref()
            .ok()
            .map(|groups| groups.gateway_link(local).map(str::to_string));
        read
    };
    if let Some(notice) = workspace.groups.reread(read) {
        return Err(OrchError::new(OrchCode::Failed, notice));
    }
    // An undo puts the folder back only as the change it undoes left it: a newer pick or drop, from any window, stays.
    if let Some(expected) = if_rev
        && workspace.groups.groups.gateway_link_rev(local) != Some(expected)
    {
        return Err(OrchError::new(
            OrchCode::Failed,
            "The folder's project changed since that step, so this undo would put back an old pick. Nothing changed.",
        ));
    }
    let shown = workspace.groups.groups.gateway_link(local).map(str::to_string);
    let was = on_disk.unwrap_or_else(|| shown.clone());
    let differs = shown.as_deref() != gateway;
    // An undo whose save fails leaves nothing behind: a pick kept unsaved would save with a later change, over a newer
    // pick another window made meanwhile, with no revision check then.
    let before_undo = if_rev.map(|_| (workspace.groups.groups.clone(), workspace.groups.unsaved));
    // A pick whose save failed, or one made before a failed first read, is still here unsaved (`GroupsState::reread`):
    // this call saves it, a retry of it included. A retry that writes this folder's pick changed it on disk.
    let changed = differs || workspace.groups.groups.pick_unsaved(local);
    if changed || workspace.groups.unsaved || workspace.groups.groups.has_changed_picks() {
        match (differs, gateway) {
            (false, _) => {}
            (true, Some(gateway)) => workspace.groups.groups.set_gateway_link(local, gateway),
            (true, None) => drop(workspace.groups.groups.remove_gateway_link(local)),
        }
        // A save that fails answers the failure: the agent must not report a link that is gone at the next launch.
        let saved = workspace
            .groups
            .save_with(project_groups::load, super::sidebar_groups::save_file);
        cx.notify();
        if let Some(notice) = saved {
            if let Some((groups, unsaved)) = before_undo {
                workspace.groups.groups = groups;
                workspace.groups.unsaved = unsaved;
            }
            workspace.notice = Some(notice.clone().into());
            return Err(OrchError::new(OrchCode::Failed, notice));
        }
        workspace.link_project_folders(cx);
    }
    // The revision the groups file gave the folder's pick or drop: the store applies the write only when it is newer
    // than what it has (`project_links`). None for a folder never picked.
    let rev = workspace.groups.groups.gateway_link_rev(local);
    let mut answer = json!({"project_id": local, "was": was, "changed": changed, "scope": scope, "rev": rev});
    if let Some(gateway) = gateway {
        answer["gateway_project_id"] = json!(gateway);
        // The link's repository, as the window's links name it (`project_store::auto_links`), so the store writes it
        // before the action answers. From the folder: an undo's project may be listed no more, and then the window
        // sends no link for it.
        let folder = workspace.projects.iter().find(|project| project.id == local);
        answer["repo_key"] = json!(
            folder
                .and_then(|folder| crate::models::project_store::remotes_key(&folder.remotes))
                .unwrap_or_default()
        );
    }
    Ok(answer)
}

#[cfg(test)]
#[path = "agent_folder_link_tests.rs"]
mod tests;
