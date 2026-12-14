//! "Set up {project} on this computer" (design `pag_URfDgD76v2dx`): a Gateway project's "+" with no folder of its own
//! here. Every repository of the project is cloned, one at a time, into one folder made for this project
//! (`<folder>/<name>` each), the default being `<app data>/projects/<project>` as New project's. Choose… picks another.
//! Once all are cloned (or the person opens it without the failed ones), the window adds the folder as a Code project
//! and puts it in the Gateway project, so the next "+" starts there. Another project's clone, or a folder that only
//! shares a repository, is never this project's copy (`GatewayGroups::own_copy`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use super::glyph;
use super::new_project::default_project_folder;
use super::new_project_clone::{Seen, run_clones};
use super::new_project_view::{dialog_reveal, dialog_shell, label, line, title_row};
use super::project_dialog::view::project_button;
use crate::models::local_clone::{CloneState, Cloner, LocalClones, git_cloner};
use crate::palette::Palette;

/// What the dialog asks of the window.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum CloneHereEvent {
    /// Cancel, or a click away while nothing clones.
    Closed,
    /// Run in the cloud instead: nothing downloads.
    Cloud,
    /// The repositories are in `folder`: add it as the project's copy here.
    Ready(PathBuf),
}

pub(super) struct CloneHereDialog {
    /// The Gateway project's id and name.
    pub project_id: String,
    pub name: String,
    /// Its repositories: each one's key and `owner/name`, in the project's order.
    pub repos: Vec<(String, String)>,
    /// The folder the person chose with Choose…; until then the default one.
    pub chosen_folder: Option<PathBuf>,
    /// Why the folder could not be made or picked.
    pub folder_error: Option<SharedString>,
    /// The clones, once started.
    pub clones: Option<LocalClones>,
    /// What clones a repository: git, or a test's stand-in.
    pub cloner: Cloner,
    /// It fills in the project's folder here: the folder is fixed and the cloud is no answer.
    pub fill_in: bool,
    seen: Seen,
    clone_task: Option<Task<()>>,
    opened: Instant,
}

impl EventEmitter<CloneHereEvent> for CloneHereDialog {}

impl CloneHereDialog {
    pub(super) fn new(project_id: String, name: String, repos: Vec<(String, String)>, cx: &mut Context<Self>) -> Self {
        Self {
            project_id,
            name,
            repos,
            chosen_folder: None,
            folder_error: None,
            clones: None,
            cloner: git_cloner(|| crate::code_run::agent_env().remove("PATH").unwrap_or_default()),
            fill_in: false,
            seen: Arc::default(),
            clone_task: None,
            opened: cx.background_executor().now(),
        }
    }

    /// The project's folder: the one chosen, else one named for it in the app's projects folder.
    pub fn folder(&self) -> Option<PathBuf> {
        self.chosen_folder
            .clone()
            .or_else(|| default_project_folder(&self.name))
    }

    pub fn cloning(&self) -> bool {
        self.clones.as_ref().is_some_and(LocalClones::busy)
    }

    /// Choose…: the system's folder picker. Not once the clones started.
    pub fn choose_folder(&mut self, cx: &mut Context<Self>) {
        if self.clones.is_some() || self.fill_in {
            return;
        }
        let picked = super::project_dialog::pick_project_folder(cx);
        cx.spawn(async move |this, cx| {
            let picked = picked.await;
            let _ = this.update(cx, |this, cx| {
                match picked {
                    Ok(Some(path)) => {
                        this.chosen_folder = Some(path);
                        this.folder_error = None;
                    }
                    Ok(None) => {}
                    Err(error) => this.folder_error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Clone N repositories: the folder is made, then each repository is cloned into it in turn. A project with no
    /// repository is only its folder.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.clones.is_some() {
            return;
        }
        let Some(folder) = self.folder() else {
            return;
        };
        if let Err(error) = std::fs::create_dir_all(&folder) {
            self.folder_error = Some(format!("The folder could not be made: {error}").into());
            cx.notify();
            return;
        }
        if self.repos.is_empty() {
            cx.emit(CloneHereEvent::Ready(folder));
            return;
        }
        self.clones = Some(LocalClones::new(folder, self.repos.clone()));
        self.run(cx);
    }

    /// Retry: the failed ones are cloned again; the ones cloned stay.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if self.cloning() {
            return;
        }
        if let Some(clones) = self.clones.as_mut() {
            clones.retry();
        }
        self.run(cx);
    }

    /// Open project: the folder with what was cloned.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if let Some(clones) = self.clones.as_ref().filter(|clones| !clones.busy()) {
            cx.emit(CloneHereEvent::Ready(clones.folder.clone()));
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if !self.cloning() {
            cx.emit(CloneHereEvent::Closed);
        }
    }

    pub fn cloud(&mut self, cx: &mut Context<Self>) {
        if self.clones.is_none() {
            cx.emit(CloneHereEvent::Cloud);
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
            |this, cx| {
                if this.clones.as_ref().is_some_and(LocalClones::all_done) {
                    this.open(cx);
                }
            },
            cx,
        ));
    }
}

/// The primary button's words: "Clone 3 repositories".
pub(super) fn clone_label(count: usize) -> SharedString {
    match count {
        0 => "Make the folder".into(),
        1 => "Clone 1 repository".into(),
        n => format!("Clone {n} repositories").into(),
    }
}

/// A repository row's mark and its state's word, monochrome (design C2): waiting, git's percentage, cloned, failed.
fn mark(state: Option<&CloneState>, palette: Palette) -> (Lucide, Hsla, Option<SharedString>) {
    match state {
        None => (Lucide::GitBranch, palette.icon, None),
        Some(CloneState::Waiting) => (Lucide::Circle, palette.faint, Some("waiting".into())),
        Some(CloneState::Running { percent, .. }) => (
            Lucide::LoaderCircle,
            palette.muted,
            Some(
                percent
                    .map_or_else(|| "…".to_string(), |percent| format!("{percent}%"))
                    .into(),
            ),
        ),
        Some(CloneState::Done) => (Lucide::Check, palette.foreground, Some("cloned".into())),
        Some(CloneState::Failed(_)) => (Lucide::X, palette.foreground, Some("failed".into())),
    }
}

impl Render for CloneHereDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        let reveal = dialog_reveal(self.opened, cx.background_executor().now());
        let busy = self.cloning();
        let started = self.clones.is_some();
        let fixed = started || self.fill_in;
        let mut body = v_flex().child(div().text_color(palette.muted).child(
            "Its repositories are cloned into one folder for this project. Other projects keep their own copies.",
        ));
        if !self.repos.is_empty() {
            let rows = self.repos.iter().enumerate().map(|(at, (key, full_name))| {
                let state = self.clones.as_ref().and_then(|clones| clones.state(key));
                let (icon, color, word) = mark(state, palette);
                h_flex()
                    .id(("clone-here-repo", at))
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(8.))
                    .when(at > 0, |row| row.border_t_1().border_color(palette.border))
                    .child(glyph(icon, color).size(px(16.)))
                    .child(div().flex_1().min_w(px(0.)).truncate().child(full_name.clone()))
                    .children(word.map(|word| div().text_size(px(12.)).text_color(palette.faint).child(word)))
            });
            body = body.child(label("Repositories", None, palette)).child(
                v_flex()
                    .debug_selector(|| "clone-here-repos".into())
                    .rounded(px(12.))
                    .border_1()
                    .border_color(palette.border)
                    .children(rows),
            );
        }
        let shown: SharedString = self
            .folder()
            .map(|folder| crate::paths::shown(&folder))
            .unwrap_or_default()
            .into();
        body = body.child(label("Folder", None, palette)).child(
            h_flex()
                .id("clone-here-folder")
                .debug_selector(|| "clone-here-folder".into())
                .h(px(36.))
                .pl(px(10.))
                .pr(px(4.))
                .gap(px(8.))
                .rounded(px(10.))
                .border_1()
                .border_color(palette.border)
                .bg(palette.background)
                .when(fixed, |field| field.opacity(0.6))
                .child(glyph(Lucide::Folder, palette.icon).size(px(14.)))
                .child(div().flex_1().min_w(px(0.)).truncate().child(shown))
                .child(
                    div()
                        .id("clone-here-choose")
                        .debug_selector(|| "clone-here-choose".into())
                        .flex_none()
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(palette.selected)
                        .text_size(px(12.5))
                        .when(!fixed, |button| {
                            button
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)))
                        })
                        .child("Choose…"),
                ),
        );
        if !started && !self.repos.is_empty() {
            let names: Vec<&str> = self
                .repos
                .iter()
                .map(|(_, full_name)| full_name.rsplit('/').next().unwrap_or(full_name))
                .collect();
            body = body.child(line(
                "clone-here-inside",
                Lucide::Info,
                palette.icon,
                format!("Each one goes in its own folder inside it: {}.", names.join(", ")),
                palette,
            ));
        }
        if let Some(why) = self.folder_error.clone() {
            body = body.child(
                line("clone-here-error", Lucide::X, palette.foreground, why, palette)
                    .debug_selector(|| "clone-here-error".into()),
            );
        }
        if let Some(clones) = &self.clones {
            for repo in &clones.repos {
                if let CloneState::Failed(why) = &repo.state {
                    body = body.child(line(
                        SharedString::from(format!("clone-here-failed-{}", repo.key)),
                        Lucide::X,
                        palette.foreground,
                        format!("{}: {why}", repo.full_name),
                        palette,
                    ));
                }
            }
        }
        let footer = self.render_footer(busy, palette, cx);
        let content = [
            title_row(
                "clone-here-close",
                format!("Set up {} on this computer", self.name),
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
            480.,
            palette,
            reveal,
            window,
            cx.listener(|this, _, _, cx| this.close(cx)),
            content,
        )
    }
}

/// The dialog while open, with what the window keeps for it.
pub(super) struct CloneHere {
    pub dialog: Entity<CloneHereDialog>,
    /// The project's first repository, for Run in the cloud (a cloud session runs one).
    cloud_repo: Option<crate::cloud::CloudRepo>,
    /// It clones what the project's folder here lacks (Project settings › This computer): the folder is the
    /// project's already, so Ready only closes it.
    fill_in: bool,
    _events: Subscription,
}

impl CloneHere {
    /// A Gateway project's "+" with no folder of its own here: ask to set it up (design C1).
    pub(super) fn open(
        workspace: &mut Workspace,
        project: &crate::models::project_store::ProjectSummary,
        name: String,
        cloud_repo: Option<crate::cloud::CloudRepo>,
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
        CloneHere::show(workspace, dialog, cloud_repo, false, window, cx);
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
            dialog.chosen_folder = Some(folder);
            dialog.fill_in = true;
            dialog
        });
        CloneHere::show(workspace, dialog, None, true, window, cx);
    }

    fn show(
        workspace: &mut Workspace,
        dialog: Entity<CloneHereDialog>,
        cloud_repo: Option<crate::cloud::CloudRepo>,
        fill_in: bool,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let events = cx.subscribe_in(&dialog, window, |this, dialog, event: &CloneHereEvent, window, cx| {
            match event {
                CloneHereEvent::Closed => this.groups.clone_here = None,
                CloneHereEvent::Cloud => {
                    let repo = this.groups.clone_here.take().and_then(|here| here.cloud_repo);
                    this.cloud_ui.repo = repo.or(this.cloud_ui.repo.take());
                    this.pick_cloud(window, cx);
                }
                CloneHereEvent::Ready(_) if this.groups.clone_here.as_ref().is_some_and(|here| here.fill_in) => {
                    this.groups.clone_here = None;
                }
                CloneHereEvent::Ready(folder) => CloneHere::add_cloned(this, dialog, folder, cx),
            }
            cx.notify();
        });
        workspace.groups.clone_here = Some(CloneHere {
            dialog,
            cloud_repo,
            fill_in,
            _events: events,
        });
        cx.notify();
    }

    /// The repositories are in `folder`: it becomes a Code project, put in the Gateway project once the runner says
    /// its id (`CloneHere::link`), and New session opens in it.
    fn add_cloned(
        workspace: &mut Workspace,
        dialog: &Entity<CloneHereDialog>,
        folder: &std::path::Path,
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
        workspace.groups.clone_here = None;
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

impl CloneHereDialog {
    fn render_footer(&self, busy: bool, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let footer = h_flex()
            .px(px(24.))
            .py(px(16.))
            .gap(px(8.))
            .border_t_1()
            .border_color(palette.border);
        let Some(clones) = &self.clones else {
            return footer
                .when(!self.fill_in, |footer| {
                    footer.child(
                        project_button("clone-here-cloud", "Run in the cloud", false, true, palette)
                            .gap(px(6.))
                            .on_click(cx.listener(|this, _, _, cx| this.cloud(cx))),
                    )
                })
                .child(div().flex_1())
                .child(
                    project_button("clone-here-cancel", "Cancel", false, true, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
                )
                .child(
                    project_button("clone-here-start", clone_label(self.repos.len()), true, true, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                )
                .into_any_element();
        };
        let note = |text: SharedString| {
            h_flex()
                .id("clone-here-note")
                .debug_selector(|| "clone-here-note".into())
                .flex_1()
                .min_w(px(0.))
                .gap(px(8.))
                .items_start()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(palette.faint)
                .child(div().flex_1().min_w(px(0.)).child(text))
        };
        if busy {
            let step = clones.step().unwrap_or_else(|| "Cloning…".into());
            return footer
                .child(note(step.into()))
                .child(project_button("clone-here-cloning", "Cloning…", true, false, palette))
                .into_any_element();
        }
        let failed = clones.failed();
        let some = if failed == 1 {
            "1 repository".to_string()
        } else {
            format!("{failed} repositories")
        };
        footer
            .child(note(
                format!("{some} couldn't be cloned. Retry, or open the project without them.").into(),
            ))
            .child(
                project_button("clone-here-open", "Open project", false, true, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.open(cx))),
            )
            .child(
                project_button("clone-here-retry", "Retry", true, true, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
            )
            .into_any_element()
    }
}
