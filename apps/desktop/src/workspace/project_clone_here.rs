//! "Setting up {project} on this computer" (design `pag_i8xeH4ovaaSN`, board TC1): a Gateway project's session on this
//! computer with no folder of its own here. It asks nothing: it clones every repository of the project at once, one at
//! a time, into the project's default folder (`<app data>/projects/<project>`, each as `<folder>/<name>`), or a free
//! sibling of it when that folder holds something else (`project_clone_here_folder.rs`). The folder shows read-only;
//! the person changes it later in Project settings › This computer. Once all are cloned, the project's setup runs once
//! in the folder ("Setting up", `folder_setup_run.rs`). Then the window adds the folder as a Code project and puts it in
//! the Gateway project, and the session starts there. A failed setup never stops it: the dialog stays to say so, with
//! View log, while the session starts behind it. A failed clone shows why, with Try again and Cancel. Another
//! project's clone, or a folder that only shares a repository, is never this project's copy
//! (`GatewayGroups::own_copy`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use super::folder_setup_run::{SetupRunner, run_and_keep, script_for, setup_runner};
use super::glyph;
use super::new_project::default_project_folder;
use super::new_project_clone::{Seen, run_clones};
use super::new_project_view::{dialog_reveal, dialog_shell, label, line, title_row};
use super::project_clone_here_folder::{entries_on_disk, free_folder, repo_dirs};
use super::project_clone_here_setup::{SetupStep, setup_failed, setup_row, spinner};
use super::project_dialog::view::project_button;
use crate::models::local_clone::{CloneState, Cloner, LocalClones};
use crate::palette::Palette;

/// What the dialog asks of the window.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum CloneHereEvent {
    /// Cancel: nothing more is cloned. A clone git already runs finishes in its folder.
    Closed,
    /// The repositories are in `folder`: add it as the project's copy here.
    Ready(PathBuf),
}

/// Where the set-up stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// Not started yet: the window starts it as the dialog opens.
    Idle,
    Cloning,
    /// The folder could not be made, or a repository could not be cloned: Try again or Cancel.
    Failed,
    /// Every repository is in, and the setup runs in the folder.
    SettingUp,
    /// The setup ended, however it ended: Ready was sent.
    Done,
}

pub(super) struct CloneHereDialog {
    /// The Gateway project's id and name.
    pub project_id: String,
    pub name: String,
    /// Its repositories: each one's key and `owner/name`, in the project's order.
    pub repos: Vec<(String, String)>,
    /// The folder it clones into: the default one or a free sibling, else the project's folder here (`fill_in`).
    pub folder: Option<PathBuf>,
    /// Why the folder could not be made, or the window could not add it.
    pub folder_error: Option<SharedString>,
    /// The clones, once started.
    pub clones: Option<LocalClones>,
    /// What clones a repository: git, or a test's stand-in.
    pub cloner: Cloner,
    /// It fills in the project's folder here (Project settings › This computer): Ready only closes it.
    pub fill_in: bool,
    /// The setup's step, after the clones.
    pub setup: SetupStep,
    /// What runs the setup: the shell, or a test's stand-in.
    pub setup_runner: SetupRunner,
    /// Where its run is kept, for Project settings › This computer; None: not kept.
    pub keep: Option<crate::code_run::Projects>,
    /// The failed setup's log shows.
    pub show_log: bool,
    seen: Seen,
    clone_task: Option<Task<()>>,
    setup_task: Option<Task<()>>,
    opened: Instant,
}

impl EventEmitter<CloneHereEvent> for CloneHereDialog {}

impl CloneHereDialog {
    /// The dialog for `repos`, cloning into the project's default folder, or its first free sibling.
    pub(super) fn new(project_id: String, name: String, repos: Vec<(String, String)>, cx: &mut Context<Self>) -> Self {
        let dirs = repo_dirs(&repos);
        let folder = default_project_folder(&name).and_then(|base| free_folder(&base, &dirs, entries_on_disk));
        Self {
            project_id,
            name,
            repos,
            folder,
            folder_error: None,
            clones: None,
            cloner: cloner(),
            fill_in: false,
            setup: SetupStep::Waiting,
            setup_runner: setup_runner(),
            keep: None,
            show_log: false,
            seen: Arc::default(),
            clone_task: None,
            setup_task: None,
            opened: cx.background_executor().now(),
        }
    }

    pub fn phase(&self) -> Phase {
        if self.folder_error.is_some() {
            return Phase::Failed;
        }
        match &self.clones {
            None => Phase::Idle,
            Some(clones) if clones.busy() => Phase::Cloning,
            Some(clones) if clones.failed() > 0 => Phase::Failed,
            Some(_) if self.setup.ended() => Phase::Done,
            Some(_) => Phase::SettingUp,
        }
    }

    /// It clones or sets up: nothing closes it but Cancel.
    pub fn cloning(&self) -> bool {
        matches!(self.phase(), Phase::Cloning | Phase::SettingUp)
    }

    /// Make the folder and clone each repository into it in turn. A project with no repository is only its folder.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.clones.is_some() {
            return;
        }
        let Some(folder) = self.folder.clone() else {
            self.folder_error = Some("There is no free folder for this project in the app's projects folder.".into());
            cx.notify();
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&folder) {
            self.folder_error = Some(format!("The folder could not be made: {error}").into());
            cx.notify();
            return;
        }
        self.folder_error = None;
        self.clones = Some(LocalClones::new(folder, self.repos.clone()));
        if self.repos.is_empty() {
            self.open(cx);
            return;
        }
        self.run(cx);
    }

    /// Try again: the folder again if it failed, else the failed repositories; the ones cloned stay.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if self.cloning() {
            return;
        }
        if self.clones.is_none() {
            self.folder_error = None;
            self.start(cx);
            return;
        }
        self.folder_error = None;
        if let Some(clones) = self.clones.as_mut() {
            clones.retry();
        }
        self.run(cx);
    }

    /// Every repository is in: the setup runs in the folder, then Ready, however the setup ended.
    fn open(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self
            .clones
            .as_ref()
            .filter(|clones| clones.all_done())
            .map(|clones| clones.folder.clone())
        else {
            return;
        };
        // Try again after the window refused the folder: the setup ran already.
        if self.setup.ended() {
            cx.emit(CloneHereEvent::Ready(folder));
            return;
        }
        if self.setup == SetupStep::Running {
            return;
        }
        let Some(script) = script_for(&folder) else {
            self.setup = SetupStep::Skipped;
            cx.emit(CloneHereEvent::Ready(folder));
            cx.notify();
            return;
        };
        self.setup = SetupStep::Running;
        let (runner, keep) = (self.setup_runner.clone(), self.keep.clone());
        let run = run_and_keep(folder.clone(), script, runner, keep, cx.background_executor().clone());
        self.setup_task = Some(cx.spawn(async move |this, cx| {
            let run = run.await;
            let _ = this.update(cx, |this, cx| {
                this.setup = SetupStep::Ended(run);
                cx.emit(CloneHereEvent::Ready(folder));
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The setup failed: the dialog stays after Ready, to say so.
    pub fn setup_failed(&self) -> bool {
        self.setup.failed()
    }

    /// Cancel: stop cloning and close. A setup already running finishes in its folder.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.clone_task = None;
        self.setup_task = None;
        cx.emit(CloneHereEvent::Closed);
    }

    /// A click away: closes only while nothing clones.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !self.cloning() {
            self.cancel(cx);
        }
    }

    /// The window couldn't add the folder: the dialog stays and says why.
    pub fn refused(&mut self, why: SharedString, cx: &mut Context<Self>) {
        self.folder_error = Some(why);
        cx.notify();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        self.clone_task = Some(run_clones(
            self.cloner.clone(),
            self.seen.clone(),
            |this: &mut Self| this.clones.as_mut(),
            |this, cx| this.open(cx),
            cx,
        ));
    }
}

/// Git, with the agents' `PATH`. Tests never reach the network: their clones fail at once unless a test gives its own.
fn cloner() -> Cloner {
    if cfg!(test) {
        return Arc::new(|_, _, _| Err("No git in tests.".into()));
    }
    crate::models::local_clone::git_cloner(|| crate::code_run::agent_env().remove("PATH").unwrap_or_default())
}

/// A repository row's mark and its state's word, monochrome: waiting, git's percentage, cloned, failed.
fn mark(state: Option<&CloneState>, palette: Palette) -> (Lucide, Hsla, SharedString) {
    match state {
        None | Some(CloneState::Waiting) => (Lucide::Circle, palette.faint, "waiting".into()),
        Some(CloneState::Running { percent, .. }) => (
            Lucide::LoaderCircle,
            palette.muted,
            percent
                .map_or_else(|| "…".to_string(), |percent| format!("{percent}%"))
                .into(),
        ),
        Some(CloneState::Done) => (Lucide::Check, palette.foreground, "cloned".into()),
        Some(CloneState::Failed(_)) => (Lucide::X, palette.foreground, "failed".into()),
    }
}

impl Render for CloneHereDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        let reveal = dialog_reveal(self.opened, cx.background_executor().now());
        let busy = self.cloning();
        let mut body = v_flex().child(div().text_color(palette.muted).child(
            "Its repos are cloned into one folder for this project. Your session starts here once they are in.",
        ));
        {
            let rows = self.repos.iter().enumerate().map(|(at, (key, full_name))| {
                let state = self.clones.as_ref().and_then(|clones| clones.state(key));
                let (icon, color, word) = mark(state, palette);
                let waiting = matches!(state, None | Some(CloneState::Waiting));
                // The clone that runs turns, like the setup step's; a still glyph reads as stuck.
                let icon = if matches!(state, Some(CloneState::Running { .. })) {
                    spinner(("clone-here-repo-spinner", at), palette).into_any_element()
                } else {
                    glyph(icon, color).size(px(14.)).into_any_element()
                };
                h_flex()
                    .id(("clone-here-repo", at))
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(8.))
                    .when(at > 0, |row| row.border_t_1().border_color(palette.border))
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .when(waiting, |name| name.text_color(palette.faint))
                            .child(full_name.clone()),
                    )
                    .child(div().text_size(px(12.)).text_color(palette.faint).child(word))
            });
            body = body.child(label("Repositories", None, palette)).child(
                v_flex()
                    .debug_selector(|| "clone-here-repos".into())
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .border_1()
                    .border_color(palette.border)
                    .children(rows)
                    .child(setup_row(&self.setup, palette).when(self.repos.is_empty(), |row| row.border_t_0())),
            );
        }
        let shown: SharedString = self
            .folder
            .as_ref()
            .map(|folder| crate::paths::shown(folder))
            .unwrap_or_default()
            .into();
        body = body
            .child(label("Folder", None, palette))
            .child(
                h_flex()
                    .id("clone-here-folder")
                    .debug_selector(|| "clone-here-folder".into())
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(palette.border)
                    .opacity(0.7)
                    .child(glyph(Lucide::Folder, palette.icon).size(px(14.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .font_family(crate::pages::ui::MONO)
                            .text_size(px(12.))
                            .child(shown),
                    ),
            )
            .child(div().mt(px(12.)).child(line(
                "clone-here-later",
                Lucide::Info,
                palette.icon,
                "Change the folder later in Project settings › This computer.",
                palette,
            )));
        if let Some(why) = self.folder_error.clone() {
            body = body.child(
                div().mt(px(12.)).child(
                    line("clone-here-error", Lucide::X, palette.foreground, why, palette)
                        .debug_selector(|| "clone-here-error".into()),
                ),
            );
        }
        if let Some(clones) = &self.clones {
            for repo in &clones.repos {
                if let CloneState::Failed(why) = &repo.state {
                    body = body.child(
                        div().mt(px(12.)).child(
                            line(
                                SharedString::from(format!("clone-here-failed-{}", repo.key)),
                                Lucide::X,
                                palette.foreground,
                                format!("{}: {why}", repo.full_name),
                                palette,
                            )
                            .debug_selector(|| "clone-here-failed".into()),
                        ),
                    );
                }
            }
        }
        if let Some(log) = self.setup.log().filter(|_| self.setup.failed()) {
            let shown = self.show_log;
            let view = project_button(
                "clone-here-setup-view-log",
                if shown { "Hide log" } else { "View log" },
                false,
                true,
                palette,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.show_log = !this.show_log;
                cx.notify();
            }));
            body = body.child(setup_failed(log, shown, view.into_any_element(), palette));
        }
        let footer = self.render_footer(palette, cx);
        let content = [
            title_row(
                "clone-here-close",
                format!("Setting up {} on this computer", self.name),
                !busy,
                palette,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .into_any_element(),
            div()
                .id("clone-here-scroll")
                .overflow_y_scroll()
                .flex_1()
                .min_h(px(0.))
                .px(px(24.))
                .pb(px(20.))
                .child(body)
                .into_any_element(),
            footer,
        ];
        dialog_shell(
            "clone-here",
            "clone-here-panel",
            520.,
            palette,
            reveal,
            window,
            cx.listener(|this, _, _, cx| this.close(cx)),
            content,
        )
    }
}

impl CloneHereDialog {
    /// Cancel, and Try again once something failed. Once a failed setup let the session start: Close.
    fn render_footer(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let (id, word) = if self.phase() == Phase::Done {
            ("clone-here-done", "Close")
        } else {
            ("clone-here-cancel", "Cancel")
        };
        h_flex()
            .px(px(24.))
            .py(px(16.))
            .gap(px(8.))
            .justify_end()
            .border_t_1()
            .border_color(palette.border)
            .child(
                project_button(id, word, false, true, palette).on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
            .when(self.phase() == Phase::Failed, |footer| {
                footer.child(
                    project_button("clone-here-retry", "Try again", true, true, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                )
            })
            .into_any_element()
    }
}

/// The dialog while open, with what the window keeps for it.
pub(super) struct CloneHere {
    pub dialog: Entity<CloneHereDialog>,
    /// It clones what the project's folder here lacks (Project settings › This computer): the folder is the
    /// project's already, so Ready only closes it.
    fill_in: bool,
    _events: Subscription,
}

impl CloneHere {
    /// A Gateway project's session on this computer with no folder of its own here: set it up at once (board TC1).
    pub(super) fn open(
        workspace: &mut Workspace,
        project: &crate::models::project_store::ProjectSummary,
        name: String,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let repos = project
            .repos
            .iter()
            .map(|repo| (repo.key.clone(), repo.full_name.clone()))
            .collect();
        let id = project.id.clone();
        let dialog = cx.new(|cx| CloneHereDialog::new(id, name, repos, cx));
        CloneHere::show(workspace, dialog, false, window, cx);
    }

    /// Clone `missing` (`owner/name`) of Gateway project `project` into its folder here, `folder`.
    pub(super) fn open_missing(
        workspace: &mut Workspace,
        project: &crate::models::project_store::ProjectSummary,
        name: String,
        folder: PathBuf,
        missing: &[String],
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let repos = project
            .repos
            .iter()
            .filter(|repo| missing.contains(&repo.full_name))
            .map(|repo| (repo.key.clone(), repo.full_name.clone()))
            .collect();
        let id = project.id.clone();
        let dialog = cx.new(|cx| {
            let mut dialog = CloneHereDialog::new(id, name, repos, cx);
            dialog.folder = Some(folder);
            dialog.fill_in = true;
            dialog
        });
        CloneHere::show(workspace, dialog, true, window, cx);
    }

    fn show(
        workspace: &mut Workspace,
        dialog: Entity<CloneHereDialog>,
        fill_in: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let events = cx.subscribe_in(&dialog, window, |this, dialog, event: &CloneHereEvent, _, cx| {
            // A failed setup keeps the dialog open to say so; the session starts behind it all the same.
            let stays = dialog.read(cx).setup_failed();
            match event {
                CloneHereEvent::Closed => this.groups.clone_here = None,
                CloneHereEvent::Ready(_) if this.groups.clone_here.as_ref().is_some_and(|here| here.fill_in) => {
                    if !stays {
                        this.groups.clone_here = None;
                    }
                }
                CloneHereEvent::Ready(folder) => CloneHere::add_cloned(this, dialog, folder, stays, cx),
            }
            cx.notify();
        });
        let keep = workspace.runner.as_ref().map(|runner| runner.projects());
        dialog.update(cx, |dialog, _| dialog.keep = keep);
        workspace.groups.clone_here = Some(CloneHere {
            dialog: dialog.clone(),
            fill_in,
            _events: events,
        });
        // It asks nothing: the clones start as it opens.
        dialog.update(cx, |dialog, cx| dialog.start(cx));
        cx.notify();
    }

    /// The repositories are in `folder`: it becomes a Code project, put in the Gateway project once the runner says
    /// its id (`CloneHere::link`), and New session opens in it.
    fn add_cloned(
        workspace: &mut Workspace,
        dialog: &Entity<CloneHereDialog>,
        folder: &std::path::Path,
        stays: bool,
        cx: &mut Context<Workspace>,
    ) {
        let refused: Option<SharedString> = if !workspace.project_scope_ready(cx) {
            Some("Wait for the workspace to open, then try again.".into())
        } else if workspace.runner.is_none() {
            Some(workspace.read_only_note())
        } else {
            None
        };
        if let Some(why) = refused {
            dialog.update(cx, |dialog, cx| dialog.refused(why, cx));
            return;
        }
        let project = dialog.read(cx).project_id.clone();
        if let Some(runner) = &workspace.runner {
            runner.add_project(folder.to_path_buf(), Some(cx.entity_id()));
        }
        workspace.groups.link_next_added = Some(project);
        if !stays {
            workspace.groups.clone_here = None;
        }
    }

    /// A project added here: when it is the folder a set-up dialog made, it is that Gateway project's copy.
    pub(super) fn link(workspace: &mut Workspace, local: &str, cx: &mut Context<Workspace>) {
        let Some(project) = workspace.groups.link_next_added.take() else {
            return;
        };
        // One copy per project here: a folder Change… replaced leaves the project.
        workspace.groups.groups.replace_gateway_link(local, &project);
        workspace.save_groups();
        workspace.link_project_folders(cx);
    }

    /// The open dialog, drawn over the window.
    pub(super) fn render(workspace: &Workspace) -> Option<AnyElement> {
        workspace
            .groups
            .clone_here
            .as_ref()
            .map(|here| here.dialog.clone().into_any_element())
    }
}
