//! New project: one dialog with a name, Acme or Only me, the organization's linked repositories, and people and teams.
//! It opens from the "+" by Projects and from the palette (`sidebar_groups.rs`), in both modes. The dialog is its own
//! view: it holds its fields and reads its lists. Saving is the projects model's (`models/project_writes.rs`); the
//! dialog shows its steps and what is missing. In Local mode the dialog reads the same lists but Create is off, with the
//! unavailable line, and a Folder field: "Make it on this computer" asks the window to add that folder as a Code project
//! (as Open a folder does) and open a new session in it with the full home (`DialogEvent::MakeHere`). Local mode never
//! sends a project write.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use serde_json::Value;

use crate::models::gateway_projects::ProjectsGateway;
use crate::models::local_clone::{Cloner, LocalClones, git_cloner};
use crate::models::project_create::{
    Access, Candidate, Draft, LinkedRepo, MemberPick, MemberRole, Owner, Subject, access, parse_linked, parse_people,
    parse_teams,
};
use crate::models::projects_mode::ProjectsMode;
use crate::pages::PageId;

/// A list the dialog reads when it opens.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Load<T> {
    Loading,
    Ready(T),
    Failed(SharedString),
}

/// Why a list did not read.
pub(super) fn failed<T>(error: nexus_client::Error, what: &str) -> Load<T> {
    Load::Failed(if crate::models::project_store::offline(&error) {
        "Nexus couldn't reach the Gateway.".into()
    } else {
        what.to_string().into()
    })
}

/// Whether the dialog reads the person's GitHub repositories again when it opens: unless a list is already in hand. A
/// cached "not connected" or failure is from before; GitHub may be connected since, and a stale answer would say
/// "Connect GitHub" to someone who is connected.
pub(super) fn read_github_again<T, E>(cached: &Option<Result<T, E>>) -> bool {
    !matches!(cached, Some(Ok(_)))
}

/// Which picker is open under its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Picker {
    Repos,
    People,
}

/// Who opens the dialog, read when it opens: the dialog goes with the account (`ProjectsEvent::Reset`).
#[derive(Clone, Debug, Default)]
pub(super) struct Who {
    /// The organization's name as the person reads it.
    pub org: String,
    /// A personal organization: its projects are only the person's.
    pub personal_org: bool,
    /// An owner or admin of the organization.
    pub admin: bool,
    /// The person's name, else their email.
    pub name: String,
    /// The person's id, left out of the people picker.
    pub id: Option<String>,
}

/// What the dialog asks of the window.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum DialogEvent {
    /// It closed.
    Closed,
    /// It closed for the made project: its group opens.
    OpenProject(String),
    /// A Settings page opens; the dialog closed unless it saves.
    OpenSettings { page: PageId, closed: bool },
    /// Local mode's "Make it on this computer": the window adds `folder` as a Code project, then calls `made_here`, or
    /// `folder_refused` with why it could not.
    MakeHere(PathBuf),
}

/// A folder name from a project's name: path separators and the other characters a folder can't hold become "-", and
/// a name with nothing left is "project".
pub(super) fn folder_name(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '\0') { '-' } else { c })
        .collect();
    let safe = safe.trim().to_string();
    if safe.is_empty() || safe.chars().all(|c| c == '.') {
        "project".into()
    } else {
        safe
    }
}

/// Where "Make it on this computer" puts a project by default: a folder named for it in the app's own projects folder
/// (`<data dir>/projects/<name>`). The folder's name is the project's name, as Open a folder names it.
pub(super) fn default_project_folder(name: &str) -> Option<PathBuf> {
    crate::paths::data_dir().map(|data| data.join("projects").join(folder_name(name)))
}

pub(super) struct NewProjectDialog {
    pub name: Entity<InputState>,
    /// The open picker's search.
    pub search: Entity<InputState>,
    pub owner: Owner,
    pub repos: Vec<LinkedRepo>,
    pub members: Vec<MemberPick>,
    /// Everyone in the organization is picked, with this role (`new_project_people.rs`).
    pub everyone: Option<MemberRole>,
    pub picker: Option<Picker>,
    /// The member whose role menu is open, by id.
    pub role_menu: Option<String>,
    pub linked: Load<Vec<LinkedRepo>>,
    pub people: Load<Vec<Candidate>>,
    pub teams: Load<Vec<Candidate>>,
    pub who: Who,
    /// When the dialog opened: its fade-in counts from here (`dialog_reveal`).
    pub opened: std::time::Instant,
    /// Local mode: the folder the person chose with Choose…. Until then the folder follows the name
    /// (`default_project_folder`).
    pub chosen_folder: Option<PathBuf>,
    /// Local mode: why the folder could not be made, under the Folder field.
    pub folder_error: Option<SharedString>,
    /// Local mode: the picked repositories' clones into the folder, once "Make it on this computer" starts them
    /// (`new_project_clone.rs`).
    pub clones: Option<LocalClones>,
    /// What clones a repository: git, or a test's stand-in.
    pub cloner: Cloner,
    /// Git's last word on the running clone, for its chip.
    pub(super) clone_seen: Arc<Mutex<Option<(String, Option<u8>)>>>,
    pub(super) clone_task: Option<Task<()>>,
    /// The repositories the person's GitHub sign-in reads, by `owner/name` (`Cloud::repos`): None until known.
    seen: Option<Result<Vec<String>, SharedString>>,
    pub mode: Entity<ProjectsMode>,
    gateway: Option<Rc<dyn ProjectsGateway>>,
    restore: Option<FocusHandle>,
    _tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DialogEvent> for NewProjectDialog {}

impl NewProjectDialog {
    /// The dialog for `who`, saving through `mode` and `gateway`. `seen` is what the window already read of the
    /// person's GitHub repositories; unless it is a list, the dialog reads it again (`read_github_again`).
    pub fn new(
        who: Who,
        seen: Option<Result<Vec<String>, SharedString>>,
        mode: Entity<ProjectsMode>,
        gateway: Option<Rc<dyn ProjectsGateway>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let restore = window.focused(cx);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name it, like Checkout"));
        let search = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&name, window, |this, _, event: &InputEvent, window, cx| match event {
                // A new name drops the refusal of the last one: nothing was made.
                InputEvent::Change => {
                    this.mode.update(cx, |mode, _| mode.drop_refused_create());
                    cx.notify();
                }
                // Local mode: Enter takes the one action that is on, as the old name field did.
                InputEvent::PressEnter { .. } if this.local(cx) => this.make_here(cx),
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&search, window, |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.observe(&mode, |_, _, cx| cx.notify()),
        ];
        let mut tasks = Vec::new();
        if let Some(gateway) = &gateway {
            use nexus_client::projects::{LINKED_REPOS, ORG_MEMBERS, TEAMS};
            for path in [LINKED_REPOS, ORG_MEMBERS, TEAMS] {
                let request = gateway.read(path);
                tasks.push(cx.spawn(async move |this, cx| {
                    let answer = request.await;
                    let _ = this.update(cx, |this, cx| this.read(path, answer, cx));
                }));
            }
        }
        // What the person's GitHub sign-in can read marks the repositories it can't (`project_create::access`).
        // A stale "not connected" or failure is dropped while the read runs, so it shows nothing it no longer knows.
        let mut seen = seen;
        if read_github_again(&seen)
            && let Some(read) = read_seen(cx)
        {
            seen = None;
            tasks.push(read);
        }
        // A finished or refused save from an earlier dialog is not this one's.
        mode.update(cx, |mode, _| mode.drop_create());
        name.update(cx, |state, cx| state.focus(window, cx));
        Self {
            name,
            search,
            owner: Owner::Company,
            repos: Vec::new(),
            members: Vec::new(),
            everyone: None,
            picker: None,
            role_menu: None,
            linked: Load::Loading,
            people: Load::Loading,
            teams: Load::Loading,
            who,
            opened: cx.background_executor().now(),
            chosen_folder: None,
            folder_error: None,
            clones: None,
            cloner: git_cloner(|| crate::code_run::agent_env().remove("PATH").unwrap_or_default()),
            clone_seen: Arc::default(),
            clone_task: None,
            seen,
            mode,
            gateway,
            restore,
            _tasks: tasks,
            _subscriptions: subscriptions,
        }
    }

    fn read(&mut self, path: &str, answer: nexus_client::Result<Value>, cx: &mut Context<Self>) {
        let list = "Couldn't read the list.";
        match path {
            nexus_client::projects::LINKED_REPOS => {
                self.linked = answer
                    .map(|value| Load::Ready(parse_linked(&value)))
                    .unwrap_or_else(|error| failed(error, list))
            }
            nexus_client::projects::ORG_MEMBERS => {
                self.people = answer
                    .map(|value| Load::Ready(parse_people(&value)))
                    .unwrap_or_else(|error| failed(error, list))
            }
            _ => {
                self.teams = answer
                    .map(|value| Load::Ready(parse_teams(&value)))
                    .unwrap_or_else(|error| failed(error, list))
            }
        }
        cx.notify();
    }

    pub fn picked_repo(&self, key: &str) -> bool {
        self.repos.iter().any(|repo| repo.key == key)
    }

    pub fn picked_member(&self, id: &str) -> bool {
        self.members.iter().any(|member| member.who.id == id)
    }

    /// Close the dialog. Not while it saves; a made project's missing steps stay on its group.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.let_go(window, cx) {
            cx.emit(DialogEvent::Closed);
        }
    }

    /// Forget the save and give the focus back, unless it saves. True when the dialog may go.
    fn let_go(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.cloning() || !self.mode.update(cx, |mode, _| mode.drop_create()) {
            return false;
        }
        if let Some(restore) = self.restore.take() {
            restore.focus(window, cx);
        }
        true
    }

    /// Close (unless it saves), then open a Settings page: Repositories, or Cloud to connect GitHub.
    pub fn open_settings(&mut self, page: PageId, window: &mut Window, cx: &mut Context<Self>) {
        let closed = self.let_go(window, cx);
        cx.emit(DialogEvent::OpenSettings { page, closed });
    }

    pub fn set_owner(&mut self, owner: Owner, cx: &mut Context<Self>) {
        if self.locked(cx) {
            return;
        }
        self.owner = owner;
        if owner == Owner::Personal && self.picker == Some(Picker::People) {
            self.picker = None;
        }
        // A limit is per owner: the other may still have room.
        self.mode.update(cx, |mode, _| {
            if mode.creating().is_some_and(|creating| creating.project.is_none()) {
                mode.drop_create();
            }
        });
        cx.notify();
    }

    /// A press outside `picker` and its field closes it, as a menu does.
    pub fn close_picker(&mut self, picker: Picker, cx: &mut Context<Self>) {
        if self.picker == Some(picker) {
            self.picker = None;
            cx.notify();
        }
    }

    /// Open or close a picker under its field, with an empty search.
    pub fn toggle_picker(&mut self, picker: Picker, window: &mut Window, cx: &mut Context<Self>) {
        if self.locked(cx) {
            return;
        }
        self.role_menu = None;
        if self.picker == Some(picker) {
            self.picker = None;
        } else {
            self.picker = Some(picker);
            self.search.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Pick or unpick a linked repository. One the person's GitHub can't read stays unpicked.
    pub fn toggle_repo(&mut self, repo: LinkedRepo, cx: &mut Context<Self>) {
        if self.locked(cx) || self.repo_access(&repo.full_name) == Access::Unreadable {
            return;
        }
        if self.picked_repo(&repo.key) {
            self.repos.retain(|picked| picked.key != repo.key);
        } else {
            self.repos.push(repo);
        }
        cx.notify();
    }

    /// Add a person or a team as a member, or take them off. The picker stays open for the next one. A person is
    /// already in Everyone while it is picked.
    pub fn toggle_member(&mut self, who: Candidate, cx: &mut Context<Self>) {
        if self.locked(cx) || (self.everyone.is_some() && who.subject == Subject::Person) {
            return;
        }
        if self.picked_member(&who.id) {
            self.members.retain(|member| member.who.id != who.id);
        } else {
            self.members.push(MemberPick {
                who,
                role: MemberRole::Member,
            });
        }
        cx.notify();
    }

    pub fn set_role(&mut self, id: &str, role: MemberRole, cx: &mut Context<Self>) {
        if self.locked(cx) {
            return;
        }
        if let Some(member) = self.members.iter_mut().find(|member| member.who.id == id) {
            member.role = role;
        }
        self.role_menu = None;
        cx.notify();
    }

    pub fn toggle_role_menu(&mut self, id: &str, cx: &mut Context<Self>) {
        self.role_menu = (self.role_menu.as_deref() != Some(id)).then(|| id.to_string());
        cx.notify();
    }

    /// The fields stay as they are while the save runs and once the project is made.
    /// No field changes: a save runs, or the clones started (their folder and repositories are set).
    pub fn locked(&self, cx: &App) -> bool {
        self.mode.read(cx).create_locked() || self.clones.is_some()
    }

    /// `full_name`'s access for the person (`project_create::access`).
    pub fn repo_access(&self, full_name: &str) -> Access {
        access(full_name, self.seen.as_ref().and_then(|seen| seen.as_deref().ok()))
    }

    /// No GitHub sign-in to tell which repositories the person can read.
    pub fn github_unknown(&self) -> bool {
        matches!(&self.seen, Some(Err(error)) if error.as_ref() == crate::cloud::GITHUB_NOT_CONNECTED)
    }

    /// Local mode: the organization's Gateway has projects off.
    pub fn local(&self, cx: &App) -> bool {
        !self.mode.read(cx).mode().gateway()
    }

    /// Local mode: Create is off with the unavailable line (`models/projects_mode.rs`). None in Gateway mode.
    pub fn local_reason(&self, cx: &App) -> Option<SharedString> {
        self.local(cx)
            .then(|| crate::projects_mode::unavailable_line(&self.who.org).into())
    }

    /// Whether "Make it on this computer" is on: Local mode, the name has text, and there is a folder for it.
    pub fn can_make_here(&self, cx: &App) -> bool {
        self.local(cx) && !self.name.read(cx).value().trim().is_empty() && self.folder(cx).is_some()
    }

    /// Local mode: the new project's folder. The one chosen with Choose…, else one named for the project in the app's
    /// projects folder (`default_project_folder`).
    pub fn folder(&self, cx: &App) -> Option<PathBuf> {
        self.chosen_folder
            .clone()
            .or_else(|| default_project_folder(self.name.read(cx).value().as_ref()))
    }

    /// Choose…: the system's folder picker. The folder picked is the project's, and the name no longer moves it.
    pub fn choose_folder(&mut self, cx: &mut Context<Self>) {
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

    /// "Make it on this computer": the picked repositories are cloned into the folder first (`new_project_clone.rs`),
    /// then the window adds the folder as a Code project (`DialogEvent::MakeHere`). The owner and people wait for cloud
    /// projects; nothing is sent to the Gateway.
    pub fn make_here(&mut self, cx: &mut Context<Self>) {
        if !self.can_make_here(cx) || self.clones.is_some() {
            return;
        }
        let Some(folder) = self.folder(cx) else {
            return;
        };
        if self.repos.is_empty() {
            cx.emit(DialogEvent::MakeHere(folder));
        } else {
            self.start_clones(folder, cx);
        }
    }

    /// The window could not make the folder's project: the dialog stays open and says why.
    pub fn folder_refused(&mut self, why: SharedString, cx: &mut Context<Self>) {
        self.folder_error = Some(why);
        cx.notify();
    }

    /// The folder's project was added: the focus goes back, and the window closes the dialog.
    pub fn made_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(restore) = self.restore.take() {
            restore.focus(window, cx);
        }
    }

    /// Why Create is off, if it is.
    pub fn blocked(&self, cx: &App) -> Option<&'static str> {
        if self.local(cx) {
            return Some("");
        }
        let mode = self.mode.read(cx);
        if mode.offline() {
            return Some("You're offline. Create waits until Nexus reconnects.");
        }
        if self.name.read(cx).value().trim().is_empty() {
            return Some("");
        }
        if mode
            .creating()
            .is_some_and(|creating| creating.busy() || creating.refused.as_ref().is_some_and(|(_, name)| !name))
        {
            return Some("");
        }
        None
    }

    /// Create: the name, the owner, the repositories and the members, as one operation.
    pub fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked(cx).is_some() || self.locked(cx) {
            return;
        }
        self.picker = None;
        self.role_menu = None;
        let draft = Draft {
            name: self.name.read(cx).value().trim().to_string(),
            owner: self.owner,
            repos: self.repos.clone(),
            members: self.draft_members(),
        };
        let (personal_org, org, gateway) = (self.who.personal_org, self.who.org.clone(), self.gateway.clone());
        self.mode
            .update(cx, |mode, cx| mode.start_create(draft, personal_org, org, gateway, cx));
    }

    /// "Open project": the made project, with its missing steps kept on its group.
    pub fn open_partial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self
            .mode
            .read(cx)
            .creating()
            .and_then(|creating| creating.project.as_ref())
            .map(|project| project.id.clone())
        else {
            return;
        };
        if self.let_go(window, cx) {
            cx.emit(DialogEvent::OpenProject(id));
        }
    }

    /// Esc closes the open picker or role menu, then the dialog.
    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.role_menu.take().is_some() || self.picker.take().is_some() {
            cx.notify();
        } else {
            self.close(window, cx);
        }
    }
}

/// Read what the person's GitHub sign-in lists, off the UI thread (`cloud_view::on_runtime`'s way).
fn read_seen(cx: &mut Context<NewProjectDialog>) -> Option<Task<()>> {
    let cloud = crate::cloud::get()?;
    let (answer, answered) = futures::channel::oneshot::channel();
    crate::code_run::runtime().spawn(async move {
        let _ = answer.send(cloud.repos(None).await);
    });
    Some(cx.spawn(async move |this, cx| {
        if let Ok(repos) = answered.await {
            let _ = this.update(cx, |this, cx| {
                this.seen = Some(
                    repos
                        .map(|repos| repos.into_iter().map(|repo| repo.name).collect())
                        .map_err(SharedString::from),
                );
                cx.notify();
            });
        }
    }))
}
