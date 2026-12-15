//! Remote folder and clone requests for Add a project and New session’s project menu.
//! Paths and Git credentials belong to the selected computer.

use futures::{FutureExt as _, StreamExt as _};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::json;

use super::clone_form::{DEFAULT_PARENT, POLL, clone_field, clone_progress, picked_repo, ready};
use super::sidebar::small_button;
use super::{Workspace, glyph};
use crate::palette::Palette;

/// The open "A folder on <server>" field, and its clone form. It owns its fields, its requests and its poll; the
/// window checks the server is ready before it asks ([`ServerFolderEvent`]), and opens what was added.
pub(super) struct ServerFolder {
    pub(super) machine: String,
    /// The server's name, as the clone form's head names it. The field follows its server's changes itself.
    name: SharedString,
    /// Whether the server's host clones: "Clone a repository" shows only then.
    host_clones: bool,
    pub(super) input: Entity<InputState>,
    pub(super) adding: bool,
    pub(super) problem: Option<SharedString>,
    /// The clone form, once "Clone a repository" was picked.
    pub(super) clone: Option<ServerClone>,
    /// Open in New session's project menu, not under the server's head in the sidebar.
    pub(super) in_menu: bool,
    _subscription: Subscription,
    /// Hears the servers change, and reads its own server's name and host again.
    _server_changes: Task<()>,
}

/// What the field asks of its window.
pub(super) enum ServerFolderEvent {
    /// Enter in the folder field, or Add: add it (`Workspace::add_server_folder`).
    SubmitFolder,
    /// Enter in the clone form, or Clone (`Workspace::start_server_clone`).
    SubmitClone,
    /// The folder was added, or the clone made project `0`: the window opens a new session in it.
    Opened(String),
    /// The close button: the window closes the field, unless a clone runs from it.
    Close,
}

impl EventEmitter<ServerFolderEvent> for ServerFolder {}

/// "Clone a repository on <server>": its fields, and the clone while it runs.
pub(super) struct ServerClone {
    pub(super) source: Entity<InputState>,
    pub(super) parent: Entity<InputState>,
    /// The repository picked from GitHub, by name: Repository shows it, not a field to type in.
    pub(super) picked: Option<SharedString>,
    /// The clone running, by its request id.
    pub(super) running: Option<String>,
    /// Git's stage and percentage, while it runs.
    pub(super) progress: Option<(String, Option<u8>)>,
    pub(super) problem: Option<SharedString>,
    pub(super) uncertain: bool,
    _poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ServerFolder {
    /// A clone runs from this field: it stays open until the clone ends, to show how it went.
    pub(super) fn cloning(&self) -> bool {
        self.clone.as_ref().is_some_and(|clone| clone.running.is_some())
    }

    /// Whether the field is adding its folder or cloning.
    pub(super) fn busy(&self) -> bool {
        self.adding || self.cloning()
    }

    /// The servers changed: the field reads its server's name and whether its host clones again.
    fn server_changed(&mut self, machines: &crate::machines::Machines, cx: &mut Context<Self>) {
        let servers = machines.servers();
        let Some(server) = servers.iter().find(|server| server.id == self.machine) else {
            return;
        };
        let name = SharedString::from(server.name.clone());
        let host_clones = crate::machines::clones(&server.status);
        if self.name != name || self.host_clones != host_clones {
            self.name = name;
            self.host_clones = host_clones;
            cx.notify();
        }
    }

    fn new(
        machine: &str,
        name: &str,
        host_clones: bool,
        in_menu: bool,
        machines: std::sync::Arc<crate::machines::Machines>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let server_changes = cx.spawn(async move |this, cx| {
            let mut changes = machines.subscribe();
            while let Some(change) = changes.next().await {
                // Streamed text alone changes no server's name or host.
                let mut streamed = change.streamed;
                while let Ok(change) = changes.try_recv() {
                    streamed &= change.streamed;
                }
                if streamed {
                    continue;
                }
                if this
                    .update(cx, |folder, cx| folder.server_changed(&machines, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(format!("A folder on {name}: ~/code/app")));
        input.update(cx, |state, cx| state.focus(window, cx));
        let subscription = cx.subscribe_in(&input, window, |folder, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => cx.emit(ServerFolderEvent::SubmitFolder),
            InputEvent::Change => {
                folder.problem = None;
                cx.notify();
            }
            _ => {}
        });
        Self {
            machine: machine.to_string(),
            name: name.to_string().into(),
            host_clones,
            input,
            adding: false,
            problem: None,
            clone: None,
            in_menu,
            _subscription: subscription,
            _server_changes: server_changes,
        }
    }

    /// Adds the folder typed as a project on its server; [`ServerFolderEvent::Opened`] when the server added it.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.input.read(cx).value().trim().to_string();
        if path.is_empty() || self.adding {
            return;
        }
        self.adding = true;
        self.problem = None;
        let answer = crate::machines::get().call(&self.machine, "wb_project_add", json!({ "path": path, "own": true }));
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer
                .map(|answer| answer.unwrap_or_else(|_| Err("The server's answer was lost.".into())))
                .await;
            let _ = this.update(cx, |folder, cx| {
                if !folder.adding {
                    return;
                }
                match answer.and_then(|project| {
                    project["id"]
                        .as_str()
                        .map(str::to_string)
                        .ok_or_else(|| "The server answered something else.".to_string())
                }) {
                    Ok(project) => cx.emit(ServerFolderEvent::Opened(project)),
                    Err(error) => {
                        folder.adding = false;
                        folder.problem = Some(crate::machine_view::plain_error(&error).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows the clone form: Repository, and Into (the server's home folder to start). `name` is the server's.
    fn open_clone(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let saved = crate::paths::clone_parent(Some(&self.machine)).unwrap_or_else(|| DEFAULT_PARENT.to_string());
        let source = cx.new(|cx| InputState::new(window, cx).placeholder("https://… or owner/name"));
        let parent = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(format!("A folder on {name}: ~/code"));
            state.set_value(saved, window, cx);
            state
        });
        let on_input = |folder: &mut ServerFolder,
                        _: &Entity<InputState>,
                        event: &InputEvent,
                        _: &mut Window,
                        cx: &mut Context<Self>| {
            if let InputEvent::PressEnter { .. } = event {
                cx.emit(ServerFolderEvent::SubmitClone);
            } else if let InputEvent::Change = event {
                if let Some(clone) = &mut folder.clone
                    && !clone.uncertain
                {
                    clone.problem = None;
                }
                cx.notify();
            }
        };
        let subscriptions = vec![
            cx.subscribe_in(&source, window, on_input),
            cx.subscribe_in(&parent, window, on_input),
        ];
        source.update(cx, |state, cx| state.focus(window, cx));
        self.problem = None;
        self.clone = Some(ServerClone {
            source,
            picked: None,
            parent,
            running: None,
            progress: None,
            problem: None,
            uncertain: false,
            _poll: None,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// The repository was picked from GitHub by `name`: Repository shows it. Answers the field to fill with its URL.
    pub(super) fn pick(&mut self, name: SharedString) -> Option<Entity<InputState>> {
        let clone = self.clone.as_mut()?;
        clone.picked = Some(name);
        Some(clone.source.clone())
    }

    /// Clones on the field's server and reads git's progress there every `POLL`; [`ServerFolderEvent::Opened`] when
    /// the clone made its project.
    fn start_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let machine = self.machine.clone();
        let Some(clone) = &mut self.clone else {
            return;
        };
        let source = clone.source.read(cx).value().trim().to_string();
        let parent = clone.parent.read(cx).value().trim().to_string();
        if clone.running.is_some() || clone.uncertain || !ready(&source, &parent) {
            return;
        }
        crate::paths::save_clone_parent(Some(&machine), &parent);
        let request = uuid::Uuid::new_v4().to_string();
        clone.running = Some(request.clone());
        clone.progress = None;
        clone.problem = None;
        let poll_machine = machine.clone();
        let poll_request = request.clone();
        clone._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let progress = crate::machines::get()
                    .clone_progress(&poll_machine, &poll_request)
                    .await;
                let alive = this.update(cx, |folder, cx| {
                    let Some(clone) = folder.clone_running(&poll_request) else {
                        return false;
                    };
                    if progress.is_some() {
                        clone.progress = progress;
                        cx.notify();
                    }
                    true
                });
                if !matches!(alive, Ok(true)) {
                    break;
                }
            }
        }));
        cx.spawn_in(window, async move |this, cx| {
            let cloned = crate::machines::get()
                .clone_project(&machine, &source, &parent, &request)
                .await;
            let _ = this.update(cx, |folder, cx| {
                if folder.clone_running(&request).is_none() {
                    return;
                }
                match cloned {
                    Ok(project) => cx.emit(ServerFolderEvent::Opened(project)),
                    Err(error) => {
                        if let Some(clone) = folder.clone_running(&request) {
                            clone.running = None;
                            clone.progress = None;
                            clone._poll = None;
                            // git's own words, as the Nexus app's clone form shows them: an SSH failure here is
                            // the server's git reaching the repository, not this computer reaching the server.
                            clone.uncertain = uncertain_clone(&error);
                            clone.problem = Some(if clone.uncertain {
                                format!("{error} Clone status is unknown. Check the destination on this computer before cloning again.").into()
                            } else { error.into() });
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The open clone form while clone `request` runs from it.
    fn clone_running(&mut self, request: &str) -> Option<&mut ServerClone> {
        self.clone
            .as_mut()
            .filter(|clone| clone.running.as_deref() == Some(request))
    }
}

impl Workspace {
    /// Opens server `machine`'s field in New session's project menu, with the clone form when `clone`.
    pub(super) fn open_server_folder_in_menu(
        &mut self,
        machine: &str,
        clone: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clones.server_cloning(cx) {
            return;
        }
        self.open_server_folder(machine, true, window, cx);
        if clone {
            self.open_server_clone(window, cx);
        }
    }

    /// The server whose field is open in New session's project menu.
    pub(super) fn server_folder_in_menu<'a>(&'a self, cx: &'a App) -> Option<&'a str> {
        self.clones
            .server()
            .map(|folder| folder.read(cx))
            .filter(|folder| folder.in_menu)
            .map(|folder| folder.machine.as_str())
    }

    /// The project menu opens afresh: a field it left open, with no clone running, goes (the picker's `setCloning`).
    pub(super) fn drop_idle_menu_server_folder(&mut self, cx: &App) {
        if self
            .clones
            .server()
            .is_some_and(|folder| folder.read(cx).in_menu && !folder.read(cx).cloning())
        {
            self.clones.close_server();
        }
    }

    pub(super) fn open_server_folder(
        &mut self,
        machine: &str,
        in_menu: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.server_name(machine);
        let host_clones = self.host_clones(machine);
        let machines = self.machine_source.clone();
        let folder = cx.new(|cx| ServerFolder::new(machine, &name, host_clones, in_menu, machines, window, cx));
        let subscriptions = [
            cx.subscribe_in(
                &folder,
                window,
                |this, folder, event: &ServerFolderEvent, window, cx| match event {
                    ServerFolderEvent::SubmitFolder => this.add_server_folder(window, cx),
                    ServerFolderEvent::SubmitClone => this.start_server_clone(window, cx),
                    ServerFolderEvent::Opened(project) => {
                        if !folder.read(cx).in_menu {
                            this.project_dialog = None;
                        }
                        this.clones.close_server();
                        this.refresh_code(cx);
                        this.open_new_code_in(project.clone(), window, cx);
                        cx.notify();
                    }
                    ServerFolderEvent::Close => {
                        if !this.clones.server_cloning(cx) {
                            this.clones.close_server();
                            cx.notify();
                        }
                    }
                },
            ),
            cx.observe(&folder, |_, _, cx| cx.notify()),
        ];
        self.clones.open_server(folder, subscriptions);
        cx.notify();
    }

    fn server_name(&self, machine: &str) -> String {
        self.servers
            .iter()
            .find(|server| server.id == machine)
            .map_or_else(|| "the server".to_string(), |server| server.name.clone())
    }

    /// Whether server `machine`'s host clones a repository.
    fn host_clones(&self, machine: &str) -> bool {
        self.servers
            .iter()
            .any(|server| server.id == machine && crate::machines::clones(&server.status))
    }

    /// The open field, when its server is ready for a request (`clone`: a clone rather than a folder).
    fn ready_server_folder(&self, clone: bool, cx: &App) -> Option<Entity<ServerFolder>> {
        self.clones
            .server()
            .filter(|folder| self.project_target_ready(Some(&folder.read(cx).machine), clone))
            .cloned()
    }

    /// Adds the folder typed as a project on its server, then opens a new session in it.
    pub(super) fn add_server_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(folder) = self.ready_server_folder(false, cx) {
            folder.update(cx, |folder, cx| folder.add(window, cx));
        }
    }

    /// Shows the clone form in the open field: Repository, and Into (the server's home folder to start).
    pub(super) fn open_server_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.clones.server().cloned() else {
            return;
        };
        let name = self.server_name(&folder.read(cx).machine);
        folder.update(cx, |folder, cx| folder.open_clone(&name, window, cx));
    }

    /// Clones on the field's server, and opens the clone when it ends.
    pub(super) fn start_server_clone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(folder) = self.ready_server_folder(true, cx) {
            folder.update(cx, |folder, cx| folder.start_clone(window, cx));
        }
    }

    /// The field for server `machine`, while it is open there: under its head in the sidebar, or in New session's
    /// project menu when `in_menu`. The caller places it.
    pub(super) fn server_folder_for(&self, machine: &str, in_menu: bool, cx: &App) -> Option<Entity<ServerFolder>> {
        self.clones
            .server()
            .filter(|folder| {
                let folder = folder.read(cx);
                folder.machine == machine && folder.in_menu == in_menu
            })
            .cloned()
    }
}

/// The field: a folder on the server with Add, and Clone a repository when its host clones; or, once that was picked,
/// the clone form. Add and Clone ask the window, as Enter does; the close button too ([`ServerFolderEvent`]).
impl Render for ServerFolder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = crate::pages::palette(cx);
        let close = small_button("server-folder-close", Lucide::X, palette)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(ServerFolderEvent::Close)));
        if let Some(clone) = &self.clone {
            return render_server_clone(clone, &self.name, close, palette, cx);
        }
        let add = div()
            .id("server-folder-add")
            .px(px(8.))
            .h(px(24.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .text_xs()
            .text_color(palette.foreground)
            .bg(palette.selected)
            .when(!self.adding, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ServerFolderEvent::SubmitFolder)))
            })
            .child(if self.adding { "Adding…" } else { "Add" });
        let clone_link = h_flex()
            .id("server-clone-open")
            .h(px(24.))
            .px(px(4.))
            .gap(px(6.))
            .rounded(px(6.))
            .text_xs()
            .text_color(palette.muted)
            .cursor_pointer()
            .hover(|style| style.bg(palette.hover).text_color(palette.foreground))
            .child(glyph(Lucide::GitBranch, palette.icon).size(px(13.)))
            .child("Clone a repository")
            .on_click(cx.listener(|folder, _, window, cx| {
                let name = folder.name.clone();
                folder.open_clone(&name, window, cx);
            }));
        v_flex()
            .px(px(8.))
            .py(px(4.))
            .gap(px(4.))
            .child(
                h_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .h(px(28.))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .bg(palette.hover)
                            .font_family("monospace")
                            .text_size(px(12.))
                            .child(Input::new(&self.input).appearance(false)),
                    )
                    .child(add)
                    .child(close),
            )
            .children(
                self.problem
                    .clone()
                    .map(|problem| div().text_xs().text_color(palette.destructive).child(problem)),
            )
            .when(self.host_clones, |field| field.child(clone_link))
            .into_any_element()
    }
}

/// "Clone a repository on <server>": Repository, Into, git's progress while it runs, why it failed, and Clone.
fn render_server_clone(
    clone: &ServerClone,
    name: &str,
    close: Stateful<Div>,
    palette: Palette,
    cx: &Context<ServerFolder>,
) -> AnyElement {
    let running = clone.running.is_some();
    let can_clone = !running
        && !clone.uncertain
        && ready(
            clone.source.read(cx).value().as_ref(),
            clone.parent.read(cx).value().as_ref(),
        );
    let clone_button = div()
        .id("server-clone-go")
        .flex_none()
        .px(px(12.))
        .h(px(28.))
        .flex()
        .items_center()
        .rounded(px(6.))
        .border_1()
        .border_color(palette.border)
        .text_color(if can_clone { palette.foreground } else { palette.faint })
        .when(can_clone, |button| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ServerFolderEvent::SubmitClone)))
        })
        .child(if running { "Cloning…" } else { "Clone" });
    v_flex()
        .mx(px(8.))
        .my(px(4.))
        .p(px(8.))
        .gap(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(palette.border)
        .text_size(px(13.))
        .child(
            h_flex()
                .gap(px(8.))
                .text_color(palette.foreground)
                .child(glyph(Lucide::GitBranch, palette.icon).size(px(15.)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .child(format!("Clone a repository on {name}")),
                )
                .when(!running, |head| head.child(close)),
        )
        .child(match &clone.picked {
            Some(name) => picked_repo(name.clone(), palette),
            None => clone_field("Repository", &clone.source, running, palette),
        })
        .child(clone_field("Into", &clone.parent, running, palette))
        .when(running, |body| {
            body.child(clone_progress(clone.progress.as_ref(), palette))
        })
        .when_some(clone.problem.clone(), |body, problem| {
            body.child(div().text_xs().text_color(palette.destructive).child(problem))
        })
        .child(h_flex().justify_end().child(clone_button))
        .into_any_element()
}

/// A lost transport reply does not prove that Git stopped on the remote computer.
fn uncertain_clone(error: &str) -> bool {
    let error = error.to_lowercase();
    ["lost", "closed", "disconnected", "timed out", "not connected"]
        .iter()
        .any(|part| error.contains(part))
}

#[cfg(test)]
mod tests {
    use super::uncertain_clone;
    #[test]
    fn a_lost_reply_blocks_retry_but_a_git_refusal_can_be_retried() {
        assert!(uncertain_clone("The server's answer was lost."));
        assert!(uncertain_clone("Connection closed"));
        assert!(!uncertain_clone("Permission denied (publickey)."));
        assert!(!uncertain_clone("destination path already exists"));
    }
}
