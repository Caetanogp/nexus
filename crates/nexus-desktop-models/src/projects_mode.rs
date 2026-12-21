//! Whether an organization's Gateway has projects on. The app asks `GET /v1/projects` once after a sign-in and after
//! an organization switch: a 200 means Gateway mode, a 404 means Local mode (the Gateway keeps projects off, or is
//! older). Any other answer keeps the mode saved for that organization, or Local mode when none is. The mode is saved
//! per Gateway, person and organization, so the next start draws it at once, before the probe answers.
//!
//! [`ProjectsMode`] is one window's model of it. The window reads it and redraws when it changes. In Local mode the
//! project cloud parts (Members, Setup, Secrets, the status chip, cloud by default) are drawn but unavailable, with one
//! quiet line (`workspace/projects_mode.rs`). Repository cloud sessions work in both modes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{Context, EventEmitter, Task};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::gateway_projects::{ProjectStore, ProjectsGateway};

/// How long the probe may wait. Past it, the saved mode stays.
pub const PROBE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(15);

/// Where projects come from for an organization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Projects are this computer's folders; the project cloud parts are unavailable.
    #[default]
    Local,
    /// The Gateway has projects on.
    Gateway,
}

impl Mode {
    pub fn gateway(self) -> bool {
        self == Mode::Gateway
    }
}

/// One window's mode: for which account it is, the probe running for it, and the Gateway's projects that the same
/// probe reads (`gateway_projects.rs`).
#[derive(Default)]
pub struct ProjectsMode {
    pub(super) scope: Option<String>,
    pub(super) mode: Mode,
    pub(super) probe: Option<Task<()>>,
    /// The Gateway the last probe went to: a refresh the model starts itself reads it again.
    pub(super) gateway: Option<Rc<dyn ProjectsGateway>>,
    /// The projects the sidebar lists in Gateway mode.
    pub(super) store: ProjectStore,
}

/// What the window does when the model changes, beyond a redraw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectsEvent {
    /// The probe answered: in Gateway mode a list was taken, and the links of this computer's folders follow
    /// (`ProjectsMode::link`). In both modes the import offer looks again at what could join.
    Listed,
    /// Another account or organization, or projects turned on or off: New project's dialog and Import's sheet go with
    /// it, as the other mode's do other things.
    Reset,
    /// New project saved Gateway project `id` with nothing missing (`project_writes.rs`): the dialog closes and the
    /// group opens.
    Made(String),
    /// The Gateway deleted project `id`, as the person asked here (`gateway_project_delete.rs`): it left the list, and
    /// its folders here go back to "On this computer".
    Deleted(String),
}

impl EventEmitter<ProjectsEvent> for ProjectsMode {}

impl ProjectsMode {
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The Gateway, person and organization the mode is for ([`scope`]).
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn probing(&self) -> bool {
        self.probe.is_some()
    }

    /// Signed out or on another Gateway: the next account read probes again, and nothing of this one's projects shows.
    pub fn forget(&mut self) {
        self.scope = None;
        self.probe = None;
        self.gateway = None;
        self.store.forget();
    }

    /// The account was read, for `scope` ([`scope`]). Another account or organization draws its saved mode and list at
    /// once, then probes once through `gateway`. No Gateway (no account) probes nothing.
    pub fn account_read(
        &mut self,
        scope: Option<String>,
        gateway: Option<Rc<dyn ProjectsGateway>>,
        cx: &mut Context<Self>,
    ) {
        if scope.is_some() && scope == self.scope {
            return;
        }
        self.scope = scope.clone();
        self.mode = scope.as_deref().and_then(load).unwrap_or_default();
        self.probe = None;
        // The list saved for this account draws at once; the probe reads it again.
        self.load_snapshot(gateway.as_deref());
        cx.emit(ProjectsEvent::Reset);
        cx.notify();
        self.start_probe(gateway, cx);
    }

    /// Signed in, before the account is read: `remembered`, the account this sign-in was last in ([`remembered`]),
    /// draws its saved mode and list at once, and the probe reads them again. Offline, its account read fails, and this
    /// is what shows. The account read takes over when it arrives (the same scope keeps all of it).
    pub fn signed_in(
        &mut self,
        remembered: Option<String>,
        gateway: Option<Rc<dyn ProjectsGateway>>,
        cx: &mut Context<Self>,
    ) {
        if self.scope.is_some() {
            return;
        }
        let Some(scope) = remembered else {
            return;
        };
        self.mode = load(&scope).unwrap_or_default();
        self.scope = Some(scope);
        self.load_snapshot(gateway.as_deref());
        cx.emit(ProjectsEvent::Reset);
        cx.notify();
        self.start_probe(gateway, cx);
    }

    /// Read the list again through `gateway`, unless a read is on its way.
    pub fn refresh(&mut self, gateway: Option<Rc<dyn ProjectsGateway>>, cx: &mut Context<Self>) {
        if self.probe.is_none() {
            self.start_probe(gateway, cx);
        }
    }

    /// One read of `GET /v1/projects`: it decides the mode and, in Gateway mode, is the list.
    fn start_probe(&mut self, gateway: Option<Rc<dyn ProjectsGateway>>, cx: &mut Context<Self>) {
        self.gateway = gateway;
        let (Some(scope), Some(gateway)) = (self.scope.clone(), self.gateway.clone()) else {
            return;
        };
        let request = gateway.list();
        let deadline = cx.background_executor().timer(PROBE_DEADLINE);
        self.probe = Some(cx.spawn(async move |this, cx| {
            let answer = match futures::future::select(request, Box::pin(deadline)).await {
                futures::future::Either::Left((answer, _)) => Some(answer),
                futures::future::Either::Right(_) => None,
            };
            let _ = this.update(cx, |this, cx| this.probed(&scope, answer, cx));
        }));
    }

    /// The probe answered for `scope` (None: past its deadline). An answer for an account or organization left
    /// meanwhile is dropped.
    fn probed(&mut self, scope: &str, answer: Option<nexus_client::Result<Value>>, cx: &mut Context<Self>) {
        if self.scope.as_deref() != Some(scope) {
            return;
        }
        self.probe = None;
        if let Some(mode) = answer.as_ref().and_then(from_probe) {
            if let Err(error) = save(scope, mode) {
                eprintln!("nexus-desktop-gpui: projects mode: {error}");
            }
            // The other mode's dialog and sheet do other things: they close with the switch.
            if self.mode != mode {
                cx.emit(ProjectsEvent::Reset);
            }
            self.mode = mode;
        }
        self.listed(answer.as_ref(), cx);
        cx.notify();
    }
}

/// The mode a probe's answer decides: `None` keeps the saved one (a 5xx, a refusal, a timeout, no network).
pub fn from_probe(answer: &nexus_client::Result<Value>) -> Option<Mode> {
    match answer {
        Ok(_) => Some(Mode::Gateway),
        Err(nexus_client::Error::Core(error)) if error.status == 404 => Some(Mode::Local),
        Err(_) => None,
    }
}

/// The saved mode's key: the Gateway, the person (else the API key's user) and the organization, from the account's
/// `person_id`, `user_id` and `org`. None while the account names nobody.
pub fn scope(gateway: &str, person_id: Option<&str>, user_id: Option<&str>, org: &str) -> Option<String> {
    let person = person_id.or(user_id)?;
    Some(format!("{}|{person}|{org}", gateway.trim_end_matches('/')))
}

/// The organization of a saved mode's key ([`scope`]): its last part.
pub fn scope_org(scope: &str) -> &str {
    scope.rsplit('|').next().unwrap_or(scope)
}

/// The one quiet line in Local mode. `org` is the organization's display name.
pub fn unavailable_line(org: &str) -> String {
    format!("Cloud projects aren't on for {org} yet.")
}

fn file() -> Option<PathBuf> {
    nexus_desktop_services::paths::own_data_dir().map(|dir| dir.join("projects-mode.json"))
}

/// The mode saved for `scope`, if any. A missing or unreadable file is none.
pub fn load(scope: &str) -> Option<Mode> {
    load_at(&file()?, scope)
}

pub(crate) fn load_at(file: &Path, scope: &str) -> Option<Mode> {
    read_all(file).ok()?.get(scope).copied()
}

/// Save `mode` for `scope`. A failure keeps the mode for this launch only.
pub fn save(scope: &str, mode: Mode) -> Result<(), String> {
    save_at(&file().ok_or("No data folder")?, scope, mode)
}

/// Serializes the read-modify-write of the file: two windows probing at once each keep their organization's mode.
static FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn save_at(file: &Path, scope: &str, mode: Mode) -> Result<(), String> {
    let _lock = FILE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // A file that doesn't parse is replaced: it holds only these modes, and each comes back with the next probe.
    let mut all = read_all(file).unwrap_or_default();
    if all.get(scope) == Some(&mode) {
        return Ok(());
    }
    all.insert(scope.to_string(), mode);
    let bytes = serde_json::to_vec_pretty(&all).map_err(|error| error.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    nexus_desktop_core::atomic_file::write_atomic(file, &bytes).map_err(|error| error.to_string())
}

fn accounts_file() -> Option<PathBuf> {
    nexus_desktop_services::paths::own_data_dir().map(|dir| dir.join("projects-accounts.json"))
}

/// The account a sign-in was last read in, by the Gateway and the sign-in's marker (a hash of its token, never the
/// token): an offline start, whose account read fails, still draws that account's mode and saved list.
pub fn remembered(gateway: &str, marker: &str) -> Option<String> {
    remembered_at(&accounts_file()?, gateway, marker)
}

pub fn remember(gateway: &str, marker: &str, scope: &str) -> Result<(), String> {
    remember_at(&accounts_file().ok_or("No data folder")?, gateway, marker, scope)
}

fn account_key(gateway: &str, marker: &str) -> String {
    format!("{}|{marker}", gateway.trim_end_matches('/'))
}

pub(crate) fn remembered_at(file: &Path, gateway: &str, marker: &str) -> Option<String> {
    read_map::<String>(file).ok()?.remove(&account_key(gateway, marker))
}

pub(crate) fn remember_at(file: &Path, gateway: &str, marker: &str, scope: &str) -> Result<(), String> {
    let _lock = FILE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut all: BTreeMap<String, String> = read_map(file).unwrap_or_default();
    let key = account_key(gateway, marker);
    if all.get(&key).map(String::as_str) == Some(scope) {
        return Ok(());
    }
    all.insert(key, scope.to_string());
    let bytes = serde_json::to_vec_pretty(&all).map_err(|error| error.to_string())?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    nexus_desktop_core::atomic_file::write_atomic(file, &bytes).map_err(|error| error.to_string())
}

fn read_map<T: serde::de::DeserializeOwned>(file: &Path) -> Result<BTreeMap<String, T>, String> {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error.to_string()),
    }
}

fn read_all(file: &Path) -> Result<BTreeMap<String, Mode>, String> {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn core(status: u16) -> nexus_client::Result<Value> {
        Err(nexus_client::error::failed_answer(status, r#"{"error":{"code":"x","message":"x"}}"#).into())
    }

    #[test]
    fn a_200_is_gateway_a_404_is_local_and_anything_else_keeps_the_saved_mode() {
        assert_eq!(from_probe(&Ok(json!({"projects": []}))), Some(Mode::Gateway));
        assert_eq!(from_probe(&core(404)), Some(Mode::Local));
        for status in [401, 403, 500, 502, 503] {
            assert_eq!(from_probe(&core(status)), None, "{status}");
        }
        let timeout = Err(nexus_client::Error::Transport(nexus_client::Transport::Timeout));
        assert_eq!(from_probe(&timeout), None);
        let offline = Err(nexus_client::Error::Transport(nexus_client::Transport::Unreachable(
            "refused".into(),
        )));
        assert_eq!(from_probe(&offline), None);
    }

    #[test]
    fn the_scope_names_the_gateway_the_person_and_the_organization() {
        assert_eq!(
            scope("https://g.test/", Some("p1"), Some("u1"), "acme").as_deref(),
            Some("https://g.test|p1|acme")
        );
        assert_eq!(
            scope("https://g.test", None, Some("u1"), "acme").as_deref(),
            Some("https://g.test|u1|acme")
        );
        assert_eq!(scope("https://g.test", None, None, "acme"), None);
    }

    #[test]
    fn modes_save_per_scope_and_a_broken_file_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("projects-mode.json");
        assert_eq!(load_at(&file, "a"), None);
        save_at(&file, "a", Mode::Gateway).unwrap();
        save_at(&file, "b", Mode::Local).unwrap();
        assert_eq!(load_at(&file, "a"), Some(Mode::Gateway));
        assert_eq!(load_at(&file, "b"), Some(Mode::Local));
        std::fs::write(&file, b"{\"a\": ").unwrap();
        assert_eq!(load_at(&file, "a"), None);
        save_at(&file, "a", Mode::Local).unwrap();
        assert_eq!(load_at(&file, "a"), Some(Mode::Local));
    }

    #[test]
    fn a_sign_in_remembers_its_account_per_gateway() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("projects-accounts.json");
        assert_eq!(remembered_at(&file, "https://g.test", "m1"), None);
        remember_at(&file, "https://g.test/", "m1", "https://g.test|p1|acme").unwrap();
        remember_at(&file, "https://other.test", "m1", "https://other.test|p1|x").unwrap();
        assert_eq!(
            remembered_at(&file, "https://g.test", "m1").as_deref(),
            Some("https://g.test|p1|acme")
        );
        assert_eq!(remembered_at(&file, "https://g.test", "m2"), None);
    }

    #[test]
    fn the_line_names_the_organization() {
        assert_eq!(unavailable_line("Acme"), "Cloud projects aren't on for Acme yet.");
    }
}
