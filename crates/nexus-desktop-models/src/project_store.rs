//! The projects the sidebar lists, in one shape for both sources (`ProjectSummary`). In Local mode they are this
//! computer's folders and plain projects; in Gateway mode they are `GET /v1/projects`'s. The projects mode picks the
//! source (`projects_mode.rs`); the two are never mixed. The model's own part (the snapshot, the refresh, writes and
//! links) is `gateway_projects.rs`; this file holds the rules, with no UI.

use serde_json::Value;

use crate::code_sessions::CodeProject;
use crate::plain_project::PlainProject;

/// Who owns a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Personal,
    Company,
}

/// The person's role in a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Member,
    Admin,
}

/// Whether a project's setup is verified (`GET /v1/projects/{id}/setup`'s `status`): the sidebar's chip and the
/// project page's Setup tab (`project_parts.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupStatus {
    Unknown,
    Verifying,
    Ok,
    Failed,
}

/// One repository of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoRef {
    /// `host/owner/name` in lower case, as `repo_key` makes it from a git remote.
    pub key: String,
    /// `owner/name`, as shown.
    pub full_name: String,
    /// The Gateway's key for it (`github:<id>`), which its routes take. None for a local project's.
    pub repo_key: Option<String>,
    /// The branch a cloud machine clones it at (`baseBranch`). None: the default branch, or a Gateway that does not say.
    pub base_branch: Option<String>,
}

/// One project, whichever source it comes from.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub repos: Vec<RepoRef>,
    pub kind: Kind,
    pub role: Role,
    /// None until the project page reads it (M6).
    pub setup: Option<SetupStatus>,
}

/// The repository a git remote names, as `host/owner/name` in lower case: https and ssh forms, any case, with or
/// without `.git`, give one key.
pub fn repo_key(remote: &str) -> Option<String> {
    let repo = nexus_desktop_services::links::repo_ref(remote)?;
    let path = repo.path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    Some(format!("{}/{}", repo.host, path).to_lowercase())
}

/// The first key among `remotes`, `origin` first as the store lists them.
pub fn remotes_key(remotes: &[String]) -> Option<String> {
    remotes.iter().find_map(|remote| repo_key(remote))
}

/// The Gateway's list (`{"data": [Project]}`). An archived project is left out.
pub fn parse_list(value: &Value) -> Result<Vec<ProjectSummary>, String> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or("The projects list has no data.")?;
    Ok(data
        .iter()
        .filter(|project| project.get("archivedAt").is_none_or(Value::is_null))
        .filter_map(|project| parse_project(project).ok())
        .collect())
}

/// One Gateway project, as `GET /v1/projects/{id}` and `PATCH` answer it.
pub fn parse_project(value: &Value) -> Result<ProjectSummary, String> {
    let text = |field: &str| value.get(field).and_then(Value::as_str).map(str::to_string);
    let id = text("id").ok_or("A project has no id.")?;
    let name = text("name").ok_or("A project has no name.")?;
    let repos = value
        .get("repos")
        .and_then(Value::as_array)
        .map(|repos| {
            repos
                .iter()
                .filter_map(|repo| {
                    let text = |field: &str| repo.get(field).and_then(Value::as_str).filter(|text| !text.is_empty());
                    let full_name = text("fullName")?;
                    Some(RepoRef {
                        // `repoKey` is GitHub's numeric id, which no remote carries: the name is what a folder can match.
                        key: format!("github.com/{full_name}").to_lowercase(),
                        full_name: full_name.to_string(),
                        repo_key: text("repoKey").map(str::to_string),
                        base_branch: text("baseBranch").map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ProjectSummary {
        id,
        name,
        repos,
        kind: match text("ownerKind").as_deref() {
            Some("person") => Kind::Personal,
            _ => Kind::Company,
        },
        role: match text("role").as_deref() {
            Some("admin") => Role::Admin,
            _ => Role::Member,
        },
        setup: None,
    })
}

/// Local mode's projects in the same shape: each Code project on this computer, then each plain project. Both are the
/// person's own.
pub fn local_summaries(projects: &[CodeProject], plain: &[PlainProject]) -> Vec<ProjectSummary> {
    let code = projects
        .iter()
        .filter(|project| project.machine.is_none())
        .map(|project| ProjectSummary {
            id: project.id.clone(),
            name: project.name.clone(),
            repos: remotes_key(&project.remotes)
                .map(|key| RepoRef {
                    full_name: key.splitn(2, '/').nth(1).unwrap_or(&key).to_string(),
                    key,
                    repo_key: None,
                    base_branch: None,
                })
                .into_iter()
                .collect(),
            kind: Kind::Personal,
            role: Role::Admin,
            setup: None,
        });
    let plain = plain.iter().map(|project| ProjectSummary {
        id: project.id.clone(),
        name: project.name.clone(),
        repos: Vec::new(),
        kind: Kind::Personal,
        role: Role::Admin,
        setup: None,
    });
    code.chain(plain).collect()
}

/// The Gateway project a repository belongs to: only when exactly one project lists it. A repository in two projects
/// belongs to neither, so its folder stays on this computer's list rather than guess.
pub fn owner_of<'a>(projects: &'a [ProjectSummary], key: &str) -> Option<&'a ProjectSummary> {
    let mut owners = projects
        .iter()
        .filter(|project| project.repos.iter().any(|repo| repo.key == key));
    let first = owners.next()?;
    owners.next().is_none().then_some(first)
}

/// A link: a Gateway project's repository, in a local project. Made by matching remotes, or by the person (`manual`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutoLink {
    pub gateway_project_id: String,
    pub repo_key: String,
    pub local_project_id: String,
    pub manual: bool,
}

/// The Gateway project a folder belongs to: the one the person put it in (`picks`, local id to Gateway id) while that
/// project is listed. A folder on this computer joins no project by its remote alone: a new project that lists a
/// repository must not take the sessions of every folder that has it. A copy on another machine with no pick goes by
/// its repository's one project.
pub fn folder_owner<'a>(
    projects: &'a [ProjectSummary],
    folder: &CodeProject,
    picks: &dyn Fn(&str) -> Option<String>,
) -> Option<(&'a ProjectSummary, bool)> {
    if let Some(picked) = picks(&folder.id)
        && let Some(project) = projects.iter().find(|project| project.id == picked)
    {
        return Some((project, true));
    }
    folder.machine.as_ref()?;
    let key = remotes_key(&folder.remotes)?;
    owner_of(projects, &key).map(|owner| (owner, false))
}

/// The links `projects` and this computer's folders make: each folder the person put in a project (`folder_owner`).
/// A folder with no pick has none, whatever its remote.
pub fn auto_links(
    projects: &[ProjectSummary],
    local: &[CodeProject],
    picks: &dyn Fn(&str) -> Option<String>,
) -> Vec<AutoLink> {
    local
        .iter()
        .filter(|project| project.machine.is_none())
        .filter_map(|folder| {
            let (owner, manual) = folder_owner(projects, folder, picks)?;
            Some(AutoLink {
                gateway_project_id: owner.id.clone(),
                repo_key: remotes_key(&folder.remotes).unwrap_or_default(),
                local_project_id: folder.id.clone(),
                manual,
            })
        })
        .collect()
}

/// Whether a failed read means the Gateway could not be reached: the snapshot then shows with the offline line.
pub fn offline(error: &nexus_client::Error) -> bool {
    matches!(
        error,
        nexus_client::Error::Transport(nexus_client::Transport::Unreachable(_) | nexus_client::Transport::Timeout)
    )
}

/// The one line under a project whose rename the Gateway refused. `to` is the name tried, `org` the organization.
pub fn rename_error(error: &nexus_client::Error, to: &str, org: &str) -> String {
    let lead = format!("Couldn't rename to {to}.");
    let why = match error {
        nexus_client::Error::Core(core) if core.status == 409 => format!("That name is taken in {org}."),
        nexus_client::Error::Core(core) if core.status == 403 => "Only a project admin can rename it.".to_string(),
        nexus_client::Error::Core(core) if core.status == 404 => "The project is gone.".to_string(),
        error if offline(error) => "Nexus couldn't reach the Gateway.".to_string(),
        // The Gateway's own words, as a sentence: "A project's name is 1 to 80 characters."
        nexus_client::Error::Core(core) if !core.message.is_empty() => {
            let message = core.message.trim().trim_end_matches('.');
            let mut chars = message.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect::<String>() + ".")
                .unwrap_or_default()
        }
        _ => "Try again.".to_string(),
    };
    format!("{lead} {why}")
}

/// The last good Gateway list per account (`projects_mode::scope`), with when it was read, so the next start draws it
/// at once and offline. It lives apart from the saved reads (`warm_cache.rs`), which any write of the account clears.
/// It follows the organization's local cache policy, and a sign-out wipes it as it wipes the saved reads.
fn snapshots_file() -> Option<std::path::PathBuf> {
    Some(nexus_desktop_services::paths::cache_dir().join("projects-snapshots.json"))
}

fn snapshots_allowed() -> bool {
    cfg!(any(test, feature = "test-support")) || nexus_desktop_services::managed::policy().allow_local_cache
}

static SNAPSHOTS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// How many sign-outs wiped the snapshots: a save that began before one writes nothing.
static WIPES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Keep `value` (the list's answer) as `scope`'s snapshot, read at `at` (ms since 1970), on the background executor:
/// the write reads the whole file and syncs it to disk, too slow for the UI thread. A sign-out meanwhile drops it.
pub fn save_snapshot_in_background(scope: String, value: Value, at: i64, cx: &gpui_kit::App) {
    let wipes = WIPES.load(std::sync::atomic::Ordering::SeqCst);
    cx.background_executor()
        .spawn(async move { save_snapshot(&scope, &value, at, wipes) })
        .detach();
}

/// [`save_snapshot_in_background`]'s write, unless a sign-out wiped the snapshots since `wipes` was read.
fn save_snapshot(scope: &str, value: &Value, at: i64, wipes: u64) {
    let Some(file) = snapshots_file() else { return };
    if !snapshots_allowed() {
        let _ = std::fs::remove_file(&file);
        return;
    }
    let _lock = SNAPSHOTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if WIPES.load(std::sync::atomic::Ordering::SeqCst) != wipes {
        return;
    }
    if let Err(error) = write_snapshot(&file, scope, value, at) {
        eprintln!("nexus-desktop-gpui: projects snapshot: {error}");
    }
}

/// `scope`'s snapshot and when it was read; None with none, or with local caching off.
pub fn load_snapshot(scope: &str) -> Option<(Value, i64)> {
    snapshots_allowed()
        .then(|| load_snapshot_at(&snapshots_file()?, scope))
        .flatten()
}

/// A sign-out: no account's projects stay on disk.
pub fn wipe_snapshots() {
    if let Some(file) = snapshots_file() {
        let _lock = SNAPSHOTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        WIPES.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _ = std::fs::remove_file(file);
    }
}

#[cfg(test)]
pub(crate) fn save_snapshot_at(file: &std::path::Path, scope: &str, value: &Value, at: i64) -> Result<(), String> {
    let _lock = SNAPSHOTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    write_snapshot(file, scope, value, at)
}

/// The write, with [`SNAPSHOTS_LOCK`] held.
fn write_snapshot(file: &std::path::Path, scope: &str, value: &Value, at: i64) -> Result<(), String> {
    let mut all = read_snapshots(file);
    all.insert(scope.to_string(), serde_json::json!({ "at": at, "list": value }));
    let bytes = serde_json::to_vec(&all).map_err(|error| error.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    nexus_desktop_core::atomic_file::write_atomic(file, &bytes).map_err(|error| error.to_string())
}

pub(crate) fn load_snapshot_at(file: &std::path::Path, scope: &str) -> Option<(Value, i64)> {
    let entry = read_snapshots(file).remove(scope)?;
    Some((entry.get("list")?.clone(), entry.get("at")?.as_i64()?))
}

fn read_snapshots(file: &std::path::Path) -> serde_json::Map<String, Value> {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// "Offline · Last updated 10:42": the time the snapshot was read, in the computer's time.
pub fn offline_line(read_at_ms: i64) -> String {
    let time = chrono::DateTime::from_timestamp_millis(read_at_ms)
        .map(|at| at.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default();
    format!("Offline · Last updated {time}")
}

#[cfg(test)]
#[path = "project_store_tests.rs"]
mod tests;
