//! A cloud machine's own setup at boot: its session's repository cloned, or its saved copy brought up to
//! date, and the project's setup script run, with no app connected. When Gateway created the machine for a session
//! on a GitHub repository, for a person GitHub lets read it, its `cloud.json` names the repository and a grant. The
//! host starts this once at boot (`Api::begin_cloud_setup`), and asks Gateway for a GitHub App token that may only read
//! that repository ([`TokenSource`]). The token stays in memory and in git's environment ([`clone::GithubAuth`]); it is
//! never written.
//!
//! Where it stands lives here, on the machine: `idle`, `cloning` (git's stage and percent), `setup`, `ready` (its
//! project) or `failed` (why). The apps read it (`wb_cloud_setup`) and wait for it instead of cloning, so a closed app
//! or a dropped connection never stops it. A failure waits for the person's Try again (`wb_cloud_setup_retry`), which
//! runs it again with a new token. A failed setup script (an exit other than 0, the time limit, git config it
//! planted) fails it too, with why; its clone stays, and Try again runs only the script. An app's own clone of the
//! same repository (`wb_project_clone`, an older app) waits
//! for it too and answers its project, so the repository is never cloned twice.
//!
//! The state is saved in a file under the host's folder at each step, so a host that restarts (a wake, a crash) knows
//! it: a ready or failed setup stays so, and one that stopped midway runs again from its step. A clone cut off midway
//! is removed first.
//!
//! A project's machine names more repositories, primary first. Each one is cloned beside the primary, in the same
//! folder, with its own token ([`Sibling`]). One that cannot be had (no token, a failed clone) is left out, with why
//! ([`LeftOut`]), and the rest go on.
//!
//! A machine made for a Nexus project also names the project's folder ([`Setup::set_project_folder`]), as the desktop
//! names its own copy: every repository is cloned into `~/<folder>/`, and that folder is the project and the agent's
//! working folder ([`Setup::project_root`]). Without one (a machine from a repository alone, an older Gateway) the
//! repositories go side by side in the home folder, and the primary is the project.
//!
//! The setup script runs once, after every repository is cloned, in the project's folder: a folder made for the run
//! that links each repository by its folder name (`clone::project_folder`). A script reaches a repository with
//! `cd <folder>`. The script is the project's own, saved in Nexus ([`Setup::set_script`]), or else the Nexus default
//! ([`crate::default_setup::SCRIPT`]). A repository's own `.agents/setup` never runs. The script is written into the
//! primary's git folder ([`clone::SAVED_SETUP`]), never its working tree. So `git status` stays clean, and the agent
//! cannot commit it.
//!
//! `idle` means the machine has no setup of its own: no `cloud.json` setup (the feature is off, or the person's GitHub
//! access was not proven), an older host, or Gateway withdrew the grant. The apps then clone as before.

use nexus_task::SpawnBoxed;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

pub use crate::clone::Checkout;
use crate::clone::{self, GithubAuth, Progress};
use crate::cloud_start::{Record, StartSteps, StepKind};
use crate::event::Project;
use crate::now_ms;
use crate::project_env::{self, Secrets};

mod siblings;

/// Where the repository goes on the machine without a project folder: the home folder, as the apps' cloud clone
/// (`CLONE_PARENT`).
pub const PARENT: &str = "~";

/// Whether `name` is one plain folder the project's repositories may go in, under the home folder: not empty, no path
/// separator or control character, not hidden (`.`), not read as an option (`-`), and short enough for any disk.
pub fn project_folder_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && name.trim() == name
        && !name.starts_with(['.', '-'])
        && !name.chars().any(|c| matches!(c, '/' | '\\') || c.is_control())
}

/// The stage the apps show while the setup script runs.
pub const RUNNING_SETUP: &str = "Running setup";

/// Why a token could not be had from Gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenError {
    /// Gateway no longer gives one for this machine (the grant ran out or is not this machine's): the setup goes back
    /// to `idle`, and the app clones with the person's own sign-in.
    Withdrawn(String),
    /// Anything else: the setup fails with this, and Try again asks again.
    Failed(String),
}

/// Gives the setup its GitHub token: the host asks Gateway with the machine's own Nexus token and the grant.
pub trait TokenSource: Send + Sync {
    fn token(&self) -> BoxFuture<'static, Result<String, TokenError>>;

    /// The setup is ready: Gateway ends the grant, so nothing on the machine can ask for a token any more. A failure
    /// is only logged by the caller's source: the grant also runs out by itself.
    fn done(&self) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }

    /// The clone finished, before the setup script runs: the host tells Gateway, to time the start. Best effort: a
    /// failure is only logged by the caller's source, and an older Gateway that does not know the call is not an
    /// error. Nothing by default.
    fn clone_done(&self) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }
}

/// Another repository of the machine's project, cloned beside the primary with its own token, in its folder at its
/// base branch (`checkout`; the default for an older Gateway).
#[derive(Clone)]
pub struct Sibling {
    /// GitHub's `owner/name`.
    pub repo: String,
    pub token: Arc<dyn TokenSource>,
    pub checkout: Checkout,
}

/// A sibling with its token, or why it has none ([`sibling_auths`]).
#[derive(Debug, Clone)]
pub struct SiblingAuth {
    pub repo: String,
    pub checkout: Checkout,
    pub auth: Result<GithubAuth, String>,
}

/// One repository the setup checks out, as the apps show it: `owner/name`, its folder's name and its base branch (None:
/// the default branch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoView {
    pub repo: String,
    pub folder: String,
    pub branch: Option<String>,
}

impl RepoView {
    fn of(repo: &str, checkout: &Checkout) -> RepoView {
        RepoView {
            repo: repo.to_string(),
            folder: checkout
                .folder
                .clone()
                .unwrap_or_else(|| repo.rsplit('/').next().unwrap_or(repo).to_string()),
            branch: checkout.branch.clone(),
        }
    }
}

/// A repository of the project the setup could not check out, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub repo: String,
    pub reason: String,
}

/// The setup's step.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Idle,
    Cloning(Progress),
    Setup,
    Ready { project_id: String },
    Failed { reason: String },
}

/// What `wb_cloud_setup` answers (contract.ts `CloudSetup`): the state, its repository (`owner/name`), git's stage
/// and percent while it clones, the project once ready, and why it failed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub state: &'static str,
    pub repo: Option<String>,
    pub stage: Option<String>,
    pub percent: Option<u8>,
    pub project: Option<Project>,
    pub reason: Option<String>,
    /// Why the last `.agents/resume` failed or timed out, for the status line. None when it passed or none ran. It never
    /// changes `state`: a failed resume does not block the machine.
    pub resume: Option<String>,
    /// The project's other repositories that are not on the machine, and why.
    pub left_out: Vec<LeftOut>,
    /// Every repository the setup checks out, primary first, each with its folder and base branch. Empty when idle.
    pub repos: Vec<RepoView>,
    /// The start's steps with their times ([`crate::cloud_start`]). None when the machine recorded none.
    pub start: Option<StartSteps>,
}

/// A failure reason plus any complete, unshortened command output.
#[derive(Clone)]
pub struct FailureReport {
    pub reason: String,
    pub output: Option<Arc<ReportOutput>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReportOutput {
    pub stdout: String,
    pub stderr: String,
}

/// Supplies the environment for `.agents/resume`. The hook waits while this returns `None`.
pub type ResumeEnv = Arc<dyn Fn() -> Option<Vec<(String, String)>> + Send + Sync>;

/// The saved state: the step, and where the repository is once its folder was chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    repo: String,
    state: String,
    #[serde(default)]
    path: Option<PathBuf>,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report_reason: Option<String>,
    /// Whether the clone (or the saved copy) was done at `path`: a failure after it was the setup script's, and Try
    /// again runs only that.
    #[serde(default)]
    cloned: bool,
    /// The folders of the other repositories, each saved before its clone starts.
    #[serde(default)]
    siblings: Vec<PathBuf>,
    #[serde(default)]
    left_out: Vec<LeftOut>,
    /// The start's steps: a host that replaces this one midway goes on with them.
    #[serde(default, skip_serializing_if = "Record::is_empty")]
    start: Record,
}

#[derive(Default)]
struct Inner {
    /// GitHub's `owner/name`, as Gateway gave it.
    repo: Option<String>,
    phase: Option<Phase>,
    /// The repository's folder once chosen.
    path: Option<PathBuf>,
    /// The clone at `path` is done: what runs now is the setup script.
    cloned: bool,
    file: Option<PathBuf>,
    token: Option<Arc<dyn TokenSource>>,
    /// The environment for `.agents/resume`, set by the host.
    resume_env: Option<ResumeEnv>,
    /// Why the last `.agents/resume` failed.
    resume: Option<String>,
    /// A `.agents/resume` runs now: a second trigger waits for it instead of running beside it.
    resuming: bool,
    /// The project's other repositories, as Gateway gave them.
    siblings: Vec<Sibling>,
    /// The primary's folder and base branch, as Gateway gave them.
    checkout: Checkout,
    sibling_paths: Vec<PathBuf>,
    left_out: Vec<LeftOut>,
    /// The project's saved setup script. None: the Nexus default runs.
    script: Option<String>,
    /// The project's folder under the home folder, which holds every repository. None: they go in the home folder.
    project_folder: Option<String>,
    /// Where the project's secrets come from, set by the host on a cloud machine.
    project_env: Option<Arc<dyn project_env::Source>>,
    failure_report: Option<FailureReport>,
    start: Record,
}

/// The machine's setup: one per host. Cloned, it is the same.
#[derive(Clone, Default)]
pub struct Setup(Arc<Mutex<Inner>>);

/// How a run starts: from the clone, or with the clone done (a run cut off during the setup script).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    Clone,
    SetupAt(PathBuf),
}

impl Setup {
    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Takes the setup of `repo`, saved in `file`, with its token from `token`. What the file says decides the start:
    /// None when there is nothing to run (it was ready or failed, or a setup was taken already).
    pub fn claim(&self, repo: &str, file: PathBuf, token: Arc<dyn TokenSource>, home: &Path) -> Option<Start> {
        let mut inner = self.inner();
        if inner.repo.is_some() {
            return None;
        }
        let saved = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<Saved>(&text).ok())
            .filter(|saved| saved.repo == repo);
        inner.repo = Some(repo.to_string());
        inner.file = Some(file);
        inner.token = Some(token);
        let (siblings, left_out) = saved
            .as_ref()
            .map(|saved| (saved.siblings.clone(), saved.left_out.clone()))
            .unwrap_or_default();
        if saved.as_ref().is_some_and(|saved| saved.state == "cloning") {
            for path in siblings.iter().filter(|path| inside_home(path, home)) {
                let _ = std::fs::remove_dir_all(path);
            }
        } else {
            inner.sibling_paths = siblings;
            inner.left_out = left_out;
        }
        if let Some(saved) = &saved {
            inner.start = saved.start.clone();
        }
        let start = match saved {
            Some(Saved {
                state,
                project_id: Some(project_id),
                path,
                ..
            }) if state == "ready" => {
                inner.path = path;
                inner.phase = Some(Phase::Ready { project_id });
                None
            }
            Some(Saved {
                state,
                reason,
                report_reason,
                path,
                cloned,
                ..
            }) if state == "failed" => {
                inner.path = path;
                inner.cloned = cloned;
                inner.failure_report = report_reason.map(|reason| FailureReport { reason, output: None });
                inner.phase = Some(Phase::Failed {
                    reason: reason.unwrap_or_else(|| "The setup failed.".into()),
                });
                None
            }
            Some(Saved {
                state,
                path: Some(path),
                ..
            }) if state == "setup" && path.join(".git").is_dir() => Some(Start::SetupAt(path)),
            Some(Saved {
                state,
                path: Some(path),
                ..
            }) if state == "cloning" => {
                // A clone cut off midway: only a folder of the home's that the setup chose is removed.
                if inside_home(&path, home) {
                    let _ = std::fs::remove_dir_all(&path);
                }
                Some(Start::Clone)
            }
            _ => Some(Start::Clone),
        };
        if start.is_some() {
            inner.phase = Some(Phase::Cloning(Progress::stage("Finding the repository")));
        }
        begin_at(&mut inner.start, start.as_ref());
        start
    }

    /// The project's other repositories, primary excluded, in order. Set before [`Setup::claim`].
    pub fn set_siblings(&self, siblings: Vec<Sibling>) {
        self.inner().siblings = siblings;
    }

    pub(crate) fn siblings(&self) -> Vec<Sibling> {
        self.inner().siblings.clone()
    }

    /// The primary's folder and base branch. Set before [`Setup::claim`]; the default (an older Gateway) is the
    /// repository's name at its default branch.
    pub fn set_checkout(&self, checkout: Checkout) {
        self.inner().checkout = checkout;
    }

    fn checkout(&self) -> Checkout {
        self.inner().checkout.clone()
    }

    /// The project's saved setup script; none or a blank one runs the Nexus default. Set before [`Setup::claim`].
    pub fn set_script(&self, script: Option<String>) {
        self.inner().script = script.filter(|script| !script.trim().is_empty());
    }

    fn script(&self) -> Option<String> {
        self.inner().script.clone()
    }

    /// The project's folder under the home folder ([`project_folder_ok`]); none, or one that is not a plain folder,
    /// keeps the repositories in the home folder. Set before [`Setup::claim`].
    pub fn set_project_folder(&self, folder: Option<String>) {
        if let Some(bad) = folder.as_deref().filter(|folder| !project_folder_ok(folder)) {
            eprintln!("nexus-workbench: {bad:?} is not a plain folder name; the repositories go in the home folder");
        }
        self.inner().project_folder = folder.filter(|folder| project_folder_ok(folder));
    }

    /// Where the repositories are cloned: `~/<project folder>`, else the home folder ([`PARENT`]).
    fn parent(&self) -> String {
        match &self.inner().project_folder {
            Some(folder) => format!("~/{folder}"),
            None => PARENT.to_string(),
        }
    }

    /// The project's folder on this machine, which holds every repository: the project and the agent's working folder.
    /// None without a project folder: the primary repository is the project then.
    pub fn project_root(&self, home: &Path) -> Option<PathBuf> {
        self.inner().project_folder.as_ref().map(|folder| home.join(folder))
    }

    /// The folder the machine's project is, and its sessions start in, once the primary is at `primary`: the project's
    /// folder when the primary is in it, else the primary itself (no project folder, or an app's own clone took the
    /// repository elsewhere).
    pub fn project_path(&self, home: &Path, primary: &Path) -> PathBuf {
        self.project_root(home)
            .filter(|root| primary.starts_with(root))
            .unwrap_or_else(|| primary.to_path_buf())
    }

    /// The primary's folder once chosen.
    pub fn folder(&self) -> Option<PathBuf> {
        self.inner().path.clone()
    }

    /// The folders of the other repositories cloned beside the primary.
    fn sibling_folders(&self) -> Vec<PathBuf> {
        self.inner()
            .sibling_paths
            .iter()
            .filter(|path| path.join(".git").is_dir())
            .cloned()
            .collect()
    }

    /// The other repositories left out, and why.
    pub fn left_out(&self) -> Vec<LeftOut> {
        self.inner().left_out.clone()
    }

    /// A new run of the clones: no other repository is on the machine yet.
    fn clear_siblings(&self) {
        let mut inner = self.inner();
        inner.sibling_paths.clear();
        inner.left_out.clear();
    }

    /// The folder another repository's clone goes in, saved before git starts, as [`Setup::cloning_at`].
    fn sibling_at(&self, path: &Path) {
        let mut inner = self.inner();
        inner.sibling_paths.push(path.to_path_buf());
        save(&inner, "cloning");
    }

    fn leave_out(&self, repo: &str, reason: String) {
        eprintln!("nexus-workbench: {repo} is left out of the machine: {reason}");
        self.inner().left_out.push(LeftOut {
            repo: repo.to_string(),
            reason,
        });
    }

    /// Sets the environment for `.agents/resume`.
    pub fn set_resume_env(&self, env: ResumeEnv) {
        self.inner().resume_env = Some(env);
    }

    /// Sets where the project's secrets come from: the setup script and `.agents/resume` ask it each time they run.
    pub fn set_project_env(&self, source: Arc<dyn project_env::Source>) {
        self.inner().project_env = Some(source);
    }

    /// The project's secrets for `phase`: none when no source was set (no cloud machine, an older host). An error is
    /// why Nexus could not give them.
    pub async fn project_secrets(&self, phase: project_env::Phase) -> Result<Secrets, String> {
        let source = self.inner().project_env.clone();
        match source {
            Some(source) => source.env(phase).await,
            None => Ok(Secrets::default()),
        }
    }

    /// Takes the hook folder and environment when setup is ready, the host supplies an environment, and no hook runs.
    pub(crate) fn take_resume(&self) -> Option<(PathBuf, Vec<(String, String)>)> {
        let mut inner = self.inner();
        if inner.resuming || !matches!(inner.phase, Some(Phase::Ready { .. })) {
            return None;
        }
        let path = inner.path.clone()?;
        let env = inner.resume_env.clone()?();
        let env = env?;
        inner.resuming = true;
        Some((path, env))
    }

    pub(crate) fn resumed(&self, outcome: Result<(), String>) {
        let mut inner = self.inner();
        inner.resuming = false;
        inner.resume = outcome.err();
    }

    /// The repository, while the machine has a setup of its own.
    pub fn repo(&self) -> Option<String> {
        let inner = self.inner();
        match inner.phase {
            None | Some(Phase::Idle) => None,
            Some(_) => inner.repo.clone(),
        }
    }

    /// Tells the token source the clone is done, in the background. Nothing without a running runtime (a test).
    fn clone_finished(&self) {
        let Some(source) = self.token_source() else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn_boxed(source.clone_done());
        }
    }

    pub(crate) fn token_source(&self) -> Option<Arc<dyn TokenSource>> {
        self.inner().token.clone()
    }

    /// Whether the setup clones or runs the setup script now.
    pub fn running(&self) -> bool {
        matches!(self.inner().phase, Some(Phase::Cloning(_) | Phase::Setup))
    }

    /// From failed to running again (Try again), and where the run starts: only the setup script when that is what
    /// failed and the clone is still there, else the clone. None when it had not failed.
    pub(crate) fn restart(&self) -> Option<Start> {
        let mut inner = self.inner();
        if !matches!(inner.phase, Some(Phase::Failed { .. })) {
            return None;
        }
        inner.failure_report = None;
        let start = match inner.path.clone() {
            Some(path) if inner.cloned && path.join(".git").is_dir() => {
                inner.phase = Some(Phase::Setup);
                Start::SetupAt(path)
            }
            _ => {
                inner.phase = Some(Phase::Cloning(Progress::stage("Finding the repository")));
                Start::Clone
            }
        };
        begin_at(&mut inner.start, Some(&start));
        Some(start)
    }

    /// git's progress while it clones.
    pub fn progress(&self, progress: Progress) {
        let mut inner = self.inner();
        if matches!(inner.phase, Some(Phase::Cloning(_))) {
            inner.phase = Some(Phase::Cloning(progress));
        }
    }

    /// The folder the clone goes in, saved before git starts, so a restart can remove a clone cut off midway.
    /// The saved copy's folder too, before it moves there: a restart removes a copy cut off in its refresh.
    pub fn cloning_at(&self, path: &Path) {
        let mut inner = self.inner();
        inner.path = Some(path.to_path_buf());
        inner.cloned = false;
        save(&inner, "cloning");
    }

    pub fn setting_up(&self, path: &Path) {
        let mut inner = self.inner();
        inner.path = Some(path.to_path_buf());
        inner.cloned = true;
        inner.phase = Some(Phase::Setup);
        inner.start.begin(StepKind::Setup, now_ms());
        save(&inner, "setup");
    }

    pub fn ready(&self, project_id: String) {
        let mut inner = self.inner();
        inner.phase = Some(Phase::Ready { project_id });
        inner.start.begin(StepKind::Agent, now_ms());
        save(&inner, "ready");
    }

    /// The host has the machine's session: the start's last step ends. Nothing for a later session.
    pub(crate) fn session_created(&self) {
        let mut inner = self.inner();
        if matches!(inner.phase, Some(Phase::Ready { .. })) && inner.start.end(now_ms()) {
            save(&inner, "ready");
        }
    }

    pub fn fail(&self, reason: String) {
        let mut inner = self.inner();
        eprintln!("nexus-workbench: the machine's setup failed: {reason}");
        if inner.failure_report.is_none() {
            inner.failure_report = Some(FailureReport {
                reason: reason.clone(),
                output: None,
            });
        }
        inner.phase = Some(Phase::Failed { reason });
        inner.start.end(now_ms());
        save(&inner, "failed");
    }

    /// No setup of the machine's own any more: the apps clone as before. Its file goes.
    pub fn withdraw(&self, why: &str) {
        let mut inner = self.inner();
        eprintln!("nexus-workbench: the machine's setup was withdrawn: {why}");
        inner.phase = Some(Phase::Idle);
        inner.start.clear();
        // Saved, not removed: the machine's preparation script holds the person's secrets back
        // until the setup is ready, failed or withdrawn.
        save(&inner, "withdrawn");
    }

    /// The project's id once ready.
    pub fn ready_project(&self) -> Option<String> {
        match &self.inner().phase {
            Some(Phase::Ready { project_id }) => Some(project_id.clone()),
            _ => None,
        }
    }

    /// Whether the clone stands at its folder after the setup went past it (a failed setup script keeps it).
    pub fn kept_clone(&self) -> bool {
        let inner = self.inner();
        inner.cloned && inner.path.as_ref().is_some_and(|path| path.join(".git").is_dir())
    }

    /// Legacy saved failures only have a display summary that can contain clipped output.
    pub fn failure_report(&self) -> Option<FailureReport> {
        let inner = self.inner();
        match inner.phase {
            Some(Phase::Failed { .. }) => Some(inner.failure_report.clone().unwrap_or_else(|| FailureReport {
                reason: "The setup failed".into(),
                output: None,
            })),
            _ => None,
        }
    }

    /// Why it failed, when it did.
    pub fn failure(&self) -> Option<String> {
        match &self.inner().phase {
            Some(Phase::Failed { reason }) => Some(reason.clone()),
            _ => None,
        }
    }

    /// git's progress while it clones; the setup's stage while the setup script runs.
    pub fn stage(&self) -> Option<Progress> {
        match &self.inner().phase {
            Some(Phase::Cloning(progress)) => Some(progress.clone()),
            Some(Phase::Setup) => Some(Progress::stage(RUNNING_SETUP)),
            _ => None,
        }
    }

    /// Where it stands, with `project` to read the ready one's project.
    pub fn view(&self, project: impl FnOnce(&str) -> Option<Project>) -> View {
        let (phase, repo, left_out, repos, start) = {
            let inner = self.inner();
            let repos = inner.repo.iter().map(|repo| RepoView::of(repo, &inner.checkout));
            let siblings = inner
                .siblings
                .iter()
                .map(|sibling| RepoView::of(&sibling.repo, &sibling.checkout));
            (
                inner.phase.clone().unwrap_or(Phase::Idle),
                inner.repo.clone(),
                inner.left_out.clone(),
                repos.chain(siblings).collect(),
                inner.start.answer(now_ms()),
            )
        };
        let mut view = View {
            state: "idle",
            repo: None,
            stage: None,
            percent: None,
            project: None,
            reason: None,
            resume: self.inner().resume.clone(),
            left_out: Vec::new(),
            repos: Vec::new(),
            start: None,
        };
        if phase == Phase::Idle {
            return view;
        }
        view.repo = repo;
        view.left_out = left_out;
        view.repos = repos;
        view.start = start;
        match phase {
            Phase::Idle => {}
            Phase::Cloning(progress) => {
                view.state = "cloning";
                view.stage = Some(progress.stage);
                view.percent = progress.percent;
            }
            Phase::Setup => {
                view.state = "setup";
                view.stage = Some(RUNNING_SETUP.into());
            }
            Phase::Ready { project_id } => match project(&project_id) {
                Some(found) => {
                    view.state = "ready";
                    view.project = Some(found);
                }
                // The person removed its project since: the machine has no setup of its own to wait for.
                None => {
                    return View {
                        repo: None,
                        left_out: Vec::new(),
                        repos: Vec::new(),
                        start: None,
                        ..view
                    };
                }
            },
            Phase::Failed { reason } => {
                view.state = "failed";
                view.reason = Some(reason);
            }
        }
        view
    }
}

/// The start's step a run begins with. None: nothing runs, and the steps stay as they are.
fn begin_at(steps: &mut Record, start: Option<&Start>) {
    match start {
        Some(Start::Clone) => {
            steps.clear();
            steps.begin(StepKind::Code, now_ms());
        }
        Some(Start::SetupAt(_)) => steps.begin(StepKind::Setup, now_ms()),
        None => {}
    }
}

/// Saves the state as `state`. A failure is only logged: the setup goes on, and a restart runs it again.
fn save(inner: &Inner, state: &str) {
    let (Some(file), Some(repo)) = (&inner.file, &inner.repo) else {
        return;
    };
    let saved = Saved {
        repo: repo.clone(),
        state: state.into(),
        path: inner.path.clone(),
        project_id: match &inner.phase {
            Some(Phase::Ready { project_id }) => Some(project_id.clone()),
            _ => None,
        },
        reason: match &inner.phase {
            Some(Phase::Failed { reason }) => Some(reason.clone()),
            _ => None,
        },
        report_reason: inner.failure_report.as_ref().map(|report| report.reason.clone()),
        cloned: inner.cloned,
        siblings: inner.sibling_paths.clone(),
        left_out: inner.left_out.clone(),
        start: inner.start.clone(),
    };
    let text = serde_json::to_string_pretty(&saved).unwrap_or_default();
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Err(error) = std::fs::write(file, format!("{text}\n")) {
        eprintln!(
            "nexus-workbench: could not save the setup's state in {}: {error}",
            file.display()
        );
    }
}

/// Runs `.agents/resume` for at most `limit` after setup is ready and `agent.env` contains an allowed pair.
/// Returns whether the hook ran and records failures for the status line ([`View::resume`]).
/// Run this off the async threads.
pub fn resume(setup: &Setup, home: &Path, limit: std::time::Duration) -> bool {
    let Some((path, env)) = setup.take_resume() else {
        return false;
    };
    resume_at(setup, &path, home, &env, &Secrets::default(), limit);
    true
}

/// Runs `.agents/resume` at `path`, taken with [`Setup::take_resume`], with `env` and the project's `secrets` whose
/// names `env` lacks, and records how it went. Run this off the async threads.
pub(crate) fn resume_at(
    setup: &Setup,
    path: &Path,
    home: &Path,
    env: &[(String, String)],
    secrets: &Secrets,
    limit: std::time::Duration,
) {
    setup.resumed(clone::run_agents_resume(path, home, env, secrets, limit));
}

/// Whether `path`, read from the saved state on disk, is a folder strictly inside `home` that a recursive delete may
/// take. `Path::starts_with` compares parts, so `<home>/../x` would pass it: any part that is not a plain name (`..`,
/// `.`, a root) is refused first.
fn inside_home(path: &Path, home: &Path) -> bool {
    use std::path::Component;
    let Ok(rest) = path.strip_prefix(home) else {
        return false;
    };
    !rest.as_os_str().is_empty() && rest.components().all(|part| matches!(part, Component::Normal(_)))
}

/// `repo` (`owner/name`, from Gateway's `cloud.json`) split in two, when both are GitHub names ([`clone::github_name`]):
/// a name like `..` would reach outside the clone's folder, and the owner goes into the clone's URL.
fn owner_and_name(repo: &str) -> Option<(&str, &str)> {
    let (owner, name) = repo.split_once('/')?;
    (clone::github_name(owner) && clone::github_name(name) && !owner.starts_with('.')).then_some((owner, name))
}

/// The clone's plan for GitHub's `repo` (`owner/name`): over HTTPS, signed in with the setup's token, not the CLI.
pub fn plan(repo: &str) -> Option<clone::Plan> {
    plan_at(repo, &Checkout::default()).ok()
}

/// [`plan`] into `at`'s folder (else the repository's name) at `at`'s branch (else the default branch). Why not, for a
/// repository that is not GitHub's or a folder or branch git must not be handed.
fn plan_at(repo: &str, at: &Checkout) -> Result<clone::Plan, String> {
    let (_, name) = owner_and_name(repo).ok_or_else(|| format!("{repo} is not a GitHub repository."))?;
    if let Some(problem) = at.problem() {
        return Err(format!("{repo}: {problem}"));
    }
    Ok(clone::Plan {
        urls: vec![format!("https://github.com/{repo}.git")],
        name: at.folder.clone().unwrap_or_else(|| name.to_string()),
        gh: false,
        branch: at.branch.clone(),
    })
}

/// The source the apps' clone reads `repo` as.
pub fn source(repo: &str) -> Option<clone::Source> {
    let (owner, name) = owner_and_name(repo)?;
    Some(clone::Source::GitHub {
        owner: owner.into(),
        repo: name.into(),
    })
}

/// The tokens of the project's other repositories, asked in order. A refused one leaves its repository out, with why.
pub async fn sibling_auths(siblings: &[Sibling]) -> Vec<SiblingAuth> {
    let mut auths = Vec::new();
    for sibling in siblings {
        let auth = match sibling.token.token().await {
            Ok(token) => GithubAuth::new(&token).ok_or_else(|| "Gateway's token has an unexpected shape.".to_string()),
            Err(TokenError::Withdrawn(why) | TokenError::Failed(why)) => Err(format!("No access: {why}")),
        };
        auths.push(SiblingAuth {
            repo: sibling.repo.clone(),
            checkout: sibling.checkout.clone(),
            auth,
        });
    }
    auths
}

/// Clones `repo` into the home folder with `auth`, or takes its saved copy (the clone alone), and runs the project's
/// setup script either way. The project's other repositories (`siblings`, each with its token or why it has none) are
/// cloned beside it first, at most four at the same time; one that fails is left out ([`Setup::left_out`]), and the run
/// goes on. From `start`: a run cut off during the setup script, or a Try again after it failed, runs only that again,
/// and needs no `auth`. When the clone step fails because an app's own clone took the folder (`known` says it is a
/// project), that clone is the repository's, and nothing more runs. Answers the repository's folder, or why it failed:
/// a failed setup script fails the run, whatever `known` says, and its clone stays.
/// `secrets` gives the project's for its setup ([`project_env::Phase::Setup`]), asked just before the script runs:
/// only it gets them. When they cannot be had, the setup fails with why, and Try again asks again.
#[allow(clippy::too_many_arguments)]
pub fn run(
    setup: &Setup,
    repo: &str,
    siblings: &[SiblingAuth],
    start: Start,
    home: &Path,
    path: &str,
    auth: Option<&GithubAuth>,
    known: &dyn Fn(&Path) -> bool,
    secrets: &dyn Fn() -> Result<Secrets, String>,
) -> Result<PathBuf, String> {
    let checkout = setup.checkout();
    let parent = setup.parent();
    let warm = |source: &clone::Source, chosen: &dyn Fn(&Path), progress: &dyn Fn(Progress)| {
        clone::warm(source, &checkout, &parent, home, path, auth, chosen, progress)
    };
    let agents = |dest: &Path, others: &[PathBuf], name: &str| {
        let secrets = setup_secrets(secrets)?;
        let mut output = None;
        let result = clone::project_setup(dest, others, name, home, path, &secrets, &|_| {}, &mut output);
        setup.inner().failure_report = output;
        result
    };
    let steps = Steps {
        warm: &warm,
        fetch: &clone::clone_with,
        agents: &agents,
    };
    run_with(setup, repo, siblings, start, home, path, auth, known, &steps)
}

/// The project's secrets for its setup script, asked of `secrets`. A script always runs (the saved one or the Nexus
/// default), so they are always asked.
fn setup_secrets(secrets: &dyn Fn() -> Result<Secrets, String>) -> Result<Secrets, String> {
    secrets().map_err(|why| format!("Could not get the project's secrets for its setup: {why}"))
}

/// Takes the saved copy of a source, when there is one, telling its folder before it moves there.
type Warm<'a> = &'a dyn Fn(&clone::Source, &dyn Fn(&Path), &dyn Fn(Progress)) -> Option<PathBuf>;

/// Clones a plan into a folder with a token ([`clone::clone_with`]).
/// Shared by the siblings' clones, which run at the same time.
type Fetch<'a> = &'a (dyn Fn(&clone::Plan, &Path, &str, &GithubAuth, &dyn Fn(Progress)) -> Result<(), String> + Sync);

/// Runs the setup script written in the primary's folder, with the other repositories' folders, under the name the
/// stage and a failure give it.
type Agents<'a> = &'a dyn Fn(&Path, &[PathBuf], &str) -> Result<(), String>;

/// What [`run_with`] runs: the saved copy's taker, the clone and the setup's runner.
struct Steps<'a> {
    warm: Warm<'a>,
    fetch: Fetch<'a>,
    agents: Agents<'a>,
}

/// [`run`], with its steps given.
#[allow(clippy::too_many_arguments)]
fn run_with(
    setup: &Setup,
    repo: &str,
    siblings: &[SiblingAuth],
    start: Start,
    home: &Path,
    path: &str,
    auth: Option<&GithubAuth>,
    known: &dyn Fn(&Path) -> bool,
    steps: &Steps,
) -> Result<PathBuf, String> {
    let Steps { warm, fetch, agents } = *steps;
    let checkout = setup.checkout();
    let parent = setup.parent();
    let dest = match start {
        Start::SetupAt(dest) => dest,
        Start::Clone => {
            let cloned = (|| {
                let source = source(repo).ok_or_else(|| format!("{repo} is not a GitHub repository."))?;
                // Checked first: a bad folder or branch from Gateway never reaches the saved copy or git.
                let plan = plan_at(repo, &checkout)?;
                let progress = |progress: Progress| setup.progress(progress);
                // The copy's folder is saved before its refresh, as a clone's: a restart midway removes it and clones.
                if let Some(dest) = warm(&source, &|dest| setup.cloning_at(dest), &progress) {
                    return Ok(dest);
                }
                let auth = auth.ok_or_else(|| format!("No access to {repo} for the clone."))?;
                let dest = clone::destination(&parent, &plan.name, home)?;
                setup.cloning_at(&dest);
                fetch(&plan, &dest, path, auth, &progress)?;
                // Not for a saved copy, which took no clone of its own: only a clone is timed.
                setup.clone_finished();
                Ok(dest)
            })();
            match cloned {
                Ok(dest) => {
                    setup.clear_siblings();
                    siblings::clone_siblings(setup, siblings, &parent, home, path, fetch);
                    dest
                }
                Err(error) => {
                    // An app's own clone took the folder meanwhile: its project is this repository's.
                    let folder = RepoView::of(repo, &checkout).folder;
                    let theirs = setup
                        .project_root(home)
                        .unwrap_or_else(|| home.to_path_buf())
                        .join(folder);
                    return if known(&theirs) { Ok(theirs) } else { Err(error) };
                }
            }
        }
    };
    setup.setting_up(&dest);
    // Written for each run: a script an earlier run left never runs in place of this one.
    let (script, name) = script_to_run(setup.script());
    install_script(&dest, &script)?;
    agents(&dest, &setup.sibling_folders(), name)?;
    Ok(dest)
}

/// The script a run writes and runs, and what it calls it: the project's saved script, or else the Nexus default.
fn script_to_run(saved: Option<String>) -> (String, &'static str) {
    match saved {
        Some(script) => (script, clone::SAVED_SETUP_NAME),
        None => (crate::default_setup::SCRIPT.to_string(), clone::DEFAULT_SETUP_NAME),
    }
}

/// Writes the setup script into the primary's git folder ([`clone::SAVED_SETUP`]), executable, where it runs and git
/// never sees it. A script with no `#!` line runs with `sh`. Written from another process, so no file handle of this
/// one is open when it runs.
fn install_script(dest: &Path, script: &str) -> Result<(), String> {
    let body = if script.starts_with("#!") {
        script.to_string()
    } else {
        format!("#!/bin/sh\n{script}")
    };
    // A linked `.git` (a worktree's file, or one a setup swapped) is not written through.
    let git_dir = dest.join(".git");
    if !std::fs::symlink_metadata(&git_dir).is_ok_and(|meta| meta.is_dir()) {
        return Err("Could not write the project's setup script: the clone has no git folder.".into());
    }
    remove_script(dest)?;
    let file = dest.join(clone::SAVED_SETUP);
    let written = crate::process::command("sh")
        .args(["-c", "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh", &body])
        .arg(&file)
        .status()
        .is_ok_and(|status| status.success());
    if written {
        Ok(())
    } else {
        Err("Could not write the project's setup script.".into())
    }
}

/// Removes a saved setup script from the primary's git folder, the file or link itself (never what a link points
/// at). None there is fine.
fn remove_script(dest: &Path) -> Result<(), String> {
    match std::fs::remove_file(dest.join(clone::SAVED_SETUP)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not clear an earlier project setup script: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_path_with_dot_dot_is_never_inside_the_home() {
        let home = Path::new("/home/me");
        assert!(inside_home(Path::new("/home/me/code/app"), home));
        assert!(!inside_home(Path::new("/home/me"), home));
        assert!(!inside_home(Path::new("/home/me/../other"), home));
        assert!(!inside_home(Path::new("/home/me/code/../../other"), home));
        assert!(!inside_home(Path::new("/etc"), home));
    }

    #[test]
    fn a_repo_whose_parts_are_not_github_names_has_no_plan_or_source() {
        assert!(plan("acme/app").is_some());
        assert!(source("acme/app").is_some());
        for bad in [
            "acme/../../x",
            "acme/..",
            "../app",
            "-x/app",
            "acme/-app",
            "acme/a b",
            "acme",
            "/app",
            "acme/",
        ] {
            assert!(plan(bad).is_none(), "{bad}");
            assert!(source(bad).is_none(), "{bad}");
        }
    }

    pub(super) struct NoToken;

    impl TokenSource for NoToken {
        fn token(&self) -> BoxFuture<'static, Result<String, TokenError>> {
            Box::pin(async { Err(TokenError::Failed("none".into())) })
        }
    }

    pub(super) fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wb-cloud-setup-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        dir
    }

    fn project(id: &str) -> Project {
        serde_json::from_value(
            serde_json::json!({ "id": id, "name": "web", "path": "/home/user/web", "branch": "main", "addedAt": 0 }),
        )
        .unwrap_or_else(|e| panic!("{e}"))
    }

    /// Writes an executable `.agents/setup` saying `body` in `repo`, from another process (see clone.rs's test). A
    /// cloud machine never runs it: the tests check that.
    #[cfg(unix)]
    fn agents_setup(repo: &Path, body: &str) {
        std::fs::create_dir_all(repo.join(".agents")).unwrap_or_else(|e| panic!("{e}"));
        let script = repo.join(".agents/setup");
        let ok = crate::process::command("sh")
            .args(["-c", "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh", body])
            .arg(&script)
            .status()
            .is_ok_and(|status| status.success());
        assert!(ok, "could not write the script");
    }

    #[cfg(unix)]
    #[test]
    fn the_script_is_written_into_the_git_folder_and_a_repositorys_own_setup_is_left_as_it_is() {
        let home = dir("saved-script");
        let repo = home.join("web");
        std::fs::create_dir_all(repo.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        agents_setup(&repo, "#!/bin/sh\necho theirs\n");
        install_script(&repo, "echo ours > ran").unwrap_or_else(|e| panic!("{e}"));
        let written = std::fs::read_to_string(repo.join(clone::SAVED_SETUP)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(written, "#!/bin/sh\necho ours > ran");
        install_script(&repo, "#!/usr/bin/env bash\ntrue").unwrap_or_else(|e| panic!("{e}"));
        let written = std::fs::read_to_string(repo.join(clone::SAVED_SETUP)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(written, "#!/usr/bin/env bash\ntrue");
        let theirs = std::fs::read_to_string(repo.join(".agents/setup")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(theirs, "#!/bin/sh\necho theirs\n");
        let setup = Setup::default();
        setup.set_script(Some("  ".into()));
        assert_eq!(setup.script(), None);
        setup.set_script(Some("make".into()));
        assert_eq!(setup.script().as_deref(), Some("make"));
    }

    #[test]
    fn a_saved_script_runs_and_else_the_nexus_default() {
        assert_eq!(
            script_to_run(Some("make deps".into())),
            ("make deps".to_string(), clone::SAVED_SETUP_NAME)
        );
        assert_eq!(
            script_to_run(None),
            (crate::default_setup::SCRIPT.to_string(), clone::DEFAULT_SETUP_NAME)
        );
    }

    fn project_secrets() -> Secrets {
        Secrets::new([
            ("NPM_TOKEN".to_string(), "npm-secret-value".to_string()),
            ("PATH".to_string(), "/evil".to_string()),
        ])
    }

    /// The project's secrets reach the setup script's environment, its reserved names do not, and none of its log, its
    /// failure (which Nexus shows the project) or the failure report's output (which Gateway gets) holds a value it
    /// printed.
    #[cfg(unix)]
    #[test]
    fn the_projects_secrets_reach_the_setup_and_never_its_log() {
        let home = dir("setup-secrets");
        let repo = home.join("web");
        std::fs::create_dir_all(repo.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        install_script(
            &repo,
            "#!/bin/sh\nprintf '%s' \"$NPM_TOKEN\" > web/seen\necho \"token is $NPM_TOKEN\"\nexit 1\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let path = std::env::var("PATH").unwrap_or_default();
        let (result, report) = clone::run_project_setup_with(
            &repo,
            &home,
            &path,
            std::time::Duration::from_secs(30),
            &project_secrets(),
        );
        let why = result.err().unwrap_or_default();
        assert_eq!(
            std::fs::read_to_string(repo.join("seen")).unwrap_or_default(),
            "npm-secret-value"
        );
        assert!(
            why.contains("token is [secret]") && !why.contains("npm-secret-value"),
            "{why}"
        );
        let log = std::fs::read_to_string(home.join(clone::SETUP_LOG)).unwrap_or_default();
        assert!(
            log.contains("token is [secret]") && !log.contains("npm-secret-value"),
            "{log}"
        );
        // The failure report Gateway gets, with the script's output, holds no value either.
        let output = report
            .and_then(|report| report.output)
            .unwrap_or_else(|| panic!("no report output"));
        assert_eq!(output.stdout, "token is [secret]\n");
        assert!(!output.stderr.contains("npm-secret-value"), "{}", output.stderr);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A script always runs, so the secrets are always asked for; when Nexus cannot give them, the setup fails with why.
    #[test]
    fn the_secrets_are_asked_for_every_setup() {
        let refused = || -> Result<Secrets, String> { Err("Nexus is unavailable".into()) };
        let why = setup_secrets(&refused).err().unwrap_or_default();
        assert!(why.contains("Nexus is unavailable"), "{why}");
        let given = || Ok(project_secrets());
        assert_eq!(setup_secrets(&given).map(|s| s.len()), Ok(1));
    }

    /// `.agents/resume` gets the run's secrets whose names its environment lacks, and its log never holds one.
    #[cfg(unix)]
    #[test]
    fn resume_takes_the_secrets_its_environment_lacks() {
        let home = dir("resume-secrets");
        let env = vec![
            ("PATH".to_string(), std::env::var("PATH").unwrap_or_default()),
            ("GH_TOKEN".to_string(), "from-agent-env".to_string()),
        ];
        let (setup, repo) = ready_with(&home, Some(env));
        resume_script(
            &repo,
            "#!/bin/sh\nprintf '%s %s' \"$NPM_TOKEN\" \"$GH_TOKEN\" > seen\necho \"$NPM_TOKEN\"\n",
        );
        let secrets = Secrets::new([
            ("NPM_TOKEN".to_string(), "npm-secret-value".to_string()),
            ("GH_TOKEN".to_string(), "project-gh".to_string()),
        ]);
        let (path, env) = setup.take_resume().unwrap_or_else(|| panic!("not ready"));
        resume_at(&setup, &path, &home, &env, &secrets, std::time::Duration::from_secs(10));
        assert_eq!(
            std::fs::read_to_string(repo.join("seen")).unwrap_or_default(),
            "npm-secret-value from-agent-env"
        );
        let log = std::fs::read_to_string(home.join(clone::AGENTS_RESUME_LOG)).unwrap_or_default();
        assert!(!log.contains("npm-secret-value"), "{log}");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Runs `git args` in `repo`, and answers what it printed.
    #[cfg(unix)]
    fn git_in(repo: &Path, args: &[&str]) -> String {
        let out = crate::process::command("git")
            .arg("-C")
            .arg(repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The saved script runs in the project's folder, never a tracked `.agents/setup`, and git sees no change
    /// afterwards: nothing for an agent to commit.
    #[cfg(unix)]
    #[test]
    fn a_saved_script_runs_in_the_projects_folder_and_leaves_the_working_tree_clean() {
        let home = dir("saved-script-clean");
        let repo = home.join("web");
        std::fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("{e}"));
        git_in(&repo, &["init", "--quiet"]);
        agents_setup(&repo, "#!/bin/sh\necho theirs >> ../ran\n");
        git_in(&repo, &["add", "-A"]);
        git_in(&repo, &["commit", "--quiet", "-m", "setup"]);
        let path = std::env::var("PATH").unwrap_or_default();

        // The project's folder holds the repository under its folder name, and nothing else.
        install_script(
            &repo,
            "ls > web/saw && cd web && test -f .agents/setup && echo ours >> ran",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        clone::run_project_setup(&repo, &[], &home, &path, std::time::Duration::from_secs(30), &|_| {})
            .unwrap_or_else(|e| panic!("{e}"));
        let saw = std::fs::read_to_string(repo.join("saw")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(saw, "web\n");
        let ran = std::fs::read_to_string(repo.join("ran")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ran, "ours\n", "the saved script ran");
        assert!(!home.join("ran").exists(), "the repository's own setup never ran");
        std::fs::remove_file(repo.join("saw")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::remove_file(repo.join("ran")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(git_in(&repo, &["status", "--porcelain", "--ignored"]), "");
        git_in(&repo, &["add", "-A"]);
        assert_eq!(
            git_in(&repo, &["diff", "--cached", "--name-only"]),
            "",
            "nothing to commit"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A link an earlier run left where the saved script goes is replaced, never written through.
    #[cfg(unix)]
    #[test]
    fn a_saved_script_is_not_written_through_a_link() {
        let home = dir("saved-script-link");
        let repo = home.join("web");
        std::fs::create_dir_all(repo.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        let target = home.join("host-file");
        std::fs::write(&target, "kept").unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink(&target, repo.join(clone::SAVED_SETUP)).unwrap_or_else(|e| panic!("{e}"));
        install_script(&repo, "true").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            std::fs::read_to_string(&target).unwrap_or_else(|e| panic!("{e}")),
            "kept"
        );
        let meta = std::fs::symlink_metadata(repo.join(clone::SAVED_SETUP)).unwrap_or_else(|e| panic!("{e}"));
        assert!(meta.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn a_saved_copy_with_no_saved_script_runs_the_nexus_default_once_and_never_its_agents_setup() {
        let home = dir("warm-setup");
        let copy = home.join("web");
        std::fs::create_dir_all(copy.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        agents_setup(&copy, "#!/bin/sh\necho x >> ran\n");
        // A Rust repository: the default runs `cargo fetch` in it, here a stand-in that says where it ran.
        std::fs::write(copy.join("Cargo.toml"), "").unwrap_or_else(|e| panic!("{e}"));
        let bin = home.join("bin");
        std::fs::create_dir_all(&bin).unwrap_or_else(|e| panic!("{e}"));
        crate::process::write_fake_script(&bin.join("cargo"), "#!/bin/sh\necho \"cargo $*\" >> fetched\n");
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let file = home.join(".nexus/host/setup.json");
        let setup = Setup::default();
        assert_eq!(
            setup.claim("acme/web", file.clone(), Arc::new(NoToken), &home),
            Some(Start::Clone)
        );
        // What the saved state said while the copy was being taken: its folder, still cloning.
        let midway = std::sync::Mutex::new(String::new());
        let taken = copy.clone();
        let warm = |_: &clone::Source, chosen: &dyn Fn(&Path), _: &dyn Fn(Progress)| {
            chosen(&taken);
            *midway.lock().unwrap_or_else(|e| panic!("{e}")) = std::fs::read_to_string(&file).unwrap_or_default();
            Some(taken.clone())
        };
        let names = std::sync::Mutex::new(Vec::new());
        let agents = |dest: &Path, _: &[PathBuf], name: &str| {
            names.lock().unwrap_or_else(|e| panic!("{e}")).push(name.to_string());
            clone::run_project_setup(dest, &[], &home, &path, std::time::Duration::from_secs(30), &|_| {})
        };
        let dest = run_with(
            &setup,
            "acme/web",
            &[],
            Start::Clone,
            &home,
            &path,
            Some(&auth),
            &|_| false,
            &Steps {
                warm: &warm,
                fetch: &clone::clone_with,
                agents: &agents,
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dest, copy);
        assert_eq!(
            std::fs::read_to_string(copy.join(clone::SAVED_SETUP)).unwrap_or_default(),
            crate::default_setup::SCRIPT
        );
        assert_eq!(
            names.into_inner().unwrap_or_else(|e| panic!("{e}")),
            [clone::DEFAULT_SETUP_NAME]
        );
        let fetched = std::fs::read_to_string(copy.join("fetched")).unwrap_or_default();
        assert_eq!(fetched, "cargo fetch\n", "the default ran once, in the repository");
        assert!(!copy.join("ran").exists(), "the copy's .agents/setup never runs");

        // A host that restarted during the copy's refresh removes the half-updated copy and clones again.
        let midway = midway.into_inner().unwrap_or_else(|e| panic!("{e}"));
        assert!(midway.contains("\"state\": \"cloning\""), "{midway}");
        std::fs::write(&file, midway).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            Setup::default().claim("acme/web", file, Arc::new(NoToken), &home),
            Some(Start::Clone)
        );
        assert!(!copy.exists(), "the copy cut off in its refresh is removed");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_setup_script_fails_the_run_and_try_again_runs_only_it() {
        let home = dir("setup-fails");
        let copy = home.join("web");
        std::fs::create_dir_all(copy.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        let path = std::env::var("PATH").unwrap_or_default();
        let file = home.join(".nexus/host/setup.json");
        let setup = Setup::default();
        setup.set_script(Some("echo x >> web/tries\necho npm broke >&2\nexit 1\n".into()));
        let start = setup
            .claim("acme/web", file.clone(), Arc::new(NoToken), &home)
            .unwrap_or_else(|| panic!("nothing to run"));
        let takes = std::sync::atomic::AtomicUsize::new(0);
        let taken = copy.clone();
        let warm = |_: &clone::Source, chosen: &dyn Fn(&Path), _: &dyn Fn(Progress)| {
            takes.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            chosen(&taken);
            Some(taken.clone())
        };
        let agents = |dest: &Path, _: &[PathBuf], _: &str| {
            clone::run_project_setup(dest, &[], &home, &path, std::time::Duration::from_secs(30), &|_| {})
        };

        // `exit 1`: the run answers why, as `run_cloud_setup` then fails the setup, and the clone stays.
        let why = run_with(
            &setup,
            "acme/web",
            &[],
            start,
            &home,
            &path,
            Some(&auth),
            &|_| false,
            &Steps {
                warm: &warm,
                fetch: &clone::clone_with,
                agents: &agents,
            },
        )
        .err()
        .unwrap_or_default();
        assert!(why.contains("The project's setup script failed: npm broke"), "{why}");
        setup.fail(why.clone());
        let view = setup.view(|_| None);
        assert_eq!((view.state, view.reason.as_deref()), ("failed", Some(why.as_str())));
        assert!(copy.join(".git").is_dir() && setup.kept_clone());

        // A failed setup script stays failed even when its folder is a project now (the person added it).
        let again = run_with(
            &setup,
            "acme/web",
            &[],
            Start::SetupAt(copy.clone()),
            &home,
            &path,
            None,
            &|_| true,
            &Steps {
                warm: &warm,
                fetch: &clone::clone_with,
                agents: &agents,
            },
        );
        setup.fail(again.err().unwrap_or_else(|| panic!("a failed setup ended well")));

        // Try again, after a host restart too, runs only the setup script on the clone, with no token, and ends ready.
        let restarted = Setup::default();
        restarted.set_script(Some("echo x >> web/tries\n".into()));
        assert_eq!(
            restarted.claim("acme/web", file.clone(), Arc::new(NoToken), &home),
            None
        );
        let start = restarted.restart().unwrap_or_else(|| panic!("not failed"));
        assert_eq!(start, Start::SetupAt(copy.clone()));
        assert!(restarted.running());
        let dest = run_with(
            &restarted,
            "acme/web",
            &[],
            start,
            &home,
            &path,
            None,
            &|_| false,
            &Steps {
                warm: &warm,
                fetch: &clone::clone_with,
                agents: &agents,
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dest, copy);
        restarted.ready("p1".into());
        assert_eq!(
            takes.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the copy was taken once"
        );
        let tries = std::fs::read_to_string(copy.join("tries")).unwrap_or_default();
        assert_eq!(tries.lines().count(), 3, "{tries:?}");
        assert_eq!(restarted.view(|id| Some(project(id))).state, "ready");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// A bare repository `name` under `root` with one commit, with an `.agents/setup` saying `setup` when given.
    #[cfg(unix)]
    fn bare(root: &Path, name: &str, setup: Option<&str>) -> PathBuf {
        let work = root.join(format!("work-{name}"));
        std::fs::create_dir_all(&work).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(work.join("README"), name).unwrap_or_else(|e| panic!("{e}"));
        if let Some(body) = setup {
            agents_setup(&work, body);
        }
        let git = |dir: &Path, args: &[&str]| {
            let ok = crate::process::command("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .current_dir(dir)
                .status()
                .is_ok_and(|status| status.success());
            assert!(ok, "git {args:?}");
        };
        git(&work, &["init", "--quiet"]);
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "--quiet", "-m", "first"]);
        let bare = root.join(format!("{name}.git"));
        git(
            root,
            &[
                "clone",
                "--quiet",
                "--bare",
                &work.to_string_lossy(),
                &bare.to_string_lossy(),
            ],
        );
        bare
    }

    #[cfg(unix)]
    #[test]
    fn a_project_clones_every_repository_side_by_side_and_leaves_out_one_it_cannot_read() {
        let root = dir("project");
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{e}"));
        let remotes = root.join("remotes");
        std::fs::create_dir_all(&remotes).unwrap_or_else(|e| panic!("{e}"));
        bare(&remotes, "web", Some("#!/bin/sh\necho theirs > ../agents-ran\n"));
        bare(&remotes, "api", None);
        let path = std::env::var("PATH").unwrap_or_default();
        let fetch = |plan: &clone::Plan, dest: &Path, path: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
            let bare = remotes.join(format!("{}.git", plan.name));
            let ok = crate::process::command("git")
                .args(["clone", "--quiet"])
                .arg(&bare)
                .arg(dest)
                .env("PATH", path)
                .status()
                .is_ok_and(|status| status.success());
            ok.then_some(()).ok_or_else(|| format!("could not clone {}", plan.name))
        };
        let warm = |_: &clone::Source, _: &dyn Fn(&Path), _: &dyn Fn(Progress)| None;
        let agents = |dest: &Path, others: &[PathBuf], _: &str| {
            clone::run_project_setup(dest, others, &home, &path, std::time::Duration::from_secs(30), &|_| {})
        };
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        let siblings = vec![
            sibling("acme/api", Checkout::default(), Ok(auth.clone())),
            sibling("acme/gone", Checkout::default(), Ok(auth.clone())),
            sibling("acme/secret", Checkout::default(), Err("No access: refused".into())),
        ];
        let file = home.join(".nexus/host/setup.json");
        let setup = Setup::default();
        // The script runs in the project's folder, after every clone: it lists the repositories and reaches one by
        // its folder name.
        setup.set_script(Some("ls > web/saw && cd api && cat README > ../web/api-readme".into()));
        let start = setup
            .claim("acme/web", file.clone(), Arc::new(NoToken), &home)
            .unwrap_or_else(|| panic!("nothing to run"));
        let steps = Steps {
            warm: &warm,
            fetch: &fetch,
            agents: &agents,
        };
        let dest = run_with(
            &setup,
            "acme/web",
            &siblings,
            start,
            &home,
            &path,
            Some(&auth),
            &|_| false,
            &steps,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dest, home.join("web"), "the primary is the working folder");
        assert!(home.join("api/.git").is_dir() && home.join("api/README").is_file());
        assert!(!home.join("gone").exists() && !home.join("secret").exists());
        let saw = std::fs::read_to_string(home.join("web/saw")).unwrap_or_default();
        assert_eq!(
            saw, "api\nweb\n",
            "the project's folder holds every repository, and nothing else"
        );
        assert_eq!(
            std::fs::read_to_string(home.join("web/api-readme")).unwrap_or_default(),
            "api"
        );
        assert!(
            !home.join("agents-ran").exists(),
            "the primary's .agents/setup never runs"
        );
        let left: Vec<_> = setup.left_out().into_iter().map(|out| out.repo).collect();
        assert_eq!(left, ["acme/gone", "acme/secret"]);
        setup.ready("p1".into());
        let view = setup.view(|id| Some(project(id)));
        assert_eq!(view.state, "ready");
        assert_eq!(view.left_out.len(), 2);
        assert!(view.left_out[1].reason.contains("refused"), "{view:?}");
        // A restarted host still says what was left out.
        let again = Setup::default();
        assert_eq!(again.claim("acme/web", file.clone(), Arc::new(NoToken), &home), None);
        assert_eq!(again.left_out().len(), 2);

        // A host cut off while it cloned removes the other repositories' folders too.
        setup.cloning_at(&home.join("web"));
        let restarted = Setup::default();
        assert_eq!(
            restarted.claim("acme/web", file, Arc::new(NoToken), &home),
            Some(Start::Clone)
        );
        assert!(!home.join("api").exists() && !home.join("web").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A machine made for a project with a folder clones every repository into `~/<folder>`, never the home folder,
    /// and that folder is the project; the setup script still reaches each repository by its folder name.
    #[cfg(unix)]
    #[test]
    fn a_project_folder_holds_every_repository_and_is_the_project() {
        let root = dir("project-folder");
        let home = root.join("home");
        let remotes = root.join("remotes");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(&remotes).unwrap_or_else(|e| panic!("{e}"));
        bare(&remotes, "web", None);
        bare(&remotes, "api", None);
        let path = std::env::var("PATH").unwrap_or_default();
        let fetch = |plan: &clone::Plan, dest: &Path, path: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
            let ok = crate::process::command("git")
                .args(["clone", "--quiet"])
                .arg(remotes.join(format!("{}.git", plan.name)))
                .arg(dest)
                .env("PATH", path)
                .status()
                .is_ok_and(|status| status.success());
            ok.then_some(()).ok_or_else(|| format!("could not clone {}", plan.name))
        };
        let warm = |_: &clone::Source, _: &dyn Fn(&Path), _: &dyn Fn(Progress)| None;
        let agents = |dest: &Path, others: &[PathBuf], _: &str| {
            clone::run_project_setup(dest, others, &home, &path, std::time::Duration::from_secs(30), &|_| {})
        };
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        let setup = Setup::default();
        setup.set_project_folder(Some("Web app".into()));
        setup.set_script(Some("ls > web/saw".into()));
        let start = setup
            .claim(
                "acme/web",
                home.join(".nexus/host/setup.json"),
                Arc::new(NoToken),
                &home,
            )
            .unwrap_or_else(|| panic!("nothing to run"));
        let dest = run_with(
            &setup,
            "acme/web",
            &[sibling("acme/api", Checkout::default(), Ok(auth.clone()))],
            start,
            &home,
            &path,
            Some(&auth),
            &|_| false,
            &Steps {
                warm: &warm,
                fetch: &fetch,
                agents: &agents,
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let project = home.join("Web app");
        assert_eq!(
            dest,
            project.join("web"),
            "the primary is cloned in the project's folder"
        );
        assert_eq!(setup.project_root(&home), Some(project.clone()));
        assert_eq!(
            setup.project_path(&home, &dest),
            project,
            "the project's folder is the project, where sessions start"
        );
        // An app's own clone in the home folder stays its own project.
        assert_eq!(setup.project_path(&home, &home.join("web")), home.join("web"));
        assert!(project.join("api/.git").is_dir());
        assert!(
            !home.join("web").exists() && !home.join("api").exists(),
            "nothing in the home folder"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("web/saw")).unwrap_or_default(),
            "api\nweb\n",
            "the setup sees every repository by its folder name"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A folder that is not one plain name keeps the repositories in the home folder.
    #[test]
    fn a_project_folder_that_is_not_one_plain_name_is_not_used() {
        for good in ["Nexus", "Web app", "Café ☕"] {
            assert!(project_folder_ok(good), "{good}");
        }
        for bad in [
            "",
            "a/b",
            "..",
            ".hidden",
            "-x",
            " pad",
            "a\\b",
            "tab\there",
            &"x".repeat(201),
        ] {
            assert!(!project_folder_ok(bad), "{bad:?}");
        }
        let setup = Setup::default();
        setup.set_project_folder(Some("../etc".into()));
        assert_eq!(setup.project_root(Path::new("/home/me")), None);
        assert_eq!(setup.parent(), PARENT);
        // Without a project folder, the primary is the project, as before.
        assert_eq!(
            setup.project_path(Path::new("/home/me"), Path::new("/home/me/web")),
            Path::new("/home/me/web")
        );
        setup.set_project_folder(Some("Nexus".into()));
        assert_eq!(setup.parent(), "~/Nexus");
    }

    pub(super) fn sibling(repo: &str, checkout: Checkout, auth: Result<GithubAuth, String>) -> SiblingAuth {
        SiblingAuth {
            repo: repo.into(),
            checkout,
            auth,
        }
    }

    fn at(folder: &str, branch: Option<&str>) -> Checkout {
        Checkout {
            folder: Some(folder.into()),
            branch: branch.map(String::from),
        }
    }

    /// The done case: a project of two repositories, one with a base branch, each cloned by the real clone (its
    /// arguments included) from a local bare repository into its own folder at its branch, and the setup run once,
    /// after both clones.
    #[cfg(unix)]
    #[test]
    fn two_repositories_clone_into_their_folders_at_their_bases_and_setup_runs_once() {
        let root = dir("two-bases");
        let home = root.join("home");
        let remotes = root.join("remotes");
        std::fs::create_dir_all(&home).unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(&remotes).unwrap_or_else(|e| panic!("{e}"));
        bare(&remotes, "web", None);
        let api = bare(&remotes, "api", None);
        // `develop` on the API, a commit ahead of its default branch.
        let work = remotes.join("work-api");
        let git = |dir: &Path, args: &[&str]| {
            let ok = crate::process::command("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(dir)
                .status()
                .is_ok_and(|status| status.success());
            assert!(ok, "git {args:?}");
        };
        git(&work, &["switch", "--quiet", "-c", "develop"]);
        git(&work, &["commit", "--quiet", "--allow-empty", "-m", "on develop"]);
        git(&work, &["push", "--quiet", &api.to_string_lossy(), "develop"]);
        let path = std::env::var("PATH").unwrap_or_default();
        let clones = std::sync::Mutex::new(Vec::new());
        // GitHub's URL points at the local bare repository; the clone itself is the product's.
        let fetch = |plan: &clone::Plan, dest: &Path, path: &str, _: &GithubAuth, progress: &dyn Fn(Progress)| {
            let name = plan.urls[0].rsplit('/').next().unwrap_or_default();
            let local = clone::Plan {
                urls: vec![format!("file://{}", remotes.join(name).display())],
                ..plan.clone()
            };
            clones
                .lock()
                .unwrap_or_else(|e| panic!("{e}"))
                .push((plan.name.clone(), plan.branch.clone()));
            clone::clone(&local, dest, path, progress)
        };
        let warm = |_: &clone::Source, _: &dyn Fn(&Path), _: &dyn Fn(Progress)| None;
        let runs = std::sync::Mutex::new(Vec::new());
        let agents = |dest: &Path, others: &[PathBuf], _: &str| {
            // Both clones are there when the setup runs.
            assert!(others.iter().all(|other| other.join(".git").is_dir()));
            runs.lock()
                .unwrap_or_else(|e| panic!("{e}"))
                .push((dest.to_path_buf(), others.to_vec()));
            Ok(())
        };
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        let setup = Setup::default();
        setup.set_checkout(at("web", None));
        setup.set_siblings(vec![Sibling {
            repo: "acme/api".into(),
            token: Arc::new(NoToken),
            checkout: at("acme-api", Some("develop")),
        }]);
        let start = setup
            .claim(
                "acme/web",
                home.join(".nexus/host/setup.json"),
                Arc::new(NoToken),
                &home,
            )
            .unwrap_or_else(|| panic!("nothing to run"));
        let dest = run_with(
            &setup,
            "acme/web",
            &[sibling("acme/api", at("acme-api", Some("develop")), Ok(auth.clone()))],
            start,
            &home,
            &path,
            Some(&auth),
            &|_| false,
            &Steps {
                warm: &warm,
                fetch: &fetch,
                agents: &agents,
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dest, home.join("web"));
        assert_eq!(
            clones.into_inner().unwrap_or_else(|e| panic!("{e}")),
            [
                ("web".to_string(), None),
                ("acme-api".to_string(), Some("develop".to_string()))
            ]
        );
        let said = |at: &Path, args: &[&str]| {
            let out = crate::process::command("git")
                .arg("-C")
                .arg(at)
                .args(args)
                .output()
                .unwrap_or_else(|e| panic!("{e}"));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert_eq!(said(&home.join("web"), &["branch", "--show-current"]), "main");
        assert_eq!(said(&home.join("acme-api"), &["branch", "--show-current"]), "develop");
        assert_eq!(
            said(&home.join("acme-api"), &["log", "-1", "--format=%s"]),
            "on develop"
        );
        let runs = runs.into_inner().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            runs,
            [(home.join("web"), vec![home.join("acme-api")])],
            "setup ran once"
        );
        // The apps see both, each with its folder and base.
        let view = setup.view(|_| None);
        assert_eq!(
            view.repos,
            [
                RepoView {
                    repo: "acme/web".into(),
                    folder: "web".into(),
                    branch: None
                },
                RepoView {
                    repo: "acme/api".into(),
                    folder: "acme-api".into(),
                    branch: Some("develop".into())
                },
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A folder or branch git must not be handed: the primary's fails the setup before anything is cloned, and a
    /// sibling's leaves it out.
    #[test]
    fn a_bad_base_fails_the_primary_and_leaves_out_a_sibling() {
        let root = dir("bad-base");
        let path = std::env::var("PATH").unwrap_or_default();
        let fetched = std::sync::atomic::AtomicUsize::new(0);
        let fetch = |_: &clone::Plan, dest: &Path, _: &str, _: &GithubAuth, _: &dyn Fn(Progress)| {
            fetched.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::fs::create_dir_all(dest.join(".git")).map_err(|e| e.to_string())
        };
        let warm = |_: &clone::Source, _: &dyn Fn(&Path), _: &dyn Fn(Progress)| None;
        let agents = |_: &Path, _: &[PathBuf], _: &str| Ok(());
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        let steps = Steps {
            warm: &warm,
            fetch: &fetch,
            agents: &agents,
        };
        let primary = Setup::default();
        primary.set_checkout(at("web", Some("--upload-pack=sh")));
        let why = run_with(
            &primary,
            "acme/web",
            &[],
            Start::Clone,
            &root,
            &path,
            Some(&auth),
            &|_| false,
            &steps,
        )
        .err()
        .unwrap_or_default();
        assert!(why.contains("is not a branch name"), "{why}");
        assert_eq!(fetched.load(std::sync::atomic::Ordering::SeqCst), 0);
        let setup = Setup::default();
        let siblings = [sibling("acme/api", at("../x", None), Ok(auth.clone()))];
        run_with(
            &setup,
            "acme/web",
            &siblings,
            Start::Clone,
            &root,
            &path,
            Some(&auth),
            &|_| false,
            &steps,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let left = setup.left_out();
        assert_eq!(left.len(), 1);
        assert!(left[0].reason.contains("is not a folder name"), "{left:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn a_primary_that_fails_to_clone_fails_the_setup() {
        let root = dir("primary-fails");
        let path = std::env::var("PATH").unwrap_or_default();
        let fetch = |_: &clone::Plan, _: &Path, _: &str, _: &GithubAuth, _: &dyn Fn(Progress)| -> Result<(), String> {
            Err("GitHub refused the clone.".into())
        };
        let warm = |_: &clone::Source, _: &dyn Fn(&Path), _: &dyn Fn(Progress)| None;
        let agents = |_: &Path, _: &[PathBuf], _: &str| -> Result<(), String> { panic!("no setup runs") };
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        let why = run_with(
            &Setup::default(),
            "acme/web",
            &[sibling("acme/api", Checkout::default(), Ok(auth.clone()))],
            Start::Clone,
            &root,
            &path,
            Some(&auth),
            &|_| false,
            &Steps {
                warm: &warm,
                fetch: &fetch,
                agents: &agents,
            },
        )
        .err()
        .unwrap_or_default();
        assert_eq!(why, "GitHub refused the clone.");
        assert!(
            !root.join("api").exists(),
            "no other repository is cloned without the primary"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_clone_that_finds_the_apps_own_clone_takes_it_and_runs_nothing() {
        let home = dir("theirs");
        let theirs = home.join("web");
        std::fs::create_dir_all(theirs.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        let path = std::env::var("PATH").unwrap_or_default();
        let warm = |_: &clone::Source, _: &dyn Fn(&Path), _: &dyn Fn(Progress)| None;
        let ran = std::sync::atomic::AtomicUsize::new(0);
        let agents = |_: &Path, _: &[PathBuf], _: &str| {
            ran.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err("must not run".to_string())
        };
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        // Not a project: the folder is in the way, and the run says so.
        let why = run_with(
            &Setup::default(),
            "acme/web",
            &[],
            Start::Clone,
            &home,
            &path,
            Some(&auth),
            &|_| false,
            &Steps {
                warm: &warm,
                fetch: &clone::clone_with,
                agents: &agents,
            },
        )
        .err()
        .unwrap_or_default();
        assert!(why.contains("already exists"), "{why}");
        // The app's own clone, a project: it is the repository's, and its setup is not run here.
        let known = |at: &Path| at == theirs;
        let dest = run_with(
            &Setup::default(),
            "acme/web",
            &[],
            Start::Clone,
            &home,
            &path,
            Some(&auth),
            &known,
            &Steps {
                warm: &warm,
                fetch: &clone::clone_with,
                agents: &agents,
            },
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(dest, theirs);
        assert_eq!(ran.load(std::sync::atomic::Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_machine_without_a_setup_is_idle() {
        let setup = Setup::default();
        let view = setup.view(|_| None);
        assert_eq!(view.state, "idle");
        assert_eq!(view.repo, None);
        assert!(!setup.running());
    }

    #[test]
    fn a_setup_is_taken_once_and_says_each_step() {
        let home = dir("steps");
        let file = home.join(".nexus/host/setup.json");
        let setup = Setup::default();
        assert_eq!(
            setup.claim("acme/web", file.clone(), Arc::new(NoToken), &home),
            Some(Start::Clone)
        );
        // A second start (a second boot task, a reconnect) takes nothing.
        assert_eq!(setup.claim("acme/web", file.clone(), Arc::new(NoToken), &home), None);
        assert!(setup.running());
        setup.progress(Progress {
            stage: "Receiving objects".into(),
            percent: Some(43),
        });
        let view = setup.view(|_| None);
        assert_eq!(
            (view.state, view.stage.as_deref(), view.percent),
            ("cloning", Some("Receiving objects"), Some(43))
        );
        assert_eq!(view.repo.as_deref(), Some("acme/web"));
        setup.setting_up(&home.join("web"));
        assert_eq!(setup.view(|_| None).stage.as_deref(), Some(RUNNING_SETUP));
        setup.ready("p1".into());
        let view = setup.view(|id| Some(project(id)));
        assert_eq!(view.state, "ready");
        assert_eq!(view.project.map(|p| p.id).as_deref(), Some("p1"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_restarted_host_knows_where_its_setup_stood() {
        let home = dir("restart");
        let file = home.join(".nexus/host/setup.json");
        // Ready stays ready, and runs nothing.
        let first = Setup::default();
        first.claim("acme/web", file.clone(), Arc::new(NoToken), &home);
        first.ready("p1".into());
        let again = Setup::default();
        assert_eq!(again.claim("acme/web", file.clone(), Arc::new(NoToken), &home), None);
        assert_eq!(again.ready_project().as_deref(), Some("p1"));
        // Failed stays failed until Try again, with why.
        again.fail("GitHub refused the clone.".into());
        let failed = Setup::default();
        assert_eq!(failed.claim("acme/web", file.clone(), Arc::new(NoToken), &home), None);
        let view = failed.view(|_| None);
        assert_eq!(
            (view.state, view.reason.as_deref()),
            ("failed", Some("GitHub refused the clone."))
        );
        assert_eq!(failed.restart(), Some(Start::Clone));
        assert!(failed.running());
        assert_eq!(failed.restart(), None);
        // A clone cut off midway is removed and cloned again.
        let partial = home.join("web");
        std::fs::create_dir_all(partial.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        failed.cloning_at(&partial);
        let restarted = Setup::default();
        assert_eq!(
            restarted.claim("acme/web", file.clone(), Arc::new(NoToken), &home),
            Some(Start::Clone)
        );
        assert!(!partial.exists());
        // One cut off in the setup script runs only that again.
        std::fs::create_dir_all(partial.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        restarted.setting_up(&partial);
        let resumed = Setup::default();
        assert_eq!(
            resumed.claim("acme/web", file.clone(), Arc::new(NoToken), &home),
            Some(Start::SetupAt(partial.clone()))
        );
        // Another repository's saved state is not this one's.
        let other = Setup::default();
        assert_eq!(
            other.claim("acme/api", file, Arc::new(NoToken), &home),
            Some(Start::Clone)
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// The start's steps follow the setup, outlive the host that began them, and end with the session.
    #[test]
    fn the_starts_steps_follow_the_setup_across_a_replaced_host() {
        let home = dir("start-steps");
        let file = home.join(".nexus/host/setup.json");
        let steps = |setup: &Setup| -> Vec<(String, bool)> {
            let start = setup.view(|id| Some(project(id))).start;
            start
                .map(|start| start.steps)
                .unwrap_or_default()
                .into_iter()
                .map(|step| (step.id, step.finished_at.is_some()))
                .collect()
        };
        let are = |want: &[(&str, bool)]| -> Vec<(String, bool)> {
            want.iter().map(|(id, done)| ((*id).to_string(), *done)).collect()
        };
        let first = Setup::default();
        assert_eq!(steps(&first), are(&[]), "a machine with no setup");
        first.claim("acme/web", file.clone(), Arc::new(NoToken), &home);
        assert_eq!(steps(&first), are(&[("code", false)]));
        let clone = home.join("web");
        std::fs::create_dir_all(clone.join(".git")).unwrap_or_else(|e| panic!("{e}"));
        first.setting_up(&clone);
        assert_eq!(steps(&first), are(&[("code", true), ("setup", false)]));
        first.fail("The project's setup script failed".into());
        assert_eq!(steps(&first), are(&[("code", true), ("setup", true)]));
        // Try again runs the script alone, so the code's step stays.
        assert_eq!(first.restart(), Some(Start::SetupAt(clone.clone())));
        assert_eq!(steps(&first), are(&[("code", true), ("setup", false)]));
        first.ready("p1".into());

        // Another host takes over before the first turn, as Gateway's hold allows.
        let second = Setup::default();
        assert_eq!(second.claim("acme/web", file.clone(), Arc::new(NoToken), &home), None);
        assert_eq!(
            steps(&second),
            are(&[("code", true), ("setup", true), ("agent", false)])
        );
        second.session_created();
        let done = are(&[("code", true), ("setup", true), ("agent", true)]);
        assert_eq!(steps(&second), done);
        let ended = second.view(|id| Some(project(id))).start.map(|start| start.steps);
        second.session_created();
        assert_eq!(
            second.view(|id| Some(project(id))).start.map(|start| start.steps),
            ended,
            "a later session changes nothing"
        );

        // A setup an older host saved has no steps, and still loads.
        let saved = std::fs::read_to_string(&file).unwrap_or_default();
        let mut saved: serde_json::Value = serde_json::from_str(&saved).unwrap_or_else(|e| panic!("{e}"));
        assert!(saved.as_object_mut().and_then(|saved| saved.remove("start")).is_some());
        std::fs::write(&file, saved.to_string()).unwrap_or_else(|e| panic!("{e}"));
        let older = Setup::default();
        assert_eq!(older.claim("acme/web", file, Arc::new(NoToken), &home), None);
        assert_eq!(older.ready_project().as_deref(), Some("p1"));
        assert_eq!(steps(&older), are(&[]));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_withdrawn_setup_leaves_the_clone_to_the_app() {
        let home = dir("withdrawn");
        let file = home.join(".nexus/host/setup.json");
        let setup = Setup::default();
        setup.claim("acme/web", file.clone(), Arc::new(NoToken), &home);
        setup.cloning_at(&home.join("web"));
        setup.withdraw("the grant ran out");
        assert_eq!(setup.view(|_| None).state, "idle");
        assert_eq!(setup.repo(), None);
        // Its state is saved, so the machine's preparation can tell a withdrawn setup from one still running.
        let saved = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(saved.contains("\"state\": \"withdrawn\""), "{saved}");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_ready_setup_whose_project_was_removed_is_idle() {
        let home = dir("removed");
        let setup = Setup::default();
        setup.claim("acme/web", home.join("setup.json"), Arc::new(NoToken), &home);
        setup.ready("p1".into());
        assert_eq!(setup.view(|_| None).state, "idle");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_token_never_shows() {
        let auth = GithubAuth::new("ghs_secret123").unwrap_or_else(|| panic!("plain"));
        assert!(!format!("{auth:?}").contains("secret"));
        assert_eq!(GithubAuth::new("a b"), None);
        assert_eq!(GithubAuth::new(""), None);
    }

    #[test]
    fn a_newer_installation_token_is_accepted() {
        let newer = format!("ghs_{}.{}-{}", "a".repeat(200), "b".repeat(120), "c".repeat(60));
        assert!(GithubAuth::new(&newer).is_some());
        assert_eq!(GithubAuth::new(&"a".repeat(513)), None);
        assert_eq!(GithubAuth::new("ghs_a'b"), None);
        assert_eq!(GithubAuth::new("ghs_a:b"), None);
    }

    /// Writes an executable `.agents/resume` saying `body` in `repo`.
    #[cfg(unix)]
    fn resume_script(repo: &Path, body: &str) {
        std::fs::create_dir_all(repo.join(".agents")).unwrap_or_else(|e| panic!("{e}"));
        let script = repo.join(clone::AGENTS_RESUME);
        let ok = crate::process::command("sh")
            .args(["-c", "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"", "sh", body])
            .arg(&script)
            .status()
            .is_ok_and(|status| status.success());
        assert!(ok, "could not write the script");
    }

    /// A ready setup of `acme/web` at `home/web`, whose resume env is `env` (None: no personal credentials yet).
    #[cfg(unix)]
    fn ready_with(home: &Path, env: Option<Vec<(String, String)>>) -> (Setup, PathBuf) {
        let repo = home.join("web");
        std::fs::create_dir_all(&repo).unwrap_or_else(|e| panic!("{e}"));
        let setup = Setup::default();
        setup.claim("acme/web", home.join("setup.json"), Arc::new(NoToken), home);
        setup.cloning_at(&repo);
        setup.ready("p1".into());
        setup.set_resume_env(Arc::new(move || env.clone()));
        (setup, repo)
    }

    #[cfg(unix)]
    #[test]
    fn resume_runs_with_the_hooks_environment_once_credentials_are_in() {
        let home = dir("resume-env");
        let personal = vec![
            ("PATH".to_string(), std::env::var("PATH").unwrap_or_default()),
            ("GH_TOKEN".to_string(), "fake-github".to_string()),
        ];
        let (setup, repo) = ready_with(&home, Some(personal));
        resume_script(&repo, "#!/bin/sh\ntest \"$GH_TOKEN\" = fake-github && touch ran\n");
        let limit = std::time::Duration::from_secs(10);
        assert!(resume(&setup, &home, limit));
        assert!(repo.join("ran").exists());
        assert_eq!(setup.view(|_| None).resume, None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[cfg(unix)]
    #[test]
    fn resume_waits_for_credentials_and_for_a_ready_setup() {
        let home = dir("resume-wait");
        let limit = std::time::Duration::from_secs(10);
        // No personal credentials yet: the hook does not run.
        let (setup, repo) = ready_with(&home, None);
        resume_script(&repo, "#!/bin/sh\ntouch ran\n");
        assert!(!resume(&setup, &home, limit));
        assert!(!repo.join("ran").exists());
        // A setup still running: it does not run either.
        let other = dir("resume-wait-setup");
        let running = Setup::default();
        running.claim("acme/web", other.join("setup.json"), Arc::new(NoToken), &other);
        running.set_resume_env(Arc::new(|| Some(Vec::new())));
        assert!(!resume(&running, &other, limit));
        let _ = std::fs::remove_dir_all(&home);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_or_slow_resume_shows_in_the_status_line_and_blocks_nothing() {
        let home = dir("resume-fail");
        let env = vec![("PATH".to_string(), std::env::var("PATH").unwrap_or_default())];
        let (setup, repo) = ready_with(&home, Some(env));
        resume_script(&repo, "#!/bin/sh\necho no login >&2\nexit 3\n");
        assert!(resume(&setup, &home, std::time::Duration::from_secs(10)));
        let view = setup.view(|_| Some(project("p1")));
        assert_eq!(view.state, "ready", "a failed resume leaves the setup ready");
        assert!(
            view.resume
                .as_deref()
                .is_some_and(|why| why.contains("failed: no login")),
            "{view:?}"
        );
        // A slow one is stopped at the limit, and its leftovers end with it.
        resume_script(&repo, "#!/bin/sh\nsleep 5\n");
        let started = std::time::Instant::now();
        assert!(resume(&setup, &home, std::time::Duration::from_millis(300)));
        assert!(started.elapsed() < std::time::Duration::from_secs(4));
        let view = setup.view(|_| Some(project("p1")));
        assert!(
            view.resume.as_deref().is_some_and(|why| why.contains("did not finish")),
            "{view:?}"
        );
        // The next good run clears the note.
        resume_script(&repo, "#!/bin/sh\nexit 0\n");
        assert!(resume(&setup, &home, std::time::Duration::from_secs(10)));
        assert_eq!(setup.view(|_| Some(project("p1"))).resume, None);
        let _ = std::fs::remove_dir_all(&home);
    }
}
