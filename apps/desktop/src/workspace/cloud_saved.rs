//! The cloud starts kept across a restart: each start's first message, its clock, its queue and what Gateway answered.
//! The next launch shows them again and goes on with each from the session it already has
//! (`nexus_desktop_sessions::cloud::project_start`); it never asks for another machine by itself.
//!
//! One folder per start, so two windows never write the same file: `<root>/<scope>/<request id>/`, with `start.json`
//! and the messages as the composer's drafts are kept (`drafts/storage.rs`), attachments included. The scope is the
//! drafts' own: one Gateway, organization and sign-in. Nothing is kept while local caching is off.

use nexus_task::SpawnBoxed;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::{App, Context, Window};
use nexus_workbench::composer_drafts::storage_scope;
use nexus_workbench::event::{Effort, SessionAgent, Via};
use serde::{Deserialize, Serialize};

use super::cloud_starts::{CloudStarts, Starting};
use super::drafts::{Change, DiskStore, ParkedDraft};
use super::{View, Workspace};
use crate::attachments::Draft;
use crate::cloud::CloudStart;
use crate::cloud::project_start::{ProjectRun, SavedRun};
use crate::cloud::waiting::{Message, Saved, Waiting};
use crate::code_run::NewSession;
use crate::project_groups::Home;

const VERSION: u8 = 1;
const FILE: &str = "start.json";
/// The first message's key in the folder's drafts; a waiting one goes by its id.
const FIRST: &str = "first";

/// The folders a window of this process holds: another window leaves their starts alone.
static HELD: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

fn held<T>(change: impl FnOnce(&mut HashSet<PathBuf>) -> T) -> T {
    change(
        HELD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_default(),
    )
}

/// A start as `start.json` has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SavedStart {
    version: u8,
    request_id: String,
    repo: String,
    agent: SessionAgent,
    model: Option<String>,
    permission_mode: String,
    effort: Option<Effort>,
    via: Via,
    /// When it began, in Unix ms.
    since: i64,
    failed: Option<String>,
    home: Option<Home>,
    /// It was the open session.
    open: bool,
    run: SavedRun,
    waiting: Vec<SavedMessage>,
    /// The first of `waiting` was on its way.
    out: bool,
    /// The saved Claude account its machine runs on; None (and in files kept before it) the one every machine gets.
    #[serde(default)]
    account: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SavedMessage {
    id: u64,
    queued: bool,
    /// Its id to the host ([`nexus_desktop_sessions::send_once`]): a send after a restart that the host logged before
    /// is not logged twice. Empty in files kept before it.
    #[serde(default)]
    send_id: String,
}

/// One start's folder. Its saves land in order: an older one never replaces a newer one, and none comes back after
/// [`Folder::remove`].
pub(super) struct Folder {
    path: PathBuf,
    drafts: DiskStore,
    last: Mutex<u64>,
}

/// One save: the file, and the messages it names.
struct Save {
    folder: Arc<Folder>,
    revision: u64,
    start: SavedStart,
    messages: Vec<(String, ParkedDraft)>,
}

impl Folder {
    fn new(path: PathBuf) -> Folder {
        Folder {
            drafts: DiskStore::new(path.clone(), true),
            path,
            last: Mutex::new(0),
        }
    }

    /// The start is over. Its file goes now, so a quit right after this can't bring it back.
    pub fn remove(&self) {
        let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        *last = u64::MAX;
        for gone in [
            std::fs::remove_file(self.path.join(FILE)),
            std::fs::remove_dir_all(&self.path),
        ] {
            if let Err(error) = gone
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("nexus-desktop-gpui: a cloud start's saved copy was not removed: {error}");
            }
        }
    }

    fn read(&self) -> Option<(SavedStart, Vec<ParkedDraft>)> {
        let bytes = std::fs::read(self.path.join(FILE)).ok()?;
        let start: SavedStart = serde_json::from_slice(&bytes).ok().filter(|start: &SavedStart| {
            start.version == VERSION
                && self
                    .path
                    .file_name()
                    .is_some_and(|name| name == start.request_id.as_str())
        })?;
        let keys = std::iter::once(FIRST.to_string()).chain(start.waiting.iter().map(|message| message.id.to_string()));
        let messages = keys
            .map(|key| self.drafts.read(&key).ok().flatten().unwrap_or_default())
            .collect();
        Some((start, messages))
    }
}

impl Save {
    fn write(self) {
        let mut last = self.folder.last.lock().unwrap_or_else(PoisonError::into_inner);
        if self.revision <= *last {
            return;
        }
        let write = || -> std::io::Result<()> {
            let changes = self.messages.into_iter().map(|(key, draft)| Change {
                key,
                revision: self.revision,
                draft,
            });
            self.folder.drafts.write(changes.collect())?;
            let bytes = serde_json::to_vec(&self.start)?;
            nexus_desktop_core::atomic_file::write_atomic_private(&self.folder.path.join(FILE), &bytes)
        };
        match write() {
            Ok(()) => *last = self.revision,
            Err(error) => eprintln!("nexus-desktop-gpui: a cloud start was not saved: {error}"),
        }
    }
}

/// A start this window keeps on disk.
struct Kept {
    folder: Arc<Folder>,
    /// What its file has, or will once the write lands.
    saved: SavedStart,
    began: (Instant, i64),
    /// Its start on the runtime: an account that leaves stops it, and the same account goes on with it later.
    task: Option<tokio::task::AbortHandle>,
}

/// This window's saved starts.
#[derive(Default)]
pub(crate) struct SavedStarts {
    /// Where this account's starts are kept; None while nothing is kept, or before they were read.
    root: Option<PathBuf>,
    kept: HashMap<String, Kept>,
    revision: u64,
    /// Restored starts whose cloud does not run here yet: they go on once it does ([`SavedStarts::go_on`]).
    held: Vec<String>,
}

fn parked(text: &str, attachments: &Draft) -> ParkedDraft {
    ParkedDraft {
        text: text.into(),
        images: attachments.images.clone(),
        files: attachments.files.clone(),
        problem: None,
    }
}

fn attached(draft: &mut ParkedDraft) -> Draft {
    Draft {
        images: std::mem::take(&mut draft.images),
        files: std::mem::take(&mut draft.files),
        upload: None,
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// `one` as its file keeps it, and its messages.
fn of(one: &Starting, began: i64, open: bool) -> (SavedStart, Vec<(String, ParkedDraft)>) {
    let (start, waiting) = (&one.start, one.start.waiting.saved());
    let first = (FIRST.to_string(), parked(&start.new.text, &start.new.attachments));
    let messages = std::iter::once(first).chain(
        waiting
            .messages
            .iter()
            .map(|message| (message.id.to_string(), parked(&message.text, &message.attachments))),
    );
    let saved = SavedStart {
        version: VERSION,
        request_id: start.request_id.clone(),
        repo: start.repo.clone(),
        agent: start.new.agent,
        model: start.new.model.clone(),
        permission_mode: start.new.permission_mode.clone(),
        effort: start.new.effort,
        via: start.new.via,
        since: began,
        failed: one.failed.as_ref().map(ToString::to_string),
        home: one.home.clone(),
        open,
        run: start.run.saved(),
        waiting: waiting
            .messages
            .iter()
            .map(|message| SavedMessage {
                id: message.id,
                queued: message.queued,
                send_id: message.send_id.clone(),
            })
            .collect(),
        out: waiting.out,
        account: start.account.clone(),
    };
    (saved, messages.collect())
}

/// The start a file kept, under `draft`.
fn back(saved: SavedStart, mut messages: Vec<ParkedDraft>, draft: String) -> Starting {
    let mut first = messages.remove(0);
    let waiting = saved
        .waiting
        .iter()
        .zip(&mut messages)
        .map(|(message, draft)| Message {
            id: message.id,
            send_id: message.send_id.clone(),
            queued: message.queued,
            attachments: attached(draft),
            text: std::mem::take(&mut draft.text),
        })
        .collect();
    let attachments = attached(&mut first);
    let elapsed = Duration::from_millis(u64::try_from(now_ms() - saved.since).unwrap_or(0));
    let now = Instant::now();
    Starting {
        draft,
        start: CloudStart {
            request_id: saved.request_id,
            repo: saved.repo,
            new: NewSession {
                project_id: String::new(),
                agent: saved.agent,
                model: saved.model,
                permission_mode: saved.permission_mode,
                effort: saved.effort,
                via: saved.via,
                provider: None,
                worktree: false,
                review: None,
                base: None,
                text: first.text,
                attachments,
            },
            waiting: Waiting::restored(Saved {
                messages: waiting,
                out: saved.out,
            }),
            run: ProjectRun::restored(saved.run),
            memory: None,
            account: saved.account,
        },
        home: saved.home,
        since: now.checked_sub(elapsed).unwrap_or(now),
        failed: saved.failed.map(Into::into),
    }
}

impl SavedStarts {
    /// Writes what changed, off the window's thread. A start that is over leaves the disk before this returns.
    pub fn sync(workspace: &mut Workspace) {
        for save in SavedStarts::changes(workspace, false) {
            crate::code_run::runtime().spawn_blocking_boxed(move || save.write());
        }
    }

    /// Writes everything now: the app quits.
    pub fn flush(workspace: &mut Workspace) {
        for save in SavedStarts::changes(workspace, true) {
            save.write();
        }
    }

    fn changes(workspace: &mut Workspace, all: bool) -> Vec<Save> {
        let open = match &workspace.view {
            View::Code(view) => Some(view.id.clone()),
            _ => None,
        };
        let ui = &mut workspace.cloud_ui;
        ui.saved.diff(&ui.starts, open.as_deref(), all)
    }

    fn diff(&mut self, starts: &CloudStarts, open: Option<&str>, all: bool) -> Vec<Save> {
        let Some(root) = self.root.clone() else {
            return Vec::new();
        };
        self.kept.retain(|id, kept| {
            let stays = starts.iter().any(|one| one.start.request_id == *id);
            if !stays {
                kept.folder.remove();
                held(|held| held.remove(&kept.folder.path));
            }
            stays
        });
        let mut saves = Vec::new();
        for one in starts.iter() {
            let id = &one.start.request_id;
            let before = self.kept.get(id);
            let began = match before.map(|kept| kept.began) {
                Some(began) if began.0 == one.since => began,
                _ => (one.since, now_ms() - one.since.elapsed().as_millis() as i64),
            };
            let (saved, mut messages) = of(one, began.1, open == Some(one.draft.as_str()));
            if !all && before.is_some_and(|kept| kept.saved == saved) {
                continue;
            }
            // A message that went leaves the folder with its files: an empty draft removes it.
            let went = before
                .into_iter()
                .flat_map(|kept| &kept.saved.waiting)
                .filter(|message| !saved.waiting.iter().any(|stays| stays.id == message.id));
            messages.extend(went.map(|message| (message.id.to_string(), ParkedDraft::default())));
            self.revision += 1;
            let kept = self.kept.entry(id.clone()).or_insert_with(|| {
                let path = root.join(id);
                held(|held| held.insert(path.clone()));
                Kept {
                    folder: Arc::new(Folder::new(path)),
                    saved: saved.clone(),
                    began,
                    task: None,
                }
            });
            kept.saved = saved.clone();
            kept.began = began;
            saves.push(Save {
                folder: kept.folder.clone(),
                revision: self.revision,
                start: saved,
                messages,
            });
        }
        saves
    }

    /// The folder of start `request`: its start removes it once the session is made, with or without this window.
    pub fn folder(&self, request: &str) -> Option<Arc<Folder>> {
        self.kept.get(request).map(|kept| kept.folder.clone())
    }

    pub fn runs(&mut self, request: &str, task: tokio::task::AbortHandle) {
        if let Some(kept) = self.kept.get_mut(request) {
            kept.task = Some(task);
        }
    }

    /// The account leaves: its starts stay on disk as they are now, and stop here until it comes back.
    pub fn leave(&mut self, starts: &CloudStarts) {
        for kept in self.kept.values() {
            if let Some(task) = &kept.task {
                task.abort();
            }
        }
        for save in self.diff(starts, None, true) {
            save.write();
        }
        for kept in self.kept.values() {
            held(|held| held.remove(&kept.folder.path));
        }
        *self = SavedStarts {
            revision: self.revision,
            ..Default::default()
        };
    }

    /// The signed-in account's starts: read them, show them, and go on with each.
    pub fn restore(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let Some(root) = root(workspace, cx) else {
            return;
        };
        if workspace.panel || workspace.cloud_ui.saved.root.as_ref() == Some(&root) {
            return;
        }
        let read = root.clone();
        let found = cx.background_executor().spawn(async move { read_all(&read) });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            let shown = this.update_in(cx, |this, window, cx| {
                if self::root(this, cx).as_ref() == Some(&root) {
                    SavedStarts::show(this, root, found, window, cx);
                } else {
                    release(&found);
                }
            });
            if let Err(error) = shown {
                eprintln!("nexus-desktop-gpui: saved cloud starts: {error}");
            }
        })
        .detach();
    }

    fn show(
        workspace: &mut Workspace,
        root: PathBuf,
        found: Vec<Found>,
        window: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        workspace.cloud_ui.saved.root = Some(root);
        let mut open = None;
        for Found {
            folder,
            start,
            messages,
        } in found
        {
            let draft = super::code_view::draft_id();
            if start.open {
                open = Some(draft.clone());
            }
            let goes_on = start.failed.is_none();
            let one = back(start.clone(), messages, draft);
            let request = start.request_id.clone();
            let saved = &mut workspace.cloud_ui.saved;
            saved.kept.insert(
                request.clone(),
                Kept {
                    folder: Arc::new(folder),
                    began: (one.since, start.since),
                    saved: start,
                    task: None,
                },
            );
            if goes_on {
                saved.held.push(request);
            }
            workspace.cloud_ui.starts.add(one);
        }
        // Where the person left it, unless they opened something meanwhile.
        let idle = matches!(workspace.view, View::NewCode | View::Chat)
            && workspace.composer.state(cx).empty
            && workspace.draft.is_empty()
            && workspace.open_chat.head(cx).id().is_none();
        if let Some(draft) = open.filter(|_| idle) {
            CloudStarts::reopen(workspace, &draft, window, cx);
        }
        SavedStarts::go_on(workspace);
        SavedStarts::sync(workspace);
        cx.notify();
    }

    /// Goes on with the restored starts, once the cloud machines run here.
    pub fn go_on(workspace: &mut Workspace) {
        if workspace.cloud_ui.saved.held.is_empty() || crate::cloud::get().is_none() {
            return;
        }
        for request in std::mem::take(&mut workspace.cloud_ui.saved.held) {
            let found = workspace
                .cloud_ui
                .starts
                .iter()
                .find(|one| one.start.request_id == request && one.failed.is_none())
                .map(|one| (one.draft.clone(), one.start.clone()));
            if let Some((draft, start)) = found {
                workspace.go_cloud_start(draft, start);
            }
        }
    }
}

/// A saved start, read from its folder.
struct Found {
    folder: Folder,
    start: SavedStart,
    messages: Vec<ParkedDraft>,
}

/// Every start kept in `root`, oldest first, taken for this window.
fn read_all(root: &Path) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<Found> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !held(|held| held.insert(path.clone())) {
                return None;
            }
            let folder = Folder::new(path.clone());
            match folder.read() {
                Some((start, messages)) => Some(Found {
                    folder,
                    start,
                    messages,
                }),
                None => {
                    held(|held| held.remove(&path));
                    None
                }
            }
        })
        .collect();
    found.sort_by_key(|found| found.start.since);
    found
}

fn release(found: &[Found]) {
    held(|held| {
        for one in found {
            held.remove(&one.folder.path);
        }
    });
}

/// Where the signed-in account's starts are kept. None when nothing may be kept here.
fn root(workspace: &Workspace, cx: &App) -> Option<PathBuf> {
    let org = workspace.org_scope.account(cx)?.org.clone();
    let scope = storage_scope(workspace.gateway.url(), &org, workspace.gateway.marker().as_deref())?;
    #[cfg(test)]
    let root = tests::ROOT.with(|root| root.borrow().clone());
    #[cfg(not(test))]
    let root = crate::managed::local_cache(crate::managed::policy())
        .then(crate::paths::composer_drafts_root)
        .flatten()
        .map(|drafts| drafts.with_file_name("cloud-starts"));
    root.map(|root| root.join(scope))
}

#[cfg(test)]
#[path = "cloud_saved_tests.rs"]
mod tests;
