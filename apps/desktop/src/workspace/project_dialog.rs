//! Add a project on this computer or a configured SSH computer. It opens on the folder field, with a
//! Folder | Clone switch and the computer as a chip that opens a menu. The dialog is its own view
//! (`project_dialog/dialog.rs`): it owns navigation and the folder field (`browser.rs`), and sends
//! `ProjectDialogEvent`. The window answers here: it opens and closes the clone forms (`clones.rs`), starts a clone
//! and adds a folder.

use std::rc::Rc;

use futures::FutureExt as _;
use futures::future::LocalBoxFuture;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_remote::machine::Status;
use serde_json::json;

mod browse;
pub(super) mod browser;
pub(super) mod dialog;
#[cfg(test)]
mod interaction_tests;
mod keys;
pub(super) mod view;

use super::Workspace;
use super::overlay::OverlaySlot as _;
use browser::Fetch;
use dialog::{DialogForm, ProjectDialog, ProjectDialogEvent};

/// The open project dialog: its view, and the window's subscription to its events.
pub(super) struct ProjectDialogSlot {
    pub(super) view: Entity<ProjectDialog>,
    _events: Subscription,
}

/// Cancellation is a normal dismissal. A portal failure or invalid answer is a refusal.
pub(super) fn pick_project_folder(
    cx: &App,
) -> impl Future<Output = Result<Option<std::path::PathBuf>, String>> + use<> {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Add project".into()),
    });
    async move {
        match picked.await {
            Ok(Ok(Some(paths))) => paths
                .into_iter()
                .next()
                .map(Some)
                .ok_or_else(|| "The picker returned no local folder.".into()),
            Ok(Ok(None)) => Ok(None),
            Ok(Err(error)) => Err(format!("Could not open the folder picker: {error}")),
            Err(_) => Err("The folder picker's answer was lost.".into()),
        }
    }
}

impl Workspace {
    pub(super) fn project_target_ready(&self, machine: Option<&str>, clone: bool) -> bool {
        let status = machine
            .and_then(|id| self.servers.iter().find(|server| server.id == id))
            .map(|server| &server.status);
        target_ready(machine.is_some(), self.runner.is_some(), status, clone)
    }

    /// The dialog's view, while it is open.
    pub(super) fn project_dialog_view(&self) -> Option<&Entity<ProjectDialog>> {
        self.project_dialog.as_ref().map(|slot| &slot.view)
    }

    /// Opens Add a project on `machine` (None: this computer), on its folder field.
    pub(super) fn open_project_dialog(&mut self, machine: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.clones.busy(cx) {
            return;
        }
        let restore = window.focused(cx);
        self.clones.clear();
        self.overlay.close_launch_menu();
        let servers = self.servers.clone();
        let local = self.local_folder_fetch();
        let machines = self.machine_source.clone();
        let view = cx.new(|cx| ProjectDialog::new(machine, servers, local, machines, restore, window, cx));
        let events = cx.subscribe_in(&view, window, |this, view, event: &ProjectDialogEvent, window, cx| {
            this.project_dialog_event(view, event, window, cx)
        });
        self.project_dialog = Some(ProjectDialogSlot { view, _events: events });
        cx.notify();
    }

    fn project_dialog_event(
        &mut self,
        view: &Entity<ProjectDialog>,
        event: &ProjectDialogEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A late event from a dialog already replaced has nothing to act on.
        if self.project_dialog_view() != Some(view) {
            return;
        }
        match event {
            ProjectDialogEvent::Close => self.close_project_dialog(window, cx),
            ProjectDialogEvent::OpenSettings => {
                self.close_project_dialog(window, cx);
                self.open_settings(super::SettingsSection::Page(crate::pages::PageId::Servers), window, cx);
            }
            ProjectDialogEvent::OpenForms(machine) => self.open_project_forms(view, machine.clone(), window, cx),
            ProjectDialogEvent::ClearForms => self.clones.clear(),
            ProjectDialogEvent::StartClone { remote: true } => self.start_server_clone(window, cx),
            ProjectDialogEvent::StartClone { remote: false } => self.start_clone(cx),
            ProjectDialogEvent::AddFolder => self.add_project_folder(view, window, cx),
        }
        cx.notify();
    }

    /// Opens the clone form for the dialog's computer, and hands it to the dialog in the same step, so the focus
    /// lands on its first field before the next frame.
    fn open_project_forms(
        &mut self,
        view: &Entity<ProjectDialog>,
        machine: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = match &machine {
            None => {
                if self.clones.form().is_none() {
                    self.open_clone_form(false, window, cx);
                }
                self.clones.form().map(|form| DialogForm::Here(form.downgrade()))
            }
            Some(machine) => {
                if self.clones.server().is_none() {
                    self.open_server_folder(machine, false, window, cx);
                }
                if self.clones.server().is_some_and(|form| form.read(cx).clone.is_none()) {
                    self.open_server_clone(window, cx);
                }
                self.clones
                    .server()
                    .map(|folder| DialogForm::Server(folder.downgrade()))
            }
        };
        view.update(cx, |view, cx| view.forms_opened(form, window, cx));
    }

    pub(super) fn close_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_dialog_view().is_some_and(|view| view.read(cx).busy(cx)) {
            return;
        }
        self.drop_project_dialog(window, cx);
    }

    fn drop_project_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slot) = self.project_dialog.take() {
            if let Some(restore) = slot.view.read(cx).restore() {
                restore.focus(window, cx);
            }
        }
        self.clones.clear();
        cx.notify();
    }

    /// How the folder field reads this computer's folders: None for a window with no local runner.
    fn local_folder_fetch(&self) -> Option<Fetch> {
        let runner = self.runner.clone()?;
        Some(Rc::new(move |path: String| {
            let answer = runner.dirs(path);
            async move { answer.await.map_err(|_| "The answer was lost.".to_string())? }.boxed_local()
        }))
    }

    /// Adds the folder field's folder on the dialog's computer, or opens it when it is a project already; a new
    /// session opens in it.
    fn add_project_folder(&mut self, view: &Entity<ProjectDialog>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.project_scope_ready(cx) {
            self.project_add_refused("Wait for the workspace to open before adding a folder.", cx);
            return;
        }
        let machine = view.read(cx).machine().map(String::from);
        let Some(browser) = view.read(cx).browser.clone() else {
            return;
        };
        // The computer already said the path is missing: Enter does nothing, as the disabled Add says.
        if let Some(reason) = browser.read(cx).path_problem(cx) {
            eprintln!("nexus-desktop-gpui: Add a project: {reason}");
            return;
        }
        let Some(target) = browser.read(cx).target(cx) else {
            self.project_add_refused("Choose a folder to add.", cx);
            return;
        };
        if let Some(project) = target.project {
            self.drop_project_dialog(window, cx);
            self.open_new_code_in(project, window, cx);
            return;
        }
        let scope = self.code_scope.clone();
        let local_choice = if machine.is_none() {
            if self.is_local()
                && let Some((reason, _)) = self.local_code_blocker()
            {
                self.project_add_refused(reason, cx);
                return;
            }
            self.runner.as_ref().map(|runner| runner.source_guard())
        } else {
            None
        };
        let added: LocalBoxFuture<'static, Result<String, String>> = match machine {
            Some(machine) => {
                let call = crate::machines::get().call(
                    &machine,
                    "wb_project_add",
                    json!({ "path": target.path, "own": true }),
                );
                async move {
                    let project = call.await.map_err(|_| "The server's answer was lost.".to_string())??;
                    project["id"]
                        .as_str()
                        .map(str::to_string)
                        .ok_or_else(|| "The server answered something else.".to_string())
                }
                .boxed_local()
            }
            None => {
                let Some(runner) = &self.runner else {
                    self.project_add_refused(&self.read_only_note(), cx);
                    return;
                };
                let added = runner.add_project_at(target.path);
                async move { added.await.map_err(|_| "The answer was lost.".to_string())? }.boxed_local()
            }
        };
        view.update(cx, |view, cx| view.set_adding(true, None, cx));
        let view = view.downgrade();
        cx.spawn_in(window, async move |this, cx| {
            let added = added.await;
            if let Err(error) = &added {
                eprintln!("nexus-desktop-gpui: Add a project: {error}");
            }
            // An error here means the window closed while the computer answered.
            this.update_in(cx, |this, window, cx| {
                // The dialog that asked, with the same folder field, is still open.
                let current = this
                    .project_dialog_view()
                    .filter(|open| open.downgrade() == view)
                    .filter(|open| open.read(cx).browser.as_ref() == Some(&browser))
                    .cloned();
                let Some(view) = current else {
                    return;
                };
                let stale = !this.project_scope_ready(cx)
                    || this.code_scope != scope
                    || local_choice.is_some_and(|current| !current());
                let added = if added.is_ok() && stale {
                    let error = "The project was added, but the active workspace changed.";
                    eprintln!("nexus-desktop-gpui: Add a project: {error}");
                    Err(error.into())
                } else {
                    added
                };
                let problem = added
                    .as_ref()
                    .err()
                    .map(|error| crate::machine_view::plain_error(error).into());
                view.update(cx, |view, cx| view.set_adding(false, problem, cx));
                if let Ok(project) = added {
                    this.refresh_code(cx);
                    this.drop_project_dialog(window, cx);
                    this.open_new_code_in(project, window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The dialog takes every key while it is open, before workspace shortcuts or the agent's Escape handler.
    pub(super) fn project_dialog_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.project_dialog_view().cloned() else {
            return false;
        };
        view.update(cx, |view, cx| view.key(key, window, cx));
        true
    }

    /// The open dialog, over everything else on the window.
    pub(super) fn render_project_dialog(&self) -> Option<AnyElement> {
        let view = self.project_dialog_view()?.clone();
        Some(deferred(view).with_priority(3).into_any_element())
    }
}

/// A missing remote never falls back to the local runner.
fn target_ready(remote: bool, local: bool, status: Option<&Status>, clone: bool) -> bool {
    if !remote {
        return local;
    }
    status
        .is_some_and(|status| matches!(status, Status::Connected { .. }) && (!clone || crate::machines::clones(status)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use nexus_workbench::api::HostInfo;

    fn connected(features: Vec<String>) -> Status {
        Status::Connected {
            host: HostInfo {
                version: "0.1.0".into(),
                protocol: 1,
                machine: "remote".into(),
                org: None,
                features,
            },
            update: None,
        }
    }

    #[test]
    fn a_remote_never_uses_the_local_runner_when_missing_or_disconnected() {
        for status in [None, Some(Status::Closed), Some(Status::Connecting { attempt: 1 })] {
            assert!(!target_ready(true, true, status.as_ref(), false));
            assert!(!target_ready(true, true, status.as_ref(), true));
        }
        assert!(target_ready(false, true, None, true));
        assert!(!target_ready(false, false, None, false));
    }

    #[test]
    fn connected_computers_offer_folders_but_clone_requires_the_hosts_feature() {
        let legacy = connected(vec![]);
        assert!(target_ready(true, false, Some(&legacy), false));
        assert!(!target_ready(true, true, Some(&legacy), true));
        let capable = connected(vec![nexus_workbench::clone::FEATURE.into()]);
        assert!(target_ready(true, false, Some(&capable), true));
    }
}
