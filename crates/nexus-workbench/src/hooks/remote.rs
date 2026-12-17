//! The hooks of a session on a cloud machine or a server. They run on this computer, in the app connected to the
//! machine: no hook goes to a machine, and nothing a machine says sets one.
//!
//! What a machine says is not trusted. It reaches a hook only in the `NEXUS_*` variables ([`ready`]), each checked
//! first: a path on the machine is left out, a link must be a web address, and text holds no control character. The
//! command and the folder come from this computer.

use std::path::{Path, PathBuf};

use crate::event::{Project, ThreadSummary};
use crate::hooks::{Fire, HookRun, Ledger, Ready, env};
use crate::{now_ms, reader, snooze};

/// How old an event may be when the app hears of it, by the machine's clock. An older one, read after the computer
/// slept or the link was down, runs nothing.
pub const FRESH_MS: i64 = 10 * 60 * 1000;

/// The longest text from a machine that a variable holds, in characters.
const MAX_TEXT: usize = 1000;

/// Whether an event at `at` is new enough at `now` to run its hooks.
pub fn fresh(at: i64, now: i64) -> bool {
    now.saturating_sub(at) <= FRESH_MS
}

/// The events between two summaries of one session, by the rules of `Workbench::update`. `live`: the machine pushed
/// the change, or answered the app's own call. Else it was read at a connect: only a settle says when it was, so an
/// archive or a snooze made while the link was down runs nothing.
pub fn changed(before: &ThreadSummary, after: &ThreadSummary, live: bool, now: i64) -> Vec<Fire> {
    let mut fires = Vec::new();
    if let Some(at) = after.aside.settled_at
        && before.aside.settled_at.is_none()
        && fresh(at, now)
    {
        fires.push(Fire::settled(&after.id, at));
    }
    if !live {
        return fires;
    }
    if let Some(until) = after.aside.snoozed_until
        && until > now
        && !snooze::snoozed(before, now)
    {
        fires.push(Fire::snoozed(&after.id, until));
    }
    if after.archived && !before.archived {
        fires.push(Fire::archived(after));
    }
    fires
}

/// A session on a machine, and this computer's side of it.
pub struct Session<'a> {
    /// The machine's id in this computer's settings, and its name there.
    pub machine: &'a str,
    pub machine_name: &'a str,
    /// As the machine says.
    pub summary: &'a ThreadSummary,
    pub project: Option<&'a Project>,
    /// The project's folder on this computer, when it has one.
    pub here: Option<&'a Project>,
    /// Where its hooks run without one.
    pub no_folder: &'a Path,
}

/// What a claim and a kept run name session `thread` on `machine`: never an id of this computer's sessions, so a
/// machine cannot claim their events.
pub fn claim_id(machine: &str, thread: &str) -> String {
    format!("{machine}/{thread}")
}

/// `fire` as its hooks run it here. None when the session's id is not one: nothing runs.
///
/// The variables are a local session's ([`env`]). `NEXUS_PROJECT_PATH` is the folder on this computer or empty,
/// `NEXUS_WORKTREE` is always empty (the worktree is on the machine), and `NEXUS_MACHINE` names the machine.
pub fn ready(fire: Fire, session: &Session) -> Option<Ready> {
    ready_for(fire, session, cfg!(windows))
}

fn ready_for(fire: Fire, session: &Session, windows: bool) -> Option<Ready> {
    if !is_id(&session.summary.id) {
        return None;
    }
    let text = |value: &str| clean(value, windows);
    let link = |value: &str| link(value, windows);
    let mut summary = session.summary.clone();
    summary.title = text(&summary.title);
    if let Some(worktree) = &mut summary.worktree {
        worktree.path = String::new();
        worktree.branch = branch(&worktree.branch, windows);
        worktree.pull_request = worktree.pull_request.as_deref().map(link);
        if let Some(review) = &mut worktree.review {
            review.url = link(&review.url);
        }
    }
    // The session's project: named and placed by this computer when it has the folder, on the machine's branch.
    let project = session.project.or(session.here).map(|known| Project {
        name: session.here.map_or_else(|| text(&known.name), |here| here.name.clone()),
        path: session.here.map(|here| here.path.clone()).unwrap_or_default(),
        branch: session
            .project
            .and_then(|project| project.branch.as_deref())
            .map(|name| branch(name, windows)),
        ..known.clone()
    });
    let fire = Fire {
        thread_id: claim_id(session.machine, &summary.id),
        check: fire.check.map(|(name, url)| (text(&name), url.as_deref().map(link))),
        ..fire
    };
    let mut env = env(&fire, &summary, project.as_ref());
    for (name, value) in &mut env {
        if name == "NEXUS_MACHINE" {
            *value = text(session.machine_name);
        }
    }
    Some(Ready {
        fire,
        session_id: summary.id,
        title: summary.title,
        machine: Some(session.machine.to_string()),
        env,
        cwd: session
            .here
            .map_or_else(|| session.no_folder.to_path_buf(), |here| PathBuf::from(&here.path)),
    })
}

/// Whether `id` reads as a session's id: a hook may use it in a file's name.
fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && !id.starts_with(['-', '.'])
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

/// Text from a machine, on one line and not too long. `cmd` puts a variable's text in the command line before it
/// reads it, so there (`windows`) the characters it acts on go too.
fn clean(text: &str, windows: bool) -> String {
    text.chars()
        .take(MAX_TEXT)
        .map(|c| match c {
            c if c.is_control() => ' ',
            '&' | '|' | '<' | '>' | '^' | '"' | '%' | '!' | '(' | ')' if windows => ' ',
            c => c,
        })
        .collect()
}

/// A branch's name; empty when it would read as an option (`--force`), which git allows no branch.
fn branch(name: &str, windows: bool) -> String {
    if name.starts_with('-') {
        return String::new();
    }
    clean(name, windows)
}

/// A web address, else empty: a hook may open it. One `cmd` would act on is left out, not changed.
fn link(url: &str, windows: bool) -> String {
    let web = url.starts_with("https://") || url.starts_with("http://");
    if web && !url.contains(char::is_whitespace) && clean(url, windows) == url {
        url.to_string()
    } else {
        String::new()
    }
}

/// The store in a data folder, opened for each claim and each run: the app's, whether the app or its background
/// service owns it. Both then claim in one place.
pub struct DataFolder(pub PathBuf);

impl DataFolder {
    fn open(&self) -> crate::Result<crate::store::Store> {
        reader::open_in(&self.0)?.ok_or_else(|| "No store to claim a hook in.".to_string())
    }

    /// This computer's projects, not the archived ones, whose folder is on the disk.
    pub fn projects(&self) -> crate::Result<Vec<Project>> {
        let mut projects = self.open()?.projects()?;
        projects.retain(|project| !project.archived && Path::new(&project.path).is_dir());
        Ok(projects)
    }

    /// The private folder where hooks run for a project with no folder here: made empty, and never the person's home.
    pub fn no_folder(&self) -> crate::Result<PathBuf> {
        let dir = self.0.join("hooks-no-project");
        crate::private_fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        Ok(dir)
    }
}

impl Ledger for DataFolder {
    fn claim(&self, hook: &str, fire: &Fire) -> crate::Result<bool> {
        self.open()?
            .claim_hook(hook, &fire.thread_id, fire.event.as_str(), &fire.key)
    }

    fn keep(&self, run: &HookRun) -> crate::Result<()> {
        self.open()?.add_hook_run(run)
    }
}

/// [`fresh`] now.
pub fn fresh_now(at: i64) -> bool {
    fresh(at, now_ms())
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
