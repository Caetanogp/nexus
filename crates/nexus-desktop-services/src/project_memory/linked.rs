//! The syncs the app runs: one per Gateway project linked to a local project, for the signed-in account, while
//! `NEXUS_UI_PROJECT_MEMORY` is on. Each pass says what a session launched now in a linked local project gets
//! (`nexus_workbench::project_memory_launch`). A workbench on another machine never reads it, because the cache file
//! is on this computer.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, Global};
use nexus_agent_memory::project::ProjectCache;
#[cfg(test)]
use nexus_client::Client;
use nexus_workbench::project_memory_launch::{self as launch, ProjectMemoryLaunch};

use super::engine::{self, Engine, SignIn, Target};
use super::{Status, cleanup, gate, removal};

/// A Gateway project and the local projects linked to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub gateway_project: String,
    pub name: String,
    pub local_projects: Vec<String>,
}

/// The links by Gateway project, from (Gateway project, local project) pairs. `name` is a Gateway project's name; a
/// project not in the list is named by its ID.
pub fn group<'a>(pairs: impl Iterator<Item = (&'a str, &'a str)>, name: impl Fn(&str) -> Option<String>) -> Vec<Link> {
    let mut by_project: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (project, local) in pairs {
        by_project.entry(project).or_default().push(local.to_owned());
    }
    by_project
        .into_iter()
        .map(|(project, local_projects)| Link {
            gateway_project: project.to_owned(),
            name: name(project).unwrap_or_else(|| project.to_owned()),
            local_projects,
        })
        .collect()
}

/// The folder that holds every account's project caches; None when the app has no data folder.
pub fn root() -> Option<PathBuf> {
    crate::paths::own_data_dir().map(|dir| dir.join("project-memory"))
}

struct Running {
    _engine: Engine,
    target: Target,
    name: String,
    /// The local projects the sync's status reaches; shared with its status callback.
    locals: Rc<RefCell<BTreeSet<String>>>,
    /// What a session launched now gets.
    state: Rc<RefCell<Option<ProjectMemoryLaunch>>>,
}

#[derive(Default)]
struct Syncs {
    /// The account the running syncs are in, and the sign-in they run under.
    signed_in: Option<(String, Arc<dyn SignIn>)>,
    /// The cache gate's epoch they started in.
    epoch: u64,
    running: BTreeMap<String, Running>,
    /// Projects that left the links, until their own state route settles whether they are gone.
    removing: BTreeMap<String, removal::Check>,
    /// Whether a sign-out's cleanup left from before the app started was taken up ([`cleanup::resume`]).
    resumed: bool,
}

impl Global for Syncs {}

/// What [`update`] does with the links it is given.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// Sync them, in this account.
    Sync(String),
    /// A list read for another account than the sign-in's arrived late: keep what runs.
    Stale,
    /// Signed out, the flag off, or no account: stop every sync.
    Stop,
}

/// Whether to sync links read for `account` under `sign_in`. Both must name the same account, so a cache is never
/// synced under another account's sign-in.
fn plan(enabled: bool, account: Option<String>, sign_in: Option<&dyn SignIn>) -> Plan {
    match (enabled, account, sign_in) {
        (true, Some(account), Some(sign_in)) if sign_in.current() => {
            if sign_in.account().as_deref() == Some(account.as_str()) {
                Plan::Sync(account)
            } else {
                Plan::Stale
            }
        }
        _ => Plan::Stop,
    }
}

/// Sync exactly `links`, read for `account` (`projects_mode::scope`), under `sign_in`, the app's account handle.
/// No sign-in, the flag off or no account stops every sync. Another sign-in, even to the same account, restarts them,
/// so no edit goes out under a sign-in it was not made in.
pub fn update(account: Option<String>, links: Vec<Link>, sign_in: Option<Arc<dyn SignIn>>, cx: &mut App) {
    let mut syncs = std::mem::take(cx.default_global::<Syncs>());
    // The first account read after the app starts: an unfinished cleanup runs again, with or without links.
    if !std::mem::replace(&mut syncs.resumed, true)
        && let Some(root) = root()
    {
        cleanup::resume(root);
    }
    if syncs.signed_in.as_ref().is_some_and(|(_, running)| !running.current()) {
        stop_all(&mut syncs);
    }
    match plan(crate::config::project_memory_enabled(), account, sign_in.as_deref()) {
        Plan::Stale => {}
        Plan::Stop => stop_all(&mut syncs),
        Plan::Sync(account) => {
            if let (Some(sign_in), Some(root)) = (sign_in, root()) {
                sync(&mut syncs, &root, account, sign_in, links, cx);
            }
        }
    }
    cx.set_global(syncs);
}

fn sync(syncs: &mut Syncs, root: &Path, account: String, sign_in: Arc<dyn SignIn>, links: Vec<Link>, cx: &mut App) {
    if syncs.signed_in.as_ref().is_none_or(|(running, _)| *running != account) {
        stop_all(syncs);
        syncs.epoch = gate::advance(root, |epoch| epoch);
        syncs.signed_in = Some((account.clone(), sign_in.clone()));
    }
    let links: BTreeMap<_, _> = links
        .into_iter()
        .map(|link| (link.gateway_project.clone(), link))
        .collect();
    for (project, running) in std::mem::take(&mut syncs.running) {
        match links.get(&project) {
            Some(link) if link.name == running.name => {
                syncs.running.insert(project, running);
            }
            Some(_) => unpublish(&running.locals.borrow()),
            None => {
                // Its notes stay until its own state route confirms it is gone; a missing link proves nothing.
                unpublish(&running.locals.borrow());
                let target = running.target.clone();
                drop(running);
                syncs.removing.insert(project, removal::start(target));
            }
        }
    }
    for (project, link) in links {
        syncs.removing.remove(&project);
        match syncs.running.get(&project) {
            Some(running) => relink(running, &link.local_projects),
            None => {
                let target = Target {
                    project_id: project.clone(),
                    cache: ProjectCache::path(root, &account, &project),
                    root: root.to_path_buf(),
                    sign_in: sign_in.clone(),
                    epoch: syncs.epoch,
                };
                syncs.running.insert(project, start(target, link, cx));
            }
        }
    }
}

/// The person signed out: every sync stops, and every cache on this computer is removed ([`cleanup`]).
pub fn sign_out(cx: &mut App) {
    let mut syncs = std::mem::take(cx.default_global::<Syncs>());
    stop_all(&mut syncs);
    if let Some(root) = root() {
        cleanup::sign_out(root);
    }
    cx.set_global(syncs);
}

/// Stop every sync and removal check. Their sign-in's epoch ends, so none of them opens a cache from now on.
fn stop_all(syncs: &mut Syncs) {
    syncs.removing.clear();
    for running in std::mem::take(&mut syncs.running).into_values() {
        unpublish(&running.locals.borrow());
    }
    if syncs.signed_in.take().is_some()
        && let Some(root) = root()
    {
        syncs.epoch = gate::advance(&root, |epoch| epoch);
    }
}

fn unpublish(locals: &BTreeSet<String>) {
    for local in locals {
        launch::set_project(local, None);
    }
}

/// The link's local projects changed: the ones it left get nothing, the new ones get what the others have.
fn relink(running: &Running, locals: &[String]) {
    let now: BTreeSet<String> = locals.iter().cloned().collect();
    let mut before = running.locals.borrow_mut();
    unpublish(&before.difference(&now).cloned().collect());
    for local in now.difference(&before) {
        launch::set_project(local, running.state.borrow().clone());
    }
    *before = now;
}

fn start(target: Target, link: Link, cx: &mut App) -> Running {
    let cache = target.cache.clone();
    let locals = Rc::new(RefCell::new(
        link.local_projects.iter().cloned().collect::<BTreeSet<_>>(),
    ));
    let first = Some(ProjectMemoryLaunch::Pending {
        name: link.name.clone(),
        paused: ProjectCache::sign_out_pending(&cache),
    });
    let state = Rc::new(RefCell::new(first.clone()));
    for local in locals.borrow().iter() {
        launch::set_project(local, first.clone());
    }
    let (heard, held) = (locals.clone(), state.clone());
    let name = link.name.clone();
    let engine = engine::start(
        target.clone(),
        move |status, instance, _| {
            let paused = ProjectCache::sign_out_pending(&cache);
            let before = held.borrow().clone();
            let next = after(status, instance, &cache, &name, before.clone(), paused);
            *held.borrow_mut() = next.clone();
            for local in heard.borrow().iter() {
                launch::set_project(local, next.clone());
            }
            // A synced pass may have changed the notes, and a pause starts or ends: an open Memory page reads again.
            if status == Status::Synced || before != next {
                launch::touch();
            }
        },
        cx,
    );
    Running {
        _engine: engine,
        target,
        name: link.name,
        locals,
        state,
    }
}

/// What a session launched after a pass gets. A pass that failed keeps what the last one gave, or says the first
/// sync has not finished. While a sign-out's cleanup is unfinished (`paused`), no cache opens: it says so.
fn after(
    status: Status,
    instance: Option<String>,
    cache: &Path,
    name: &str,
    before: Option<ProjectMemoryLaunch>,
    paused: bool,
) -> Option<ProjectMemoryLaunch> {
    if paused {
        return Some(ProjectMemoryLaunch::Pending {
            name: name.into(),
            paused: true,
        });
    }
    match (status, instance) {
        (Status::Synced, Some(instance)) => Some(ProjectMemoryLaunch::Ready {
            cache: cache.to_owned(),
            name: name.to_owned(),
            instance,
            off: false,
        }),
        // Off keeps the cache, notes and outbox (the pilot pauses): a session launched now still gets its tools,
        // which say memory is off until it is on again, and then work. The Memory page stops showing the project.
        (Status::Off, Some(instance)) => Some(ProjectMemoryLaunch::Ready {
            cache: cache.to_owned(),
            name: name.to_owned(),
            instance,
            off: true,
        }),
        // No synced instance to hand out: a cache never synced, or one this pass couldn't read, gives no tools.
        (Status::Off, None) => None,
        (Status::NoAccess | Status::NotOn, _) => None,
        (Status::Synced | Status::Retry, _) => {
            match before {
                // The pause ended: the first sync since has not finished.
                Some(ProjectMemoryLaunch::Pending { paused: true, .. }) | None => Some(ProjectMemoryLaunch::Pending {
                    name: name.into(),
                    paused: false,
                }),
                before => before,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_gets_the_cache_only_after_a_synced_pass_and_nothing_once_memory_is_off() {
        let cache = Path::new("/c.db");
        let pending = Some(ProjectMemoryLaunch::Pending {
            name: "Atlas".into(),
            paused: false,
        });
        let paused = Some(ProjectMemoryLaunch::Pending {
            name: "Atlas".into(),
            paused: true,
        });
        let synced = |off| {
            Some(ProjectMemoryLaunch::Ready {
                cache: cache.into(),
                name: "Atlas".into(),
                instance: "i1".into(),
                off,
            })
        };
        let (ready, off) = (synced(false), synced(true));
        let after = |status, instance, before, on_pause| after(status, instance, cache, "Atlas", before, on_pause);
        assert_eq!(after(Status::Retry, None, None, false), pending);
        assert_eq!(after(Status::Synced, Some("i1".into()), pending.clone(), false), ready);
        // A failed pass after a synced one keeps the cache: its notes are still there.
        assert_eq!(after(Status::Retry, None, ready.clone(), false), ready);
        // Off keeps the session's tools on the synced cache; they say memory is off, and the page hides the project.
        // A failed pass while off stays off; the next synced pass shows it again. With no synced instance, even after
        // a Ready, there is none.
        assert_eq!(after(Status::Off, Some("i1".into()), ready.clone(), false), off);
        assert_eq!(after(Status::Retry, None, off.clone(), false), off);
        assert_eq!(after(Status::Synced, Some("i1".into()), off.clone(), false), ready);
        assert_eq!(after(Status::Off, None, ready.clone(), false), None);
        assert_eq!(after(Status::Off, None, pending.clone(), false), None);
        assert_eq!(after(Status::NoAccess, None, ready.clone(), false), None);
        // D155: a sign-out's unfinished cleanup pauses it, whatever came before, Off included; once it ends, a first
        // sync is due.
        assert_eq!(after(Status::Retry, None, ready, true), paused);
        assert_eq!(after(Status::Off, Some("i1".into()), off, true), paused);
        assert_eq!(after(Status::Retry, None, paused.clone(), false), pending);
    }

    /// A sign-in in a known account, which the test ends by hand.
    struct Signed(&'static str, std::sync::atomic::AtomicBool);

    impl SignIn for Signed {
        fn account(&self) -> Option<String> {
            Some(self.0.into())
        }

        fn current(&self) -> bool {
            self.1.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn client(&self) -> Option<Client> {
            None
        }
    }

    /// Judge item 1 (round 2): links read for Alice that arrive after Bob signed in are never synced under Bob's
    /// sign-in, and an ended sign-in syncs nothing.
    #[test]
    fn links_sync_only_under_a_current_sign_in_to_their_own_account() {
        let bob = Signed("bob", true.into());
        assert_eq!(plan(true, Some("bob".into()), Some(&bob)), Plan::Sync("bob".into()));
        assert_eq!(plan(true, Some("alice".into()), Some(&bob)), Plan::Stale);
        assert_eq!(plan(false, Some("bob".into()), Some(&bob)), Plan::Stop);
        assert_eq!(plan(true, None, Some(&bob)), Plan::Stop);
        bob.1.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(plan(true, Some("bob".into()), Some(&bob)), Plan::Stop);
    }
}
