//! Cloud sessions on the Code screen, as the Nexus app's `new-session.tsx`, `cloud-ui.tsx`, `cloud-repos.tsx` and
//! `archive.ts` draw them: Cloud in the new session's "where it runs" menu, the card that stands in for the composer
//! until the setup is done, the repository picker, the session's machine coming up (one line above the composer with
//! its step or the queue's line, Try again and End), waking a sleeping one for a message (its row and Wake are
//! `cloud_asleep.rs`'s), the messages typed while it starts, and the end of a cloud session, which deletes its machine after asking when it holds
//! commits that are on no remote. The lifecycle itself is `crate::cloud`'s.

use crate::workspace::overlay::{Overlay, OverlaySlot};
use std::collections::HashSet;

use futures::channel::oneshot;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::cloud_start::StepKind;
use nexus_workbench::event::SessionAgent;

use super::cloud_default::InProject;
use super::cloud_ending::{self, Ending};
use super::cloud_questions::{Question, Questions};
use super::cloud_start_account::{self, StartOn};
use super::cloud_starts::{CloudStarts, Starting};
use super::code_dock::text_button;
use super::code_view::{ASLEEP_UNREAD, CodeView};
use super::new_code::LaunchMenu;
use super::queued_edit::WaitingPlace;
use super::runs::Runs;
use super::{SettingsSection, View, Workspace, glyph, row_exit};
use crate::cloud::setup_line::{self, Blocker};
use crate::cloud::waiting::{Message, Push, Waiting};
use crate::cloud::words::{self, Check, End, StartLine};
use crate::cloud::{CloudAccount, CloudRepo, CloudStart};
use crate::code_run::{CodeEvent, NewSession};
use crate::i18n::tr;
use crate::machines::{CloudView, HistoryRead, NOT_HERE};
use crate::pages::ui;
use crate::pages::{CloudRevision, PageId};
use crate::palette::Palette;
use crate::session_key::{Hold, Known, Route, SessionKey};
use crate::session_model::{CloudSessions, Event, Listed};
use crate::ui::format::elapsed_clock;

/// Why a cloud session cannot start while it has no repository.
const PICK_FIRST: &str = "Pick a repository first.";

/// The Cloud settings link belongs to a specific refusal, not to other notes that mention GitHub.
fn github_setup_refusal(line: &str) -> bool {
    [
        "github_connection_required",
        "connection_required",
        "connection_expired",
    ]
    .into_iter()
    .filter_map(|code| words::refusal(0, code))
    .any(|refusal| refusal == line)
}

/// Machine actions stay on the machine until a pending start has stopped.
fn use_machine_actions(state: crate::cloud::CloudState, start_failed: bool) -> bool {
    !start_failed || state != crate::cloud::CloudState::Gone
}

pub(super) type GithubRead = Option<Result<std::rc::Rc<nexus_cloud::desktop::RepositoryList>, SharedString>>;

/// The cloud parts of the Code screen.
pub(super) struct CloudUi {
    /// Cloud is picked in the new session's "where it runs" menu.
    pub on: bool,
    /// The repository picked for the new cloud session.
    pub repo: Option<CloudRepo>,
    /// A repository picked to run where it has no copy: the new session offers to clone it there, or to run it in
    /// the cloud. The dialog's view owns the repository and its place (`missing_dialog.rs`).
    pub missing: Option<super::missing_dialog::Missing>,
    /// The Gateway project New session is in, for its cloud default (`cloud_default.rs`). Gateway mode only.
    pub project: Option<super::cloud_default::InProject>,
    /// The person picked where this new session runs: the project's default no longer moves it.
    pub run_picked: bool,
    pub(super) repos: GithubRead,
    pub(super) account_revision: CloudRevision,
    repos_revision: CloudRevision,
    search: Entity<InputState>,
    pub query: String,
    /// The project menu's lit row, for Up, Down and Enter from its search (`project_picks`).
    pub cursor: usize,
    /// The project menu's list, scrolled to the lit row.
    pub list_scroll: ScrollHandle,
    /// The project menu's scope while something is typed: all rows, the projects, or GitHub's repositories.
    pub scope: super::project_menu::Scope,
    /// The project menu shows every GitHub repository, not only the latest pushed ("Show all").
    pub github_all: bool,
    /// All Connect buttons in this window share the active attempt and its cancellation handle.
    pub github_wait: Option<(CloudRevision, Task<()>)>,
    /// The person's cloud setup on this computer (`cloud_account`).
    pub account: Option<Result<CloudAccount, SharedString>>,
    /// The cloud approval a held start waits for (`cloud_start_account.rs`).
    pub approval: Option<cloud_start_account::Held>,
    /// An open cloud session asked for `account` already (`account_names.rs`).
    pub account_asked: bool,
    /// The questions before machines go with commits that are on no remote, one per machine (`cloud_questions.rs`).
    pub questions: Questions,
    /// The machines on their way out, whose rows have left (`cloud_ending.rs`).
    pub ending: Ending,
    /// The new cloud sessions starting now (`cloud_starts.rs`): ending one drops its waiting messages.
    pub starts: CloudStarts,
    /// Their copies on disk, for the next launch (`cloud_saved.rs`).
    pub saved: super::cloud_saved::SavedStarts,
    /// The stopped start, by its draft, whose Start again asks first: it uses a new machine.
    start_again: Option<String>,
    /// A start that failed while another view was open: its messages wait here for New session, so they are not lost.
    kept: Option<KeptStart>,
    /// The last refusal shown after returning the draft to this computer.
    refusal_note: Option<RefusalNote>,
    /// The open session whose machine was seen asleep: its tabs read it again once it answers (`cloud_asleep.rs`).
    pub slept: Option<String>,
    /// The cloud machines, and the messages sent to their sessions by id, each until its session's own state shows it
    /// (`session_model.rs`, `outgoing.rs`). It changes only through [`Workspace::cloud_event`]; the views only read it.
    pub sessions: CloudSessions,
    /// Messages held on this computer behind one on its way, not sent yet (`held_back.rs`).
    pub held: nexus_desktop_sessions::held_back::HeldBack,
    /// The Codex codes whose page opened already (`cloud_codex.rs`).
    pub codex_pages: super::cloud_codex::OpenedPages,
    _search: Subscription,
}

struct RefusalNote {
    text: SharedString,
    github: bool,
}

/// The words of a cloud start that failed: its first message and the ones that waited behind it, with their files.
#[derive(Debug)]
struct KeptStart {
    refusal: Option<String>,
    repo: String,
    text: String,
    attachments: crate::attachments::Draft,
}

/// What a note says when the waiting queue is full.
pub(super) fn waiting_full_note() -> String {
    format!(
        "Up to {} messages can wait while the machine starts.",
        crate::cloud::waiting::MAX_WAITING
    )
}

/// The failed `start`'s messages in one piece, in order, as Edit puts them in the composer. Its queue ends.
fn keep_start(start: &CloudStart) -> KeptStart {
    let mut kept = KeptStart {
        refusal: None,
        repo: start.repo.clone(),
        text: start.new.text.clone(),
        attachments: start.new.attachments.clone(),
    };
    for message in start.waiting.take_all() {
        kept.text = [kept.text.as_str(), message.text.as_str()]
            .into_iter()
            .filter(|text| !text.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        kept.attachments.images.extend(message.attachments.images);
        kept.attachments.files.extend(message.attachments.files);
    }
    start.waiting.end();
    kept.attachments.upload = None;
    kept
}

impl CloudUi {
    /// `machine` is gone with its sessions `ids`: no question waits, and nothing is held for them. The model forgets
    /// it through its own event ([`Event::Gone`]).
    pub(super) fn forget(&mut self, machine: &str, ids: &HashSet<String>) {
        self.questions.answered(machine);
        // A deleted session no longer waits for its machine to answer after a sleep (`cloud_asleep.rs`).
        self.slept = self.slept.take().filter(|id| !ids.contains(id));
        for id in ids {
            self.held.forget(id);
        }
    }

    /// Whether a message sent to `session` now stays here, held back: one is on its way, or others are held already.
    pub(super) fn holds_back(&self, session: &str) -> bool {
        self.sessions.outgoing().waiting(session).next().is_some() || self.held.holds(session)
    }

    /// Forget the old owner's setup, repository choices and starts. Invalidate outstanding reads, even on re-entry.
    pub(super) fn reset_repos(&mut self) {
        self.account_revision = CloudRevision::next();
        self.repos_revision = CloudRevision::next();
        self.github_wait = None;
        self.account = None;
        self.missing = None;
        self.project = None;
        self.repo = None;
        self.repos = None;
        self.refusal_note = None;
        self.kept = None;
        self.start_again = None;
        self.approval = None;
        self.saved.leave(&self.starts);
        self.starts.clear();
    }

    pub fn new(machines: Vec<CloudView>, window: &mut Window, cx: &mut Context<Workspace>) -> CloudUi {
        let mut sessions = CloudSessions::default();
        sessions.apply(Event::Machines(machines));
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search projects and repositories, or paste a URL"));
        let subscription = cx.subscribe(&search, |this: &mut Workspace, input, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                let query = input.read(cx).value().to_string();
                // A new search lights its first row.
                if super::picker_navigation::query_changed(&mut this.cloud_ui.query, &query) {
                    this.cloud_ui.cursor = 0;
                }
                cx.notify();
            }
        });
        CloudUi {
            on: false,
            repo: None,
            missing: None,
            project: None,
            run_picked: false,
            repos: None,
            account_revision: CloudRevision::next(),
            repos_revision: CloudRevision::next(),
            search,
            query: String::new(),
            cursor: 0,
            list_scroll: ScrollHandle::new(),
            scope: Default::default(),
            github_all: false,
            github_wait: None,
            account: None,
            approval: None,
            account_asked: false,
            questions: Questions::default(),
            ending: Ending::default(),
            starts: CloudStarts::default(),
            saved: Default::default(),
            start_again: None,
            kept: None,
            refusal_note: None,
            slept: None,
            sessions,
            held: Default::default(),
            codex_pages: Default::default(),
            _search: subscription,
        }
    }
}

/// Under the running step, one line each: the finished steps with their times, then the host's next step, which waits.
/// `agent` is the session's, for the agent's step.
fn done_steps(steps: &crate::cloud::StartShown, agent: Option<SessionAgent>, palette: Palette) -> Option<Div> {
    if steps.done.is_empty() && steps.next.is_none() {
        return None;
    }
    let line = |dot: Div, label: String| {
        h_flex()
            .w_full()
            .min_w(px(0.))
            .gap(px(8.))
            .child(dot.flex_none().size(px(5.)).rounded_full())
            .child(div().min_w(px(0.)).truncate().child(label))
    };
    let done = steps.done.iter().map(|(step, took)| {
        line(div().bg(palette.faint), tr(step).to_string())
            .text_color(palette.muted)
            .child(div().flex_none().text_color(palette.faint).child(elapsed_clock(*took)))
    });
    let next = steps.next.map(|kind| {
        let words = tr(crate::cloud::waiting_words(kind)).to_string();
        let words = match (kind, agent) {
            (StepKind::Agent, Some(agent)) => {
                tr("Starting {agent}").replace("{agent}", nexus_workbench::driver::label(agent))
            }
            _ => words,
        };
        line(div().border_1().border_color(palette.faint), words)
            .debug_selector(|| "cloud-start-next".into())
            .text_color(palette.faint)
    });
    Some(
        v_flex()
            .debug_selector(|| "cloud-start-done".into())
            .w_full()
            // Under the step's name: past the row's inset, its dot and the gap after it.
            .pl(px(19.))
            .pr(px(4.))
            .gap(px(2.))
            .text_size(px(12.))
            .children(done)
            .children(next),
    )
}

/// What the first message says while its machine comes up, with how long a start usually takes once that is known.
pub(super) fn sends_when_ready(start: Option<&CloudStart>) -> String {
    let sends = tr(words::SENDS_WHEN_READY);
    match start.and_then(|start| start.run.usual_minutes()) {
        Some(minutes) => format!(
            "{sends} · {}",
            tr("usually about {minutes} min").replace("{minutes}", &minutes.to_string())
        ),
        None => sends.to_string(),
    }
}

/// Runs `work` on the runtime the cloud machines use, and hands its answer to `then` on the UI thread.
pub(super) fn on_runtime<T: Send + 'static>(
    window: &mut Window,
    cx: &mut Context<Workspace>,
    work: impl Future<Output = T> + Send + 'static,
    then: impl FnOnce(&mut Workspace, T, &mut Window, &mut Context<Workspace>) + 'static,
) {
    let (answer, answered) = oneshot::channel();
    crate::code_run::runtime().spawn(async move {
        let _ = answer.send(work.await);
    });
    cx.spawn_in(window, async move |this, cx| {
        if let Ok(value) = answered.await {
            let _ = this.update_in(cx, |this, window, cx| {
                then(this, value, window, cx);
                cx.notify();
            });
        }
    })
    .detach();
}

/// A different person can use the same organization.
pub(super) fn new_owner(before: Option<&crate::gateway::Account>, next: &crate::gateway::Account) -> bool {
    before.is_none_or(|old| old.org != next.org || old.person_id != next.person_id || old.user_id != next.user_id)
}

pub(super) struct CloudRead {
    owner: crate::gateway::identity::Identity,
    revision: CloudRevision,
}

impl CloudRead {
    fn start(owner: crate::gateway::identity::Identity, revision: &mut CloudRevision) -> Self {
        *revision = CloudRevision::next();
        Self {
            owner,
            revision: *revision,
        }
    }

    fn current(&self, workspace: &Workspace, revision: CloudRevision, cx: &App) -> bool {
        self.revision == revision && workspace.cloud_identity(cx).as_ref() == Some(&self.owner)
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// Why a sleeping cloud session's history did not show: Gateway could not be read.
pub(super) const HISTORY_FAILED: &str = "Its history didn't load.";

/// Why a message or a change to a cloud session waits: no machine routes it yet ([`SessionKey::Opening`]).
pub(super) const STILL_OPENING: &str = "The session is still opening. Try again in a moment.";

/// What a sleeping cloud session not read yet says ([`Workspace::asleep_note`]).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum AsleepNote {
    /// Its history is on its way from Gateway.
    Opening,
    /// Gateway holds none: [`ASLEEP_UNREAD`].
    Unread,
    /// Gateway could not be read, and why.
    Failed(SharedString),
}

impl Workspace {
    /// Cloud picked in the "where it runs" menu: a machine of its own starts with the session, so there is no project
    /// to pick. The setup and the repositories are read now.
    pub(super) fn pick_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_launch_menu();
        self.cloud_ui.on = true;
        // The project picked on this computer goes to the cloud with its repository, or the one that had no copy here.
        // No project stays so: only the machine changes.
        let here = (!self.code_form.plain)
            .then_some(self.code_form.project.as_deref())
            .flatten()
            .and_then(|id| self.projects.iter().find(|project| project.id == id))
            .and_then(super::repo_groups::cloud_repo_of);
        if let Some(repo) = self.cloud_ui.take_missing_repo(cx).or(here) {
            self.cloud_ui.repo = Some(repo);
        }
        self.load_cloud_account(window, cx);
        if self.cloud_ui.repos.is_none() {
            self.load_cloud_repos(window, cx);
        }
        // With no repository yet, the project menu opens under its chip, with the GitHub repositories: the next thing
        // to pick.
        // No project is a choice of its own: it needs no repository.
        if self.cloud_ui.repo.is_none() && !self.code_form.plain {
            self.toggle_launch_menu(LaunchMenu::Project, window, cx);
        }
        cx.notify();
    }

    /// "Run on this computer", or another machine picked: the session runs there.
    pub(super) fn leave_cloud(&mut self, cx: &mut Context<Self>) {
        self.cloud_ui.on = false;
        self.cloud_ui.approval = None;
        if !self.offers_agent(self.code_form.agent) {
            self.code_form.take_agent(super::new_code::CodeForm::default().agent);
        }
        cx.notify();
    }

    pub(super) fn cloud_identity(&self, cx: &App) -> Option<crate::gateway::identity::Identity> {
        self.current_identity(self.org_scope.account(cx)?)
    }

    pub(super) fn begin_setup_read(&mut self, cx: &App) -> Option<CloudRead> {
        Some(CloudRead::start(
            self.cloud_identity(cx)?,
            &mut self.cloud_ui.account_revision,
        ))
    }

    /// Read the cloud setup again (`cloud_account`): availability, and the Claude and GitHub sign-ins.
    pub(super) fn load_cloud_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cloud) = crate::cloud::get() else {
            self.cloud_ui.account = Some(Err(NOT_HERE.into()));
            return;
        };
        let Some(read) = self.begin_setup_read(cx) else { return };
        on_runtime(
            window,
            cx,
            async move { cloud.account().await },
            move |this, account, window, cx| this.finish_setup_read(read, Ok(account), window, cx),
        );
    }

    /// Try again on a cloud setup that failed to read: the machines are listed again first, so the answer is fresh.
    pub(super) fn read_cloud_account_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cloud) = crate::cloud::get() else {
            return;
        };
        let Some(read) = self.begin_setup_read(cx) else { return };
        self.cloud_ui.account = None;
        on_runtime(
            window,
            cx,
            async move {
                let synced = cloud.sync().await;
                (synced, cloud.account().await)
            },
            move |this, (synced, account), window, cx| {
                this.finish_setup_read(read, setup_line::read_again(synced, account), window, cx)
            },
        );
        cx.notify();
    }

    pub(super) fn finish_setup_read(
        &mut self,
        read: CloudRead,
        account: Result<CloudAccount, SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if read.current(self, self.cloud_ui.account_revision, cx) {
            self.cloud_account_read(account, window, cx);
        }
    }

    /// The cloud setup arrived. Once cloud machines are available again, a cloud start that waited for them goes on
    /// (`setup::done`).
    pub(super) fn cloud_account_read(
        &mut self,
        account: Result<CloudAccount, SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = SharedString::from(setup_line::KEY);
        let was_blocked = self
            .cloud_ui
            .account
            .as_ref()
            .is_some_and(|before| Blocker::of(before).is_some());
        let available = Blocker::of(&account).is_none();
        self.cloud_ui.account = Some(account);
        self.follow_cloud_default(window, cx);
        if available && (was_blocked || crate::setup::state::waiting(&key, cx)) {
            // After this update: what resumes may update the workspace.
            let workspace = cx.weak_entity();
            let revision = self.cloud_ui.account_revision;
            let owner = self.cloud_identity(cx);
            window.defer(cx, move |window, cx| {
                if let Some(workspace) = workspace.upgrade()
                    && workspace.read(cx).cloud_ui.account_revision == revision
                    && owner.is_some()
                    && workspace.read(cx).cloud_identity(cx) == owner
                {
                    crate::setup::done(&key, window, cx);
                }
            });
        }
    }

    pub(super) fn load_cloud_repos(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cloud) = crate::cloud::get() else {
            return;
        };
        let Some(read) = self.begin_repo_read(cx) else { return };
        on_runtime(
            window,
            cx,
            async move { cloud.repository_list(None).await },
            move |this, repos, _, cx| this.finish_repo_read(read, repos, cx),
        );
    }

    pub(super) fn begin_repo_read(&mut self, cx: &mut Context<Self>) -> Option<CloudRead> {
        let read = CloudRead::start(self.cloud_identity(cx)?, &mut self.cloud_ui.repos_revision);
        self.show_github_repos(None, cx);
        Some(read)
    }

    pub(super) fn finish_repo_read(
        &mut self,
        read: CloudRead,
        repos: Result<nexus_cloud::desktop::RepositoryList, String>,
        cx: &mut Context<Self>,
    ) {
        if read.current(self, self.cloud_ui.repos_revision, cx) {
            self.show_github_repos(Some(repos.map(std::rc::Rc::new).map_err(SharedString::from)), cx);
        }
    }

    /// Both pickers use one result. Opening a replacement dialog during a read starts a newer read.
    fn show_github_repos(&mut self, repos: GithubRead, cx: &mut Context<Self>) {
        if let Some((dialog, _)) = &self.groups.new_project {
            dialog.update(cx, |dialog, cx| {
                dialog.seen = repos.clone();
                cx.notify();
            });
        }
        self.cloud_ui.repos = repos;
    }

    pub(super) fn forget_owner_cloud(&mut self, cx: &mut Context<Self>) {
        self.groups.new_project = None;
        self.cloud_ui.reset_repos();
        crate::setup::state::forget(&setup_line::KEY.into(), cx);
    }

    /// Another organization: its repositories are not the last one's, and a repository picked there cannot start a
    /// session here. The list is read again when the menu is in use.
    pub(super) fn reload_owner_cloud(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_ui.on || self.overlay.launch_menu() == Some(LaunchMenu::Project) {
            self.load_cloud_repos(window, cx);
        }
        if self.cloud_ui.on {
            self.load_cloud_account(window, cx);
        }
    }

    /// The steps the new cloud session still needs, for its agent and its start (who pays, and whether it has a
    /// repository); empty once the setup is done or not read yet.
    fn cloud_missing(&self) -> Vec<Check> {
        match &self.cloud_ui.account {
            Some(Ok(account)) => {
                let start = words::Start {
                    via: self.code_form.effective_via(),
                    repository: !self.code_form.plain,
                };
                // An account with no approval yet gets it at Send: only no account at all is a step here.
                let claude = match cloud_start_account::of(self, account) {
                    Some(on) => on != StartOn::Missing,
                    None => account.claude.connected,
                };
                words::missing(self.code_form.agent, start, claude, account.github.connected)
            }
            _ => Vec::new(),
        }
    }

    /// Why a new cloud session cannot start now, as one line; None when it can.
    pub(super) fn cloud_blocker(&self) -> Option<SharedString> {
        if !cloud_runs() {
            return Some(NOT_HERE.into());
        }
        if let Some(refused) = words::plan_refused_line(self.code_form.agent, self.code_form.effective_via()) {
            return Some(refused.into());
        }
        match &self.cloud_ui.account {
            None => Some("Reading your cloud setup…".into()),
            Some(Err(error)) => Some(error.clone()),
            Some(Ok(account)) if !account.availability.available => {
                Some(words::unavailable_line(account.availability.reason.as_deref()).into())
            }
            Some(Ok(_)) if !self.cloud_missing().is_empty() => Some("Finish setting up Cloud first.".into()),
            // No project starts on an empty workspace: only a session in a project needs its repository.
            Some(Ok(_)) if self.cloud_ui.repo.is_none() && !self.code_form.plain => Some(PICK_FIRST.into()),
            Some(Ok(account)) if cloud_start_account::of(self, account) == Some(StartOn::Reading) => {
                Some(cloud_start_account::READING.into())
            }
            Some(Ok(_)) => None,
        }
    }

    /// What stands in for the composer while Cloud is picked: the setup card until it is done. None: the composer. The
    /// repository is picked from the project menu under its chip (`render_project_menu`), so the composer shows meanwhile.
    pub(super) fn render_cloud_instead(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.cloud_ui.on {
            return None;
        }
        if !cloud_runs() {
            return Some(self.render_cloud_read_only(palette, cx));
        }
        match &self.cloud_ui.account {
            None => {
                return Some(
                    card(palette)
                        .child(note_line("Reading your cloud setup…", palette))
                        .into_any_element(),
                );
            }
            Some(account) => {
                if let Some(blocker) = Blocker::of(account) {
                    return Some(self.render_cloud_blocked(&blocker, palette, cx).into_any_element());
                }
            }
        }
        let missing = self.cloud_missing();
        if !missing.is_empty() {
            return Some(self.render_setup_card(&missing, palette, cx).into_any_element());
        }
        cloud_start_account::render(self, palette, cx)
    }

    /// Cloud machines can't run for the person: the setup line with its fix (sign in, ask, try again), and "Run on this
    /// computer" in every state, as the setup card has it.
    fn render_cloud_blocked(&self, blocker: &Blocker, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let org = self
            .org_scope
            .account(cx)
            .map(|account| account.org_name.clone())
            .unwrap_or_else(|| "your organization".into());
        let this = cx.entity().downgrade();
        let retry = crate::setup::Fix::act(move |window, cx| {
            if let Err(error) = this.update(cx, |this, cx| this.read_cloud_account_again(window, cx)) {
                eprintln!("nexus-desktop-gpui: cloud: read again: {error}");
            }
        });
        let line = setup_line::line(blocker, &org, retry);
        let fixer = self.fixer(cx);
        card(palette)
            .p(px(6.))
            .gap(px(4.))
            .children(crate::setup::slot("cloud-setup", Some(line), &fixer, palette, cx))
            .child(
                h_flex().justify_end().px(px(10.)).pb(px(6.)).child(
                    ui::button("cloud-run-here", "Run on this computer", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.leave_cloud(cx))),
                ),
            )
    }

    /// `CloudSetupCard`: what is missing, and the way there.
    fn render_setup_card(&self, missing: &[Check], palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let names: Vec<&str> = missing.iter().map(|check| check.name()).collect();
        // No Claude account: one click signs one in, and Agents and plans goes on to allow it on Cloud by itself
        // (`Plans::after_sign_in`).
        let sign_in = matches!(missing, [Check::Claude]);
        let (open, page) = match missing {
            [Check::Github] if self.cloud_ui.github_wait.is_some() => ("Waiting for GitHub…", None),
            [Check::Github] => ("Connect GitHub", None),
            [Check::Claude] => ("Sign in to Claude", Some(PageId::Agents)),
            _ => ("Open Cloud settings", Some(PageId::Cloud)),
        };
        card(palette)
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_start()
                    .child(glyph(Lucide::Cloud, palette.icon))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(2.))
                            .child(title_line("Finish setting up Cloud first", palette))
                            .child(
                                note_line(
                                    format!("Still to do: {}. You do this once, on this computer.", names.join(", ")),
                                    palette,
                                )
                                .debug_selector(|| format!("cloud-setup-steps-{}", names.join("-"))),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        ui::button("cloud-run-here", "Run on this computer", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.leave_cloud(cx))),
                    )
                    .child(
                        ui::primary_button("cloud-open-settings", open, palette)
                            .debug_selector(|| "cloud-setup-action".into())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if sign_in {
                                    crate::pages::connect_on_open(SessionAgent::Claude);
                                }
                                match page {
                                    Some(page) => this.open_settings(SettingsSection::Page(page), window, cx),
                                    None => this.open_github_connection(window, cx),
                                }
                            })),
                    ),
            )
    }

    /// The search over the project menu's projects and repositories; the cloud's repository picker shares it.
    pub(super) fn repo_search(&self) -> &Entity<InputState> {
        &self.cloud_ui.search
    }

    pub(super) fn repo_query(&self) -> &str {
        self.cloud_ui.query.trim()
    }

    /// The person's GitHub repositories that match the search, latest pushed first. None while they are read; an error
    /// when GitHub did not answer; nothing when this build runs no cloud.
    pub(super) fn github_picks(&self) -> Option<Result<Vec<CloudRepo>, SharedString>> {
        crate::cloud::get()?;
        let query = self.repo_query();
        match self.cloud_ui.repos.as_ref()? {
            Err(error) => Some(Err(error.clone())),
            Ok(list) => Some(Ok(words::pick_repos(&list.repos, query))),
        }
    }

    /// Every GitHub repository read, latest pushed first, for the project menu's own search (`project_rows`). None
    /// while they are read; an error when GitHub did not answer; nothing when this build runs no cloud.
    pub(super) fn github_repos(&self) -> Option<Result<Vec<CloudRepo>, SharedString>> {
        crate::cloud::get()?;
        match self.cloud_ui.repos.as_ref()? {
            Err(error) => Some(Err(error.clone())),
            Ok(list) => Some(Ok(words::pick_repos(&list.repos, ""))),
        }
    }

    /// Opens the project menu's clone form for the repository picked (`url`, shown by `name`), on this computer or on
    /// `server`. Only where it goes is asked: the repository is not typed in.
    pub(super) fn clone_here(
        &mut self,
        url: String,
        name: String,
        server: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_overlay(Overlay::LaunchMenu(super::new_code::LaunchMenu::Project));
        let source = match &server {
            Some(server) => {
                self.open_server_folder_in_menu(server, true, window, cx);
                self.clones
                    .server()
                    .cloned()
                    .and_then(|folder| folder.update(cx, |folder, _| folder.pick(name.into())))
            }
            None => {
                self.open_clone_in_menu(window, cx);
                self.clones
                    .form()
                    .cloned()
                    .map(|form| form.update(cx, |form, _| form.pick(name.into())))
            }
        };
        if let Some(source) = source {
            source.update(cx, |input, cx| input.set_value(url, window, cx));
        }
        cx.notify();
    }

    /// The cloud session's repository, picked from the project menu: the menu closes and the composer takes the keys.
    pub(super) fn pick_repo(&mut self, repo: CloudRepo, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud_ui.repo = Some(repo);
        self.overlay.close_launch_menu();
        if self
            .composer
            .state(cx)
            .note
            .as_ref()
            .is_some_and(|note| note == PICK_FIRST)
        {
            self.composer.edit(cx, |composer, _| composer.note = None);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Start a cloud session with `prompt` (`startCloudSession`): the session view opens at once with its composer, the
    /// message waits in the transcript, its machine's line shows above the composer, and the session takes its id
    /// once its agent has the message.
    pub(super) fn start_cloud(&mut self, prompt: String, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(blocker) = self.cloud_blocker() {
            // No repository yet: the project menu opens, as the way on.
            if self.cloud_ui.repo.is_none()
                && blocker == PICK_FIRST
                && self.overlay.launch_menu() != Some(LaunchMenu::Project)
            {
                self.toggle_launch_menu(LaunchMenu::Project, window, cx);
            }
            self.composer.edit(cx, |composer, _| composer.note = Some(blocker));
            cx.notify();
            return false;
        }
        // No project: no repository, so nothing is cloned (`cloud::project_start::start`).
        let repo = match self.cloud_ui.repo.clone() {
            _ if self.code_form.plain => String::new(),
            Some(repo) => repo.url,
            None => return false,
        };
        let on = match &self.cloud_ui.account {
            Some(Ok(account)) => cloud_start_account::of(self, account),
            _ => None,
        };
        let account = match on {
            Some(StartOn::Ready(account)) => account,
            // Held: the composer keeps the text, and it goes once the person approves.
            Some(StartOn::Ask { account, email }) => {
                cloud_start_account::hold(self, account, email, false, window, cx);
                return false;
            }
            Some(StartOn::Reading | StartOn::Missing) | None => None,
        };
        // Referenced artifacts go as a block in the text: the agent reads them with the `nexus` CLI.
        let mut attachments = std::mem::take(&mut self.draft);
        let prompt = attachments.take_artifacts(&prompt, self.gateway.url());
        let form = &self.code_form;
        let model = self.opencode_model(form.agent, form.model.clone());
        let effort = form.effort.filter(|_| model == form.model);
        let new = NewSession {
            project_id: String::new(),
            agent: form.agent,
            model,
            permission_mode: form.mode.as_str().to_string(),
            effort,
            via: self.cloud_via(),
            provider: None,
            worktree: false,
            review: None,
            base: None,
            text: prompt,
            attachments,
        };
        // In a Cloud ready Gateway project, Gateway starts it with all the project's repositories. Outside one, it
        // starts it from the picked repository alone, or with no repository: an empty workspace.
        let run = match self.project_start(cx) {
            Some(project) => crate::cloud::project_start::ProjectRun::new(project.id),
            None => crate::cloud::run_of(&repo),
        };
        let start = CloudStart {
            request_id: uuid::Uuid::new_v4().to_string(),
            repo,
            new: new.clone(),
            waiting: Waiting::default(),
            run,
            memory: None,
            account,
        };
        self.begin_launch_motion(cx);
        let launch_motion = self.launch_motion.clone();
        // A voice call whose spoken turn starts the session goes on in it (`session_voice.rs`).
        let voice = self.code_state.voice.set_aside();
        self.reset_chat(cx);
        self.launch_motion = launch_motion;
        self.open_chat
            .edit_head(cx, |head| head.set_title(words::session_title(&new.text).into()));
        let mut view = crate::workspace::code_view::pending_code_view(new, window, cx);
        if let Some(pending) = &mut view.pending {
            pending.cloud = Some(start.clone());
        }
        let draft = view.id.clone();
        self.hold_section_start(&draft, None);
        self.set_view(View::Code(view), cx);
        self.code_state.voice.bring_back(voice, &draft, cx);
        self.scroll.scroll_to_bottom();
        self.run_cloud_start(draft, start, window, cx);
        true
    }

    /// Make the cloud session, on the runtime; what it reports comes back as the runner's events do. A start whose
    /// session was ended meanwhile reports nothing: `end_cloud` already said so.
    pub(super) fn run_cloud_start(
        &mut self,
        draft: String,
        mut start: CloudStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::cloud::get().is_none() {
            return;
        }
        self.begin_upload(&mut start.new.attachments, &start.new.text, window, cx);
        if let View::Code(view) = &mut self.view
            && let Some(pending) = &mut view.pending
            && pending
                .cloud
                .as_ref()
                .is_some_and(|held| held.request_id == start.request_id)
        {
            pending.new.attachments = start.new.attachments.clone();
            pending.cloud = Some(start.clone());
        }
        self.upload_view();
        // Try again keeps the plain project it was for.
        let home = match self.cloud_ui.starts.take(&draft) {
            Some(before) => before.home,
            None => self.groups.pending.take(),
        };
        self.cloud_ui.starts.add(Starting {
            draft: draft.clone(),
            start: start.clone(),
            home,
            since: std::time::Instant::now(),
            failed: None,
        });
        self.cloud_ui.start_again = None;
        super::cloud_saved::SavedStarts::sync(self);
        self.go_cloud_start(draft, start);
    }

    /// Runs `start`, listed under `draft`, on the runtime: a new one, or one that goes on after a restart.
    pub(super) fn go_cloud_start(&mut self, draft: String, start: CloudStart) {
        let (Some(cloud), events) = (crate::cloud::get(), self.relay.clone()) else {
            return;
        };
        let (request, folder) = (start.request_id.clone(), self.cloud_ui.saved.folder(&start.request_id));
        // The notes the session gets, read-only: read again at each start, so Try again sends what is true now.
        let memory = start.repo_url().map(|repo| {
            let read = super::cloud_memory::MemoryRead::start(&self.projects, repo, |id| self.runs(id));
            (read, repo.to_string())
        });
        let task = crate::code_run::runtime().spawn(async move {
            let mut start = start;
            start.memory = match memory {
                Some((read, repo)) => super::cloud_memory::cloud_memory(read, repo).await,
                None => None,
            };
            let machines = crate::machines::get();
            let made =
                crate::cloud::project_start::start(&machines, &cloud, &crate::desktop_settings::load, &start).await;
            // Every message went: a copy left on disk would send them again.
            if made.is_ok()
                && let Some(folder) = folder
            {
                folder.remove();
            }
            let event = match made {
                _ if start.waiting.ended() => CodeEvent::Changed,
                Ok(id) => CodeEvent::Created { draft, id },
                Err(error) => CodeEvent::StartFailed { draft, error },
            };
            let _ = events.unbounded_send(event);
        });
        self.cloud_ui.saved.runs(&request, task.abort_handle());
    }

    /// Gateway refused a cloud start and its session's view is not open: keep what the person typed for New session.
    pub(super) fn keep_failed_start(
        &mut self,
        start: &CloudStart,
        refusal: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut kept = keep_start(start);
        kept.refusal = refusal;
        match self.cloud_ui.kept.as_mut() {
            Some(before) => {
                before.text = [before.text.as_str(), kept.text.as_str()]
                    .into_iter()
                    .filter(|text| !text.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                before.attachments.images.extend(kept.attachments.images);
                before.attachments.files.extend(kept.attachments.files);
            }
            None => self.cloud_ui.kept = Some(kept),
        }
        if matches!(self.view, View::NewCode) {
            self.restore_kept_start(window, cx);
        }
    }

    /// New session opens with the messages of a cloud start that failed behind the person's back: on Cloud, with its
    /// repository, and what is already typed stays first.
    pub(super) fn restore_kept_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kept) = self.cloud_ui.kept.take() else {
            return;
        };
        self.cloud_ui.on = true;
        self.code_form.plain = kept.repo.trim().is_empty();
        self.cloud_ui.repo = (!self.code_form.plain).then(|| CloudRepo {
            name: kept.repo.clone(),
            url: kept.repo,
            private: false,
            pushed_at: None,
        });
        self.draft.images.extend(kept.attachments.images);
        self.draft.files.extend(kept.attachments.files);
        let typed = self.composer.text.read(cx).value().to_string();
        let text = super::code_view::restored_draft(&typed, &kept.text);
        self.composer
            .text
            .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        self.composer
            .edit(cx, |composer, _| composer.empty = text.trim().is_empty());
        if let Some(line) = kept.refusal {
            self.show_start_refusal(line, window, cx);
        }
    }

    /// New session opened in Gateway project `project`: the session runs where the project's default says until the
    /// person picks (`cloud_default.rs`). The project's setup plays no part in it.
    pub(super) fn enter_project(&mut self, project: Option<InProject>, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud_ui.enter_project(project);
        self.follow_cloud_default(window, cx);
        // Here because Cloud was off: ask again, so a project follows its default once Cloud is on.
        if self.cloud_ui.project.is_some() && self.cloud_ui.cloud_off() {
            self.load_cloud_account(window, cx);
        }
    }

    /// The project's default, while New session is open in it and the person has not picked where it runs. Called
    /// on entering the project and whenever the projects model changes (a status read, offline).
    pub(super) fn follow_cloud_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.view, View::NewCode) || self.code_form.starting.is_some() {
            return;
        }
        let mode = self.org_scope.projects_mode.read(cx);
        let Some((project, cloud)) = self.cloud_ui.default_move(mode, &self.groups.groups) else {
            return;
        };
        // What the person typed meanwhile follows the session: drafts are kept per place.
        self.carry_draft(
            |this, window, cx| {
                if cloud {
                    let here = this
                        .code_form
                        .project
                        .as_deref()
                        .and_then(|id| this.projects.iter().find(|folder| folder.id == id))
                        .and_then(super::repo_groups::cloud_repo_of);
                    this.cloud_ui.follow_to_cloud(&project, here);
                    this.code_form.plain = false;
                    this.load_cloud_account(window, cx);
                } else {
                    this.leave_cloud(cx);
                }
            },
            window,
            cx,
        );
        cx.notify();
    }

    /// The Gateway project the new session starts from, when it does (`CloudUi::project_start`).
    pub(super) fn project_start(&self, cx: &App) -> Option<InProject> {
        let mode = self.org_scope.projects_mode.read(cx);
        self.cloud_ui.project_start(mode, &self.groups.groups)
    }

    /// The machine chip while the session follows the project's cloud default (`CloudUi::default_chip`).
    pub(super) fn default_chip(&self, cx: &App) -> Option<SharedString> {
        let mode = self.org_scope.projects_mode.read(cx);
        self.cloud_ui.default_chip(mode, &self.groups.groups)
    }

    /// The person picked where the new session runs in Runs on (`CloudUi::pick_run`).
    pub(super) fn run_picked(&mut self, cloud: bool, cx: &mut Context<Self>) {
        let mode = self.org_scope.projects_mode.read(cx);
        if self.cloud_ui.pick_run(cloud, mode, &mut self.groups.groups) {
            self.save_groups();
        }
    }

    /// "Cloud by default for this project" picked in Runs on: the kept pick goes, and the session follows the
    /// project's default again, on the project's own repository.
    pub(super) fn pick_project_default(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay.close_launch_menu();
        let Some(changed) = self.cloud_ui.follow_default_again(&mut self.groups.groups) else {
            return;
        };
        if changed {
            self.save_groups();
        }
        self.leave_plain();
        // Applied afresh, on the project's own repository.
        self.cloud_ui.on = false;
        self.follow_cloud_default(window, cx);
        cx.notify();
    }

    /// The project's row in Runs on, in a Gateway project.
    pub(super) fn default_row(&self, cx: &mut Context<Self>) -> Option<super::projects_mode::DefaultRow> {
        let mode = self.org_scope.projects_mode.read(cx);
        let (checked, blocked) = self.cloud_ui.default_row(mode, &self.groups.groups)?;
        let this = cx.entity().downgrade();
        Some(super::projects_mode::DefaultRow {
            checked,
            blocked,
            pick: std::rc::Rc::new(move |window, cx| {
                if let Err(error) = this.update(cx, |this, cx| this.pick_project_default(window, cx)) {
                    eprintln!("nexus-desktop-gpui: cloud default: {error}");
                }
            }),
        })
    }

    /// Gateway refused a project start (`cloud/project_start.rs`): New session opens again with the message, on this
    /// computer (the folder here, else the offer to clone), and says why. Nothing is queued for later. The refusal is
    /// not kept as the person's pick.
    pub(super) fn project_start_refused(
        &mut self,
        draft: &str,
        start: Option<CloudStart>,
        line: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = matches!(&self.view, View::Code(view) if view.id == draft);
        if open {
            self.edit_pending(window, cx);
        } else if let Some(start) = &start {
            if !matches!(self.view, View::NewCode) {
                self.composer
                    .set_note(Some(format!("{line} Your messages are in New session.").into()), cx);
            }
            self.keep_failed_start(start, Some(line), window, cx);
            return;
        }
        self.show_start_refusal(line, window, cx);
    }

    fn show_start_refusal(&mut self, line: String, window: &mut Window, cx: &mut Context<Self>) {
        // The message follows the session here: drafts are kept per place.
        self.carry_draft(
            |this, window, cx| {
                let key = (this.cloud_ui.repo.as_ref())
                    .filter(|_| this.cloud_ui.on)
                    .and_then(super::repo_groups::cloud_repo_key);
                let own = this.own_copy_on(None, key.as_deref(), cx);
                let missing = this
                    .cloud_ui
                    .run_here_after_refusal(&mut this.code_form, &this.projects, own);
                if missing.is_some() {
                    this.set_missing(missing, None, window, cx);
                }
            },
            window,
            cx,
        );
        let note: SharedString = format!("{line} It runs here now.").into();
        self.cloud_ui.refusal_note = Some(RefusalNote {
            text: note.clone(),
            github: github_setup_refusal(&line),
        });
        self.composer.set_note(Some(note), cx);
        cx.notify();
    }

    pub(super) fn is_start_refusal(&self, note: &SharedString) -> bool {
        self.cloud_ui
            .refusal_note
            .as_ref()
            .is_some_and(|refusal| refusal.text == *note)
    }

    /// A refused start already restored the draft. Keep it when the person goes to the missing GitHub step.
    pub(super) fn render_github_setup_link(
        &self,
        note: Option<&SharedString>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.cloud_ui.refusal_note.as_ref()?.github || !self.is_start_refusal(note?) {
            return None;
        }
        Some(
            crate::setup::quiet::link("composer-connect-github", "Connect GitHub", palette)
                .debug_selector(|| "composer-connect-github".into())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.sync_draft(window, cx);
                    let fix = crate::setup::Fix::open_at(PageId::Cloud, crate::pages::CLOUD_GITHUB_ANCHOR);
                    this.run_setup_fix("composer:connect-github".into(), fix, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// A project start made its session: its machine's sessions show in the project's group from now on.
    pub(super) fn place_project_start(&mut self, start: &CloudStart) {
        if super::cloud_default::place_project_start(&mut self.groups.groups, start) {
            self.save_groups();
        }
    }

    /// The open view's cloud session while it starts.
    pub(super) fn starting_cloud(&self) -> Option<&CloudStart> {
        match &self.view {
            View::Code(view) => view.pending.as_ref().and_then(|pending| pending.cloud.as_ref()),
            _ => None,
        }
    }

    /// A message sent in a cloud session that is still starting: it waits behind the first, and goes once the session
    /// is made. Made already (its first events not read yet), it goes now. False when it stays in the composer: the
    /// queue is full, or no machine routes the made session yet.
    pub(super) fn send_while_starting(&mut self, prompt: String, queued: bool, cx: &mut App) -> bool {
        let Some(start) = self.starting_cloud() else {
            return false;
        };
        let (thread, waiting) = (start.thread(), start.waiting.clone());
        let mut attachments = std::mem::take(&mut self.draft);
        let message = Message {
            text: attachments.take_artifacts(&prompt, self.gateway.url()),
            attachments,
            queued,
            ..Message::default()
        };
        match waiting.push(message) {
            Push::Late(message) => match thread.and_then(|thread| self.routed(&thread)) {
                Some((runs, route)) => {
                    runs.send(
                        &route,
                        nexus_desktop_sessions::send_once::new_id(),
                        message.text,
                        message.attachments,
                        message.queued,
                    );
                    true
                }
                // No machine routes the made session yet: nothing goes to this computer in its place.
                None => {
                    self.draft = message.attachments;
                    self.composer
                        .edit(cx, |composer, _| composer.note = Some(STILL_OPENING.into()));
                    false
                }
            },
            // `submit_code` stops a full queue before the composer is cleared; this is its backstop.
            Push::Full(message) => {
                self.draft = message.attachments;
                self.composer
                    .edit(cx, |composer, _| composer.note = Some(waiting_full_note().into()));
                false
            }
            Push::Queued => {
                super::cloud_saved::SavedStarts::sync(self);
                true
            }
        }
    }

    /// The pencil on waiting message `id` of `place`: it is rewritten in the composer, in its place, as a queued
    /// message is (`queued_edit.rs`).
    pub(super) fn edit_waiting(&mut self, place: WaitingPlace, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_waiting_message(place, id, window, cx);
    }

    /// ✕ on waiting message `id` of `place`: it is not sent.
    pub(super) fn drop_waiting(&mut self, place: WaitingPlace, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(waiting) = self.waiting_queue(place) {
            waiting.take_back(id);
        }
        self.waiting_changed(place, cx);
        self.follow_queued_edit(window, cx);
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Send now on waiting message `id` of `place`: it goes first once nothing is ahead of it, and joins the running
    /// turn.
    pub(super) fn send_waiting_now(&mut self, place: WaitingPlace, id: u64, cx: &mut Context<Self>) {
        if let Some(waiting) = self.waiting_queue(place) {
            waiting.send_now(id);
        }
        self.waiting_changed(place, cx);
        cx.notify();
    }

    /// A queue on this computer changed: a start keeps it on disk; the one behind a message on its way may go on.
    fn waiting_changed(&mut self, place: WaitingPlace, cx: &mut Context<Self>) {
        match place {
            WaitingPlace::Start => super::cloud_saved::SavedStarts::sync(self),
            WaitingPlace::Machine => {
                if let View::Code(view) = &self.view {
                    let session = view.id.clone();
                    self.flush_held_outgoing(&session, cx);
                }
            }
        }
    }

    /// The cloud machine of the open session: a new one coming up, or one whose machine sleeps or wakes. A wake
    /// Gateway refused shows its words above the composer through it.
    pub(super) fn coming_machine(&self, view: &CodeView) -> Option<CloudView> {
        let session = match view.pending.as_ref().and_then(|pending| pending.cloud.as_ref()) {
            Some(start) => start.machine_session()?,
            None => view.id.clone(),
        };
        self.cloud_machine_of_session(&session).cloned()
    }

    /// Whether the open session's cloud machine is on its way: its line shows above the composer.
    pub(super) fn machine_coming(&self, view: &CodeView) -> bool {
        self.coming_machine(view)
            .is_some_and(|machine| words::machine_line(&machine, now_ms()).is_some())
    }

    /// The cloud machine session `session` runs on: Gateway's session id (`cs_…`) or the session on the machine
    /// (`t_…`, [`Self::machine_thread`]), so a sleeping machine's session is found before its threads are read. A
    /// machine holds only its latest session: an earlier one there is found by the machine Gateway's row names.
    pub(super) fn cloud_machine_of_session(&self, session: &str) -> Option<&CloudView> {
        self.machine_holding(session).or_else(|| {
            let named = self.gateway_row(session)?.machine_id()?;
            self.cloud_ui
                .sessions
                .machines()
                .iter()
                .find(|machine| machine.id == named)
        })
    }

    /// The cloud machine whose latest session is `session`, by Gateway's id or its own on the machine.
    pub(super) fn machine_holding(&self, session: &str) -> Option<&CloudView> {
        self.cloud_ui
            .sessions
            .machines()
            .iter()
            .find(|machine| machine.holds_session(session) || self.machine_thread(machine) == Some(session))
    }
    /// Whether the open session's cloud machine sleeps (or is going to sleep).
    pub(super) fn open_session_asleep(&self) -> bool {
        match &self.view {
            View::Code(view) => self
                .cloud_machine_of_session(&view.id)
                .is_some_and(|machine| words::is_asleep(&machine.info)),
            _ => false,
        }
    }

    /// The cloud machine of session `session`, by any id it goes by or by the machine its row is listed on.
    fn cloud_session_machine(&self, session: &str) -> Option<String> {
        let listed = self.session_by_id(session).and_then(|session| session.machine.clone());
        let machine = self.cloud_machine_of_session(session).or_else(|| {
            self.cloud_ui
                .sessions
                .machines()
                .iter()
                .find(|machine| listed.as_deref() == Some(machine.id.as_str()))
        })?;
        Some(machine.id.clone())
    }

    /// Message `id` with `text` goes to session `session`: when its machine sleeps, the send wakes it and waits for it
    /// (`Cloud::call`). The session shows as working from now on, with no question asked, and the message shows at
    /// `place` until the log has it (`outgoing.rs`). `after` is the log's last message ([`crate::outgoing::last_logged`]).
    pub(super) fn sending_to_cloud(
        &mut self,
        session: &str,
        id: String,
        text: String,
        after: Option<i64>,
        place: super::cloud_outgoing::Place,
        cx: &mut Context<Self>,
    ) {
        if let Some(machine) = self.cloud_session_machine(session) {
            let sent = crate::session_model::Sent {
                id,
                session: session.to_string(),
                machine,
                text,
                after,
                place,
            };
            self.cloud_event(Event::Sent(sent), cx);
        }
    }

    /// The cloud session this window started was made, with its first message: it works until the list has it.
    pub(super) fn started_in_cloud(&mut self, session: &str, cx: &mut Context<Self>) {
        if let Some(machine) = self.cloud_session_machine(session) {
            let session = session.to_string();
            self.cloud_event(Event::Made { session, machine }, cx);
        }
    }

    /// The session lists were read after every ask: each cloud session they list, under every id it goes by, goes to
    /// the model. A session whose message its machine took shows its own state from now on.
    pub(super) fn cloud_listed(&mut self, cx: &mut Context<Self>) {
        let machines = self.cloud_ui.sessions.machines();
        let listed: Vec<Listed> = self
            .projects
            .iter()
            .flat_map(|project| &project.sessions)
            .filter_map(|session| {
                let machine = session.machine.as_deref()?;
                machines.iter().any(|known| known.id == machine).then(|| {
                    let mut ids = self.other_ids(session);
                    ids.push(session.id.clone());
                    Listed {
                        machine: machine.to_string(),
                        ids,
                    }
                })
            })
            .collect();
        self.cloud_event(Event::Listed(listed), cx);
    }

    /// Every change to the cloud sessions comes here as one event (`session_model.rs`), whatever its source: the
    /// machines read again, a send, the machine's answer, a list read, a machine's end. The model changes, then
    /// everything that reads it follows, in one order. Before, each source called its own subset of these.
    pub(super) fn cloud_event(&mut self, event: Event, cx: &mut Context<Self>) {
        self.cloud_ui.sessions.apply(event);
        // The open session's machine answered after a sleep: its tabs read it again (`cloud_asleep.rs`).
        super::cloud_asleep::follow(self, cx);
        // The open cloud session's own id may be known or routable now (`session_key.rs`).
        self.settle_open_id(cx);
        // A machine on its way out was read: its rows may go by another id now (`cloud_ending.rs`).
        cloud_ending::Ending::follow(self, cx);
        // The working line follows what is on its way.
        self.sync_working();
        cx.notify();
    }

    /// A test's machines, as a read of them would bring them. It skips what follows a read ([`Self::cloud_event`]).
    #[cfg(test)]
    pub(super) fn set_cloud_machines(&mut self, machines: Vec<CloudView>) {
        self.cloud_ui.sessions.apply(Event::Machines(machines));
    }

    /// [`Self::set_cloud_machines`], with the machines as they are now, changed by `edit`.
    #[cfg(test)]
    pub(super) fn edit_cloud_machines(&mut self, edit: impl FnOnce(&mut Vec<CloudView>)) {
        let mut machines = self.cloud_ui.sessions.machines().to_vec();
        edit(&mut machines);
        self.set_cloud_machines(machines);
    }

    /// What a cloud session not read yet says while its machine sleeps: its history coming from Gateway,
    /// none there (history off, or a session from before it was kept), or why Gateway could not be read.
    pub(super) fn asleep_note(&self, view: &CodeView) -> AsleepNote {
        let Some(machine) = self.cloud_machine_of_session(&view.id) else {
            return AsleepNote::Unread;
        };
        match self.machine_source.history(&machine.id, &view.id) {
            Some(HistoryRead::Reading) => AsleepNote::Opening,
            // Not asked yet: the first read asks, once the cloud machines run here.
            None if self.machine_source.cloud_machines().is_some() => AsleepNote::Opening,
            Some(HistoryRead::Failed(error)) => AsleepNote::Failed(error.into()),
            _ => AsleepNote::Unread,
        }
    }

    /// The open sleeping session's note: "Opening…", [`ASLEEP_UNREAD`], or why its history did not load, with Try
    /// again.
    pub(super) fn render_asleep_note(&self, note: AsleepNote, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let line = |text: SharedString| div().text_sm().text_color(palette.faint).child(text);
        match note {
            AsleepNote::Opening => line("Opening…".into()).into_any_element(),
            AsleepNote::Unread => line(ASLEEP_UNREAD.into()).into_any_element(),
            AsleepNote::Failed(error) => v_flex()
                .gap(px(4.))
                .child(line(HISTORY_FAILED.into()))
                .child(div().text_xs().text_color(palette.faint).child(error))
                .child(
                    text_button("history-again", "Try again", false, palette)
                        .on_click(cx.listener(|this, _, _, cx| this.read_history_again(cx))),
                )
                .into_any_element(),
        }
    }

    /// Try again on the open session's history: Gateway is asked once more.
    fn read_history_again(&mut self, cx: &mut Context<Self>) {
        let View::Code(view) = &self.view else {
            return;
        };
        if let Some(machine) = self.cloud_machine_of_session(&view.id) {
            self.machine_source.read_history_again(&machine.id, &view.id);
        }
        cx.notify();
    }

    /// Session `id` as the app can reach it now ([`SessionKey`]). Every id that comes in to read, send or change a
    /// session is parsed here. A cloud session known by Gateway's id (`cs_…`), or by its own (`t_…`) before the machines
    /// route it, is [`SessionKey::Opening`]: by it the machine finds no such session, and the routing would fall back
    /// to this computer.
    pub(super) fn session_key(&self, id: &str) -> SessionKey {
        let routed = self.machine_source.machine_of(id);
        let cloud = self.cloud_machine_of_session(id).map(|machine| {
            // Its own id: the machine's latest session's, or the one Gateway's row names for an earlier session there.
            let own = self.cloud_thread(id);
            let own_routed =
                own.and_then(|own| self.machine_source.machine_of(own)).as_deref() == Some(machine.id.as_str());
            Hold {
                machine: machine.id.as_str(),
                own,
                own_routed,
            }
        });
        let known = Known {
            listed: self.session_by_id(id).is_some(),
            cloud,
            routed: routed.as_deref(),
        };
        SessionKey::parse(id, known)
    }

    /// The commands of session `id` and where they go, when a machine can route it ([`Self::session_key`]).
    pub(super) fn routed(&self, id: &str) -> Option<(Runs, Route)> {
        let SessionKey::Routed(route) = self.session_key(id) else {
            return None;
        };
        Some((self.runs(route.thread())?, route))
    }

    /// Whether the open session's message is on its way to its machine.
    pub(super) fn cloud_delivering(&self, session: &str) -> bool {
        self.cloud_ui.sessions.delivering(session)
    }

    /// A cloud session's machine on its way, as one line above the composer (in place of `CloudMachineProgress`'s
    /// card): what it does now, or why it stopped with Try again. End deletes the machine at any time. A new session's
    /// line also says why its start failed. None once the machine runs.
    pub(super) fn render_start_line(
        &self,
        view: &CodeView,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let machine = self.coming_machine(view);
        let pending = view.pending.as_ref();
        let line = match pending.and_then(|pending| pending.cloud.as_ref()) {
            Some(start) => words::start_line(
                machine.as_ref(),
                pending.and_then(|pending| pending.failed.as_deref()),
                start.run.reconnecting(),
                now_ms(),
            ),
            None => words::machine_line(machine.as_ref()?, now_ms())?,
        };
        let steps = pending
            .and_then(|pending| pending.cloud.as_ref())
            .map(|start| start.run.steps())
            .unwrap_or_default();
        let line = words::with_step(line, steps.running.map(|(step, _)| tr(step)).as_deref());
        // The running step's own time, else the whole start's.
        let clock = steps
            .running
            .map(|(_, took)| took)
            .or_else(|| view.working_since.map(|since| since.elapsed()));
        let agent = pending
            .and_then(|pending| pending.cloud.as_ref())
            .map(|start| start.new.agent);
        let row = h_flex()
            .w_full()
            .gap(px(8.))
            .px(px(4.))
            .text_sm()
            .text_color(palette.muted);
        // End deletes the machine, once Gateway made one; before that, Edit takes the message back to New session.
        let start = pending.and_then(|pending| pending.cloud.as_ref());
        let machine_id = machine
            .as_ref()
            .filter(|machine| {
                use_machine_actions(
                    machine.info.state,
                    pending.is_some_and(|pending| pending.failed.is_some()),
                )
            })
            .map(|machine| machine.id.clone());
        let end = match &machine_id {
            Some(machine) => {
                let session = start.map_or_else(|| view.id.clone(), |start| start.end_id(&view.id));
                let machine = machine.clone();
                Some(
                    text_button("start-end", "End", false, palette)
                        .debug_selector(|| "start-end".into())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.end_cloud(&session, &machine, End::Delete, false, window, cx)
                        }))
                        .into_any_element(),
                )
            }
            None if start.is_some() && matches!(line, StartLine::Failed(_)) => Some(
                text_button("start-edit", "Edit", false, palette)
                    .debug_selector(|| "start-edit".into())
                    .on_click(cx.listener(|this, _, window, cx| this.edit_pending(window, cx)))
                    .into_any_element(),
            ),
            None => None,
        };
        let element = match line {
            StartLine::Busy(text) => {
                let dot = div().size(px(7.)).rounded_full().bg(palette.foreground).with_animation(
                    "start-dot",
                    Animation::new(crate::motion::PULSE)
                        .repeat()
                        .with_max_fps(crate::motion::LOOP_FPS)
                        .with_easing(pulsating_between(0.3, 1.0)),
                    |dot, delta| dot.opacity(delta),
                );
                let row = row
                    .child(dot)
                    .child(
                        div()
                            .debug_selector(|| "cloud-start-step".into())
                            .min_w(px(0.))
                            .truncate()
                            .child(text),
                    )
                    .children(clock.map(|took| div().flex_none().text_color(palette.faint).child(elapsed_clock(took))))
                    .child(div().flex_1())
                    .children(end);
                v_flex()
                    .w_full()
                    .gap(px(2.))
                    .child(row)
                    .children(done_steps(&steps, agent, palette))
                    .into_any_element()
            }
            StartLine::Failed(error) => {
                // A failed step can appear before StartFailed arrives. Trust its refusal code, not its raw error.
                let reason = if start.is_some() {
                    machine
                        .as_ref()
                        .and_then(|machine| machine.progress.as_ref())
                        .filter(|step| step.error.is_some())
                        .and_then(|step| words::refusal(0, step.code.as_deref()?))
                        .or_else(|| pending.and_then(|pending| pending.failed.as_deref()))
                        .unwrap_or("The cloud machine could not start. Try again.")
                        .to_owned()
                } else {
                    error
                };
                let stopped = is_stopped(pending);
                if stopped && self.cloud_ui.start_again.as_deref() == Some(view.id.as_str()) {
                    return Some(start_again_question(palette, cx));
                }
                let label = if stopped { tr("Start again") } else { tr("Try again") };
                let retry = text_button("start-retry", label, true, palette)
                    .debug_selector(|| "start-retry".into())
                    .on_click(cx.listener(move |this, _, window, cx| match &machine_id {
                        // A new machine costs: ask first.
                        _ if stopped => this.ask_start_again(cx),
                        Some(machine) => this.retry_machine(machine, window, cx),
                        None => this.retry_pending(window, cx),
                    }));
                row.debug_selector(|| "cloud-start-failure-notice".into())
                    .flex_wrap()
                    .text_color(palette.destructive)
                    .child(
                        h_flex()
                            .flex_grow(1.)
                            .flex_basis(px(200.))
                            .min_w(px(0.))
                            .gap(px(8.))
                            .items_start()
                            .child(
                                div()
                                    .debug_selector(|| "cloud-start-failure-icon".into())
                                    .flex_none()
                                    .child(glyph(Lucide::CircleAlert, palette.destructive)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "cloud-start-failure-text".into())
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(reason),
                            ),
                    )
                    .child(
                        h_flex()
                            .debug_selector(|| "cloud-start-failure-actions".into())
                            .flex_none()
                            .ml_auto()
                            .gap(px(8.))
                            .child(retry)
                            .children(end),
                    )
                    .into_any_element()
            }
        };
        Some(element)
    }

    /// Start again on a start that stopped when Nexus closed: the line asks before it uses a new machine.
    fn ask_start_again(&mut self, cx: &mut Context<Self>) {
        if let View::Code(view) = &self.view {
            self.cloud_ui.start_again = Some(view.id.clone());
        }
        cx.notify();
    }

    /// Try again on a cloud machine whose create or wake failed: it resumes from the step that failed. A new session
    /// still on its way starts again with it.
    fn retry_machine(&mut self, machine: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.starting_cloud().is_some() {
            self.retry_pending(window, cx);
            return;
        }
        if let Some(cloud) = crate::cloud::get()
            && let Err(error) = cloud.retry(machine)
        {
            self.composer.pass_note(error, cx);
        }
        cx.notify();
    }

    /// Archive or delete session `session` on cloud machine `machine`: its machine is deleted. When it holds commits
    /// that are on no remote, nothing goes, and a question asks first (`endCloudSessions`).
    pub(super) fn end_cloud(
        &mut self,
        session: &str,
        machine: &str,
        end: End,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cloud) = crate::cloud::get() else {
            self.composer
                .edit(cx, |composer, _| composer.note = Some(NOT_HERE.into()));
            cx.notify();
            return;
        };
        if self.cloud_ui.ending.holds(machine) {
            return;
        }
        let title = self
            .session_by_id(session)
            .map(|session| session.title.clone())
            .or_else(|| {
                self.cloud_ui
                    .sessions
                    .machines()
                    .iter()
                    .find(|candidate| candidate.id == machine)
                    .and_then(|candidate| candidate.info.title.clone())
            })
            .unwrap_or_else(|| "Session".into());
        // Only this machine's question goes: another session of the same archive may still be asking.
        self.cloud_ui.questions.answered(machine);
        // The rows leave now, not when the call answers: a sleeping machine wakes first, so its commits can be checked.
        Ending::start(self, machine, end, window, cx);
        let wait = Ending::wait(cx);
        let (machine, session) = (machine.to_string(), session.to_string());
        let id = machine.clone();
        on_runtime(
            window,
            cx,
            async move {
                tokio::time::sleep(wait).await;
                let machines = crate::machines::get();
                crate::cloud::end_session(&machines, &cloud, &id, end, force).await
            },
            move |this, ended, window, cx| this.cloud_ended(&session, machine, &title, end, ended, window, cx),
        );
    }

    /// The end of session `session` answered ([`Self::end_cloud`]): it went with its machine, or its row comes back.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn cloud_ended(
        &mut self,
        session: &str,
        machine: String,
        title: &str,
        end: End,
        ended: Result<crate::cloud::Ended, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ended {
            Ok(crate::cloud::Ended::Gone) => {
                Ending::gone(self, &machine, session, window, cx);
                // A deleted row just leaves, as a session on this computer does.
                if end == End::Archive {
                    self.show_notice(words::ended_text(title, end), None, row_exit::DELETED_STAY, cx);
                }
                self.machines_changed(cx);
            }
            Ok(crate::cloud::Ended::Unpushed(unpushed)) => {
                Ending::stayed(self, &machine, cx);
                self.cloud_ui.questions.ask(Question {
                    text: words::unpushed_text(title, &unpushed, end).into(),
                    machine,
                    end,
                });
            }
            Err(error) => {
                Ending::stayed(self, &machine, cx);
                let text = cloud_ending::failed_text(title, end, &error);
                self.show_notice(text, None, nexus_desktop_core::notice::NOTICE, cx);
            }
        }
    }

    /// Cloud session `session` and its machine are gone. Ended while it started: its waiting messages go, and so does
    /// its start. On screen, New session takes its place.
    /// [`Ending::gone`] forgets the rest.
    pub(super) fn cloud_session_gone(&mut self, session: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ours = |start: &CloudStart| start.is_session(session);
        if let Some(ended) = self.cloud_ui.starts.take_session(session) {
            ended.start.waiting.end();
            super::cloud_saved::SavedStarts::sync(self);
        }
        let open = self.starting_cloud().filter(|start| ours(start));
        if let Some(start) = open {
            start.waiting.end();
        }
        if open.is_some() || matches!(&self.view, View::Code(open) if open.id == session) {
            self.open_new_code(window, cx);
        }
    }

    /// The cloud machine holding session `session` (`machineForSession`), when one does.
    pub(super) fn cloud_machine_for(&self, session: &str) -> Option<String> {
        self.cloud_machine_of_session(session).map(|machine| machine.id.clone())
    }

    /// The first question about commits on no remote, with its "anyway" action. When more wait, it says how many.
    pub(super) fn render_cloud_question(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (question, count) = self.cloud_ui.questions.first()?;
        let (machine, end) = (question.machine.clone(), question.end);
        let kept = machine.clone();
        let text: SharedString = if count > 1 {
            format!("{} (1 of {count})", question.text).into()
        } else {
            question.text.clone()
        };
        let session = self
            .cloud_ui
            .sessions
            .machines()
            .iter()
            .find(|candidate| candidate.id == machine)
            .and_then(|candidate| candidate.info.session_id.clone())
            .unwrap_or_default();
        Some(
            h_flex()
                .gap(px(10.))
                .px(px(16.))
                .pt(px(10.))
                .text_size(px(13.5))
                .text_color(palette.muted)
                .child(div().flex_1().min_w(px(0.)).child(text))
                .child(
                    ui::danger_button("cloud-end-anyway", words::anyway(end), palette).on_click(cx.listener(
                        move |this, _, window, cx| this.end_cloud(&session, &machine, end, true, window, cx),
                    )),
                )
                .child(
                    ui::button("cloud-end-keep", "Keep", palette).on_click(cx.listener(move |this, _, _, cx| {
                        this.cloud_ui.questions.answered(&kept);
                        cx.notify();
                    })),
                )
                .into_any_element(),
        )
    }
}

/// Whether the open start stopped because Nexus closed: its machine is gone, so only a new one can start it.
fn is_stopped(pending: Option<&super::code_view::Pending>) -> bool {
    pending
        .and_then(|pending| pending.failed.as_deref())
        .is_some_and(|failed| failed == crate::cloud::project_start::STOPPED)
}

/// The question before Start again, in the line's place, as the one before unpushed commits go
/// (`render_cloud_question`).
fn start_again_question(palette: Palette, cx: &mut Context<Workspace>) -> AnyElement {
    h_flex()
        .debug_selector(|| "start-again-question".into())
        .w_full()
        .flex_wrap()
        .gap(px(8.))
        .px(px(4.))
        .text_sm()
        .text_color(palette.muted)
        .child(
            div()
                .flex_grow(1.)
                .flex_basis(px(200.))
                .min_w(px(0.))
                .child(tr("Starting again uses a new machine.")),
        )
        .child(
            h_flex()
                .flex_none()
                .ml_auto()
                .gap(px(8.))
                .child(
                    text_button("start-again", tr("Start again"), true, palette)
                        .debug_selector(|| "start-again".into())
                        .on_click(cx.listener(|this, _, window, cx| this.retry_pending(window, cx))),
                )
                .child(
                    text_button("start-again-cancel", tr("Cancel"), false, palette)
                        .debug_selector(|| "start-again-cancel".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cloud_ui.start_again = None;
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

/// A card in the composer's place.
pub(super) fn card(palette: Palette) -> Div {
    v_flex()
        .w_full()
        .gap(px(10.))
        .p(px(16.))
        .rounded(px(16.))
        .bg(palette.raised)
        .border_1()
        .border_color(palette.border)
}

pub(super) fn title_line(text: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.foreground)
        .child(text.into())
}

pub(super) fn note_line(text: impl Into<SharedString>, palette: Palette) -> Div {
    div().text_size(px(13.)).text_color(palette.muted).child(text.into())
}

/// Whether this build runs the cloud machines ([`crate::cloud::get`]).
fn cloud_runs() -> bool {
    #[cfg(test)]
    if CLOUD_FOR_TEST.with(|here| here.get().unwrap_or(false)) {
        return true;
    }
    crate::cloud::get().is_some()
}

#[cfg(test)]
thread_local! {
    /// Whether a test draws the cloud cards as if the cloud machines ran here (`set_cloud_for_test`).
    static CLOUD_FOR_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Draw the cloud cards in a test as if the cloud machines ran here: a test has no live cloud, and the card is
/// drawn from the account alone (`Workspace::cloud_ui.account`).
#[cfg(test)]
pub(super) fn set_cloud_for_test(runs: bool) {
    CLOUD_FOR_TEST.with(|here| here.set(Some(runs)));
}

#[cfg(test)]
#[path = "cloud_start_failure_tests.rs"]
pub(super) mod start_failure_tests;

#[cfg(test)]
mod tests {
    use super::{keep_start, new_owner};
    use crate::cloud::CloudStart;
    use crate::cloud::waiting::{Message, Push, Waiting};
    use crate::code_run::NewSession;
    use nexus_workbench::event::{SessionAgent, Via};

    /// A start that fails while another session is open still has its typed messages.
    #[test]
    fn a_failed_start_keeps_every_message_for_new_session() {
        let mut start = CloudStart {
            request_id: "r".into(),
            repo: "acme/app".into(),
            new: NewSession {
                review: None,
                base: None,
                project_id: String::new(),
                agent: SessionAgent::Claude,
                model: None,
                permission_mode: "default".into(),
                effort: None,
                via: Via::Nexus,
                provider: None,
                worktree: false,
                text: "first".into(),
                attachments: Default::default(),
            },
            waiting: Waiting::default(),
            run: crate::cloud::project_start::ProjectRun::repo("acme/app"),
            memory: None,
            account: None,
        };
        start.new.attachments.upload = Some(std::sync::Arc::default());
        for text in ["second", "third"] {
            let message = Message {
                id: 0,
                text: text.into(),
                ..Message::default()
            };
            assert!(matches!(start.waiting.push(message), Push::Queued));
        }
        let kept = keep_start(&start);
        assert_eq!(kept.text, "first\n\nsecond\n\nthird");
        assert_eq!(kept.repo, "acme/app");
        assert!(
            kept.attachments.upload.is_none(),
            "a restored draft must start a fresh upload"
        );
        // Nothing is sent from the queue after that: the words live in one place.
        assert!(start.waiting.ended());
        assert!(start.waiting.texts().is_empty());
    }

    /// The messages kept from a start that failed behind the person's back reach the composer when New
    /// session opens later, as the note says.
    #[gpui_kit::test]
    fn kept_messages_reach_the_composer_when_new_session_opens_later(cx: &mut gpui_kit::TestAppContext) {
        // This fixture checks draft restoration, not discovery on the machine running the test.
        let _agents = crate::code_run::fixture_agents(Vec::new());
        use crate::workspace::Workspace;

        cx.update(gpui_kit::init);
        let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
        // Background HTTP replies must not wake GPUI's deterministic test scheduler.
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let gateway: std::sync::Arc<dyn crate::backend::Backend> = std::sync::Arc::new(gateway);
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            Workspace::with_machine_source(
                gateway,
                events,
                arrivals,
                false,
                super::super::machine_source::MachineSource::isolated(),
                window,
                cx,
            )
        });
        workspace.update_in(cx, |workspace, window, cx| {
            workspace.cloud_ui.kept = Some(super::KeptStart {
                refusal: None,
                text: "first\n\nsecond".into(),
                repo: "acme/app".into(),
                attachments: Default::default(),
            });
            workspace.open_new_code(window, cx);
            assert!(workspace.cloud_ui.kept.is_none(), "the kept start is taken");
            assert!(workspace.cloud_ui.on);
            assert_eq!(workspace.composer.text.read(cx).value().as_ref(), "first\n\nsecond");
        });
    }

    #[gpui_kit::test]
    fn fixture_machine_notifications_stay_separate_from_background_sources(cx: &mut gpui_kit::TestAppContext) {
        use super::super::{Workspace, machine_source::MachineSource};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        cx.update(gpui_kit::init);
        let source = MachineSource::isolated();
        let watched = source.machines.clone();
        let foreign = MachineSource::isolated().machines;
        let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            Workspace::with_machine_source(Arc::new(gateway), events, arrivals, false, source, window, cx)
        });
        cx.run_until_parked();
        let notifications = Arc::new(AtomicUsize::new(0));
        let observed = notifications.clone();
        let _subscription = cx.update(|_, cx| {
            cx.observe(&workspace, move |_, _| {
                observed.fetch_add(1, Ordering::SeqCst);
            })
        });
        // A real worker can publish its status without waking this fixture's deterministic scheduler.
        std::thread::spawn(move || {
            foreign
                .sink("other")
                .status(&nexus_remote::machine::Status::Connecting { attempt: 1 })
        })
        .join()
        .expect("foreign source publishes without entering the fixture scheduler");
        cx.run_until_parked();
        assert_eq!(
            notifications.load(Ordering::SeqCst),
            0,
            "foreign changes do not notify this workspace"
        );
        // The isolated watcher still runs; its controlled changes reach the same handler as production.
        watched
            .sink("fixture")
            .status(&nexus_remote::machine::Status::Connecting { attempt: 1 });
        cx.run_until_parked();
        assert!(
            notifications.load(Ordering::SeqCst) > 0,
            "the fixture's own source still notifies the workspace"
        );
    }

    #[test]
    fn a_new_organization_or_a_first_account_is_a_new_owner() {
        use crate::workspace::gateway_chat::tests::account;
        let ada = account("a", "ada");
        assert!(new_owner(Some(&ada), &account("b", "ada")), "organization switch");
        assert!(new_owner(Some(&ada), &account("a", "bob")), "person switch");
        assert!(new_owner(None, &ada), "first account after sign-out");
        assert!(!new_owner(Some(&ada), &ada), "the same account keeps the pick");
    }

    /// A pick belongs to one account: a sign-out or a Gateway switch (`clear_session`) takes it with the account.
    #[gpui_kit::test]
    fn a_picked_repository_does_not_outlive_its_session(cx: &mut gpui_kit::TestAppContext) {
        use crate::cloud::CloudRepo;
        use crate::workspace::Workspace;

        let _agents = crate::code_run::fixture_agents(Vec::new());
        cx.update(gpui_kit::init);
        // This tests session cleanup, so live Gateway replies and machine changes must not wake its scheduler.
        let gateway = crate::gateway::Gateway::for_view_test(crate::code_run::runtime());
        let (_send, events) = futures::channel::mpsc::unbounded();
        let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
        let gateway: std::sync::Arc<dyn crate::backend::Backend> = std::sync::Arc::new(gateway);
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            let mut workspace = Workspace::with_machine_source(
                gateway,
                events,
                arrivals,
                false,
                super::super::machine_source::MachineSource::isolated(),
                window,
                cx,
            );
            workspace._code_poll = gpui_kit::Task::ready(());
            workspace
        });
        cx.run_until_parked();
        workspace.update_in(cx, |workspace, _, cx| {
            workspace.cloud_ui.repo = Some(CloudRepo {
                name: "acme/api".into(),
                url: "https://github.com/acme/api".into(),
                private: false,
                pushed_at: None,
            });
            workspace.clear_session(cx);
            assert!(workspace.cloud_ui.repo.is_none());
        });
        cx.run_until_parked();
    }
}
