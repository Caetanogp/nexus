use std::ops::Range;
use std::path::{Path, PathBuf};

use file_watch::{RecommendedWatcher, RecursiveMode, Watcher as _};
use futures::channel::mpsc::{self, Sender};
use futures::{SinkExt as _, StreamExt as _};
use gpui_kit::component::input::{EditorState, InputEvent, RopeExt as _};
use gpui_kit::*;
use nexus_workbench::output_files::{self, Preview};

use super::super::file_lifetime::Permit;
use super::git::GitView;
use super::language::Binding;
use super::merge;
use super::{Body, FileView, FileViewEvent, Place, SaveFile, State, can_save, code_editor};

type DiskRead = Result<Preview, String>;

enum Request {
    Read,
    Save { expected: String, text: SharedString },
}

enum Reply {
    Read(DiskRead),
    Save {
        result: Result<(), String>,
        text: SharedString,
    },
}

/// The buffer against the file on disk: the agent-write state machine.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DiskState {
    /// The buffer started from the disk's text: another writer's change merged in, or there was none.
    Current,
    /// Another writer changed lines the person is editing: the change is held ([`LocalDocument::held`]) until the
    /// person keeps theirs, takes the other's or keeps both.
    Changed,
    Unavailable,
}

/// What the person chose for a held change (the editor's overlap prompt).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Resolve {
    /// The buffer stays; the disk's text becomes its base, so a save writes yours.
    KeepYours,
    /// The buffer becomes the disk's text.
    TakeTheirs,
    /// The buffer gets both versions of each overlapping place, between markers, and the rest merged.
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Draft {
    preview: Preview,
    text: SharedString,
    selection: Range<usize>,
    reversed: bool,
    scroll: Point<Pixels>,
    pending_write: Option<SharedString>,
}

enum PendingWrite {
    Saving(SharedString),
    /// A save queued by a presentation that has since been replaced.
    Restored(SharedString),
}

pub(super) struct LocalDocument {
    pub(super) language: Option<Binding>,
    pub(super) git: Option<GitView>,
    pub(super) formatting: Option<Task<()>>,
    dirty: bool,
    write: Option<PendingWrite>,
    disk: DiskState,
    /// The disk's text while [`DiskState::Changed`] holds it.
    held: Option<Preview>,
    requests: Sender<Request>,
    _changes: Subscription,
    _disk: Task<()>,
}

impl LocalDocument {
    pub(super) fn dirty(&self) -> bool {
        self.dirty
    }

    pub(super) fn saving(&self) -> bool {
        matches!(self.write, Some(PendingWrite::Saving(_)))
    }

    pub(super) fn can_save_now(&self) -> bool {
        self.dirty && !self.saving() && self.disk == DiskState::Current
    }

    fn set_dirty(&mut self, dirty: bool, cx: &mut Context<FileView>) -> bool {
        if self.dirty == dirty {
            return false;
        }
        self.dirty = dirty;
        cx.emit(FileViewEvent::DirtyChanged);
        true
    }

    pub(super) fn disk_notice(&self) -> Option<&'static str> {
        match self.disk {
            DiskState::Current => None,
            DiskState::Changed => Some("The file changed on disk in lines you are editing. Your text is kept."),
            DiskState::Unavailable => Some("The file is unavailable on disk."),
        }
    }

    /// Whether a change is held for the person to choose.
    pub(super) fn holds_change(&self) -> bool {
        match self.disk {
            DiskState::Changed => self.held.is_some(),
            DiskState::Current | DiskState::Unavailable => false,
        }
    }

    fn open(
        editor: &Entity<EditorState>,
        file: DiskFile,
        permit: Permit,
        window: &Window,
        cx: &mut Context<FileView>,
    ) -> Self {
        // The gutter's git marks read the file's repository on this computer.
        let git = ((cx.is_test() || crate::services::config::ide_beta_enabled()) && file.on_disk())
            .then(|| GitView::open(editor, file.target.clone(), permit.clone(), window, cx));
        // Each sender has one reserved slot. The watcher can coalesce changes without blocking a save.
        let (requests, pending) = mpsc::channel(0);
        let (replies, mut received) = mpsc::channel(0);
        // Tests queue reads on GPUI's scheduler instead of waking it from an OS thread.
        let watcher_requests = (!cx.is_test()).then(|| requests.clone());
        let valid = permit.guard();
        let worker = cx.background_executor().spawn(async move {
            file.run(pending, watcher_requests, replies, valid).await;
        });
        let _disk = cx.spawn_in(window, {
            let permit = permit.clone();
            async move |this, cx| {
                let _worker = worker;
                while let Some(reply) = received.next().await {
                    if !permit.current()
                        || this
                            .update_in(cx, |view, window, cx| view.disk_reply(reply, window, cx))
                            .is_err()
                    {
                        break;
                    }
                }
            }
        });
        let _changes = cx.subscribe(editor, move |view, editor, event, cx| {
            if matches!(event, InputEvent::Change) && permit.current() {
                view.editor_changed(&editor, cx);
            }
        });
        Self {
            language: None,
            git,
            formatting: None,
            dirty: false,
            write: None,
            disk: DiskState::Current,
            held: None,
            requests,
            _changes,
            _disk,
        }
    }
}

/// Where the open file is kept: the session's folder on this computer, or its server or cloud machine, read and saved
/// through the host (`wb_file_preview`, `wb_file_write`). A machine's file has no watch: Check disk reads it again,
/// and a save never overwrites a change made since the read.
enum Keeper {
    Disk { root: PathBuf },
    Machine(crate::server::ServerPlace),
}

struct DiskFile {
    keeper: Keeper,
    path: String,
    target: PathBuf,
}

impl DiskFile {
    fn on_disk(&self) -> bool {
        matches!(self.keeper, Keeper::Disk { .. })
    }

    async fn run(
        self,
        mut pending: mpsc::Receiver<Request>,
        watcher_requests: Option<Sender<Request>>,
        mut replies: Sender<Reply>,
        valid: super::Guard,
    ) {
        if !valid() {
            return;
        }
        let _watcher = match &self.keeper {
            Keeper::Disk { root } => watcher_requests.and_then(|requests| match self.watch(root, requests) {
                Ok(watcher) => Some(watcher),
                Err(error) => {
                    eprintln!("could not watch the open file: {error}");
                    None
                }
            }),
            Keeper::Machine(_) => None,
        };
        // Read once after the directory watch starts to catch a change during the initial open. A machine out of reach
        // is read when it is back (`FileView::recover`): until then a save goes out with the text last read, and the
        // host refuses it when the file changed.
        let mut next = if self.reachable() {
            Some(Request::Read)
        } else {
            pending.next().await
        };
        while let Some(request) = next {
            if !valid() {
                break;
            }
            let (reply, saved) = match request {
                Request::Read => (Reply::Read(self.read().await), false),
                Request::Save { expected, text } => {
                    let result = self.save(&expected, &text).await;
                    (Reply::Save { result, text }, true)
                }
            };
            if replies.send(reply).await.is_err() {
                break;
            }
            // Inspect the file after the save finishes, even when the OS did not produce an event.
            next = if saved {
                Some(Request::Read)
            } else {
                pending.next().await
            };
        }
    }

    fn reachable(&self) -> bool {
        match &self.keeper {
            Keeper::Disk { .. } => true,
            Keeper::Machine(server) => server.machines.connected_as(&server.machine).is_some(),
        }
    }

    async fn read(&self) -> DiskRead {
        let disk = match &self.keeper {
            Keeper::Disk { root } => output_files::read(root, &self.path)?,
            Keeper::Machine(server) => server.preview(&self.path).await?.0,
        };
        if Path::new(&disk.path) != self.target || !can_save(&disk) {
            return Err("The file on disk can no longer be edited here.".into());
        }
        Ok(disk)
    }

    async fn save(&self, expected: &str, text: &str) -> Result<(), String> {
        match &self.keeper {
            Keeper::Disk { root } => {
                if output_files::resolve(root, &self.path)? != self.target {
                    return Err("The path now points to a different file. Use Read again to open it.".into());
                }
                output_files::write(root, &self.path, expected, text)
            }
            // The host resolves the path in the session's folder and checks the text read is still there.
            Keeper::Machine(server) => server.write(&self.path, expected, text).await,
        }
    }

    fn watch(&self, root: &Path, mut requests: Sender<Request>) -> file_watch::Result<RecommendedWatcher> {
        let target = self.target.clone();
        let dir = target.parent().expect("resolved file has a parent").to_path_buf();
        // Also watch the selected name if it points through a symlink to the resolved file.
        let selected = self
            .path
            .strip_prefix("~/")
            .and_then(|tail| dirs::home_dir().map(|home| home.join(tail)))
            .unwrap_or_else(|| root.join(&self.path));
        let alias = selected
            .parent()
            .and_then(|parent| parent.canonicalize().ok())
            .zip(selected.file_name())
            .map(|(parent, name)| parent.join(name))
            .filter(|path| path != &target);
        let alias_dir = alias
            .as_deref()
            .and_then(Path::parent)
            .filter(|path| path != &dir)
            .map(Path::to_path_buf);
        let watched_dir = dir.clone();
        let mut watcher = file_watch::recommended_watcher(move |event: file_watch::Result<file_watch::Event>| {
            match event {
                Ok(event) if affects_file(&event, &target, &watched_dir, alias.as_deref()) => {
                    // A full queue already has a read pending. A closed queue means the view went away.
                    drop(requests.try_send(Request::Read));
                }
                Err(error) => {
                    eprintln!("open file watch reported an error: {error}");
                    drop(requests.try_send(Request::Read));
                }
                _ => {}
            }
        })?;
        // Watching the directory keeps the watch alive when another editor atomically replaces the file.
        watcher.watch(&dir, RecursiveMode::NonRecursive)?;
        if let Some(dir) = alias_dir
            && let Err(error) = watcher.watch(&dir, RecursiveMode::NonRecursive)
        {
            eprintln!("could not watch the open file's symlink: {error}");
        }
        Ok(watcher)
    }
}

fn affects_file(event: &file_watch::Event, target: &Path, dir: &Path, alias: Option<&Path>) -> bool {
    event.need_rescan()
        || (!event.kind.is_access()
            && event.paths.iter().any(|path| {
                path == target
                    || path == dir
                    || alias.is_some_and(|alias| path == alias || Some(path.as_path()) == alias.parent())
            }))
}

impl FileView {
    fn draft_source(&self) -> Option<(&Preview, &Entity<EditorState>, &LocalDocument)> {
        match &self.state {
            State::Ready {
                preview,
                body: Body::Code {
                    editor,
                    local: Some(local),
                },
            } => Some((preview, editor, local)),
            _ => None,
        }
    }

    pub(crate) fn has_unsaved_document(&self, cx: &App) -> bool {
        self.draft_source().is_some_and(|(preview, editor, local)| {
            local.saving() || !matches_text(editor.read(cx), preview.text.as_deref().unwrap_or_default())
        })
    }

    pub(super) fn draft(&self, cx: &App) -> Option<Draft> {
        let (preview, editor, local) = self.draft_source()?;
        let state = editor.read(cx);
        let pending_write = local.write.as_ref().map(|write| match write {
            PendingWrite::Saving(text) | PendingWrite::Restored(text) => text.clone(),
        });
        if pending_write.is_none() && matches_text(state, preview.text.as_deref().unwrap_or_default()) {
            return None;
        }
        Some(Draft {
            preview: preview.clone(),
            text: state.value(),
            selection: state.selected_range(),
            reversed: state.is_selection_reversed(),
            scroll: state.scroll_offset(),
            pending_write,
        })
    }

    pub(super) fn restore_draft(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let editor = code_editor(&draft.preview.path, draft.text, window, cx);
        editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(draft.selection, draft.reversed, cx);
            editor.set_scroll_offset(draft.scroll, cx);
        });
        self.state = State::Ready {
            preview: draft.preview,
            body: Body::Code { editor, local: None },
        };
        // The file was open for editing, so its machine saves it, even when it sleeps and cannot say so now.
        self.attach_source(window, cx);
        if let State::Ready {
            body: Body::Code { local: Some(local), .. },
            ..
        } = &mut self.state
        {
            local.write = draft.pending_write.map(PendingWrite::Restored);
        }
    }

    /// The editor of a file the person can change and save: the one vim's keys drive (`files/vim_keys.rs`).
    pub(crate) fn editable_code(&self) -> Option<&Entity<EditorState>> {
        match &self.state {
            State::Ready {
                body: Body::Code { editor, local: Some(_) },
                ..
            } => Some(editor),
            _ => None,
        }
    }

    pub(super) fn local_document(&self) -> Option<&LocalDocument> {
        match &self.state {
            State::Ready {
                body: Body::Code { local, .. },
                ..
            } => local.as_deref(),
            _ => None,
        }
    }

    pub(super) fn watch_source(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.saves() {
            self.attach_source(window, cx);
        }
    }

    fn attach_source(&mut self, window: &Window, cx: &mut Context<Self>) {
        let keeper = match &self.place {
            Place::Here(Ok(folder)) => Keeper::Disk {
                root: folder.path.clone(),
            },
            Place::Server(server) => Keeper::Machine(server.clone()),
            _ => return,
        };
        let State::Ready {
            preview,
            body: Body::Code { editor, local },
        } = &mut self.state
        else {
            return;
        };
        if can_save(preview) {
            let file = DiskFile {
                keeper,
                path: self.path.clone(),
                target: PathBuf::from(&preview.path),
            };
            let mut document = LocalDocument::open(editor, file, self.lifetime.capture(), window, cx);
            document.dirty = !matches_text(editor.read(cx), preview.text.as_deref().unwrap_or_default());
            *local = Some(Box::new(document));
            self.refresh_completion_provider(cx);
        }
    }

    fn editor_changed(&mut self, editor: &Entity<EditorState>, cx: &mut Context<Self>) {
        let State::Ready {
            preview,
            body: Body::Code { local: Some(local), .. },
        } = &mut self.state
        else {
            return;
        };
        let cancelled_format = local.formatting.take().is_some();
        let text = editor.read(cx).text().clone();
        if let Some(document) = local.language.as_ref().and_then(|binding| binding.document.as_ref()) {
            document.change(text.clone());
        }
        if let Some(git) = &mut local.git {
            git.changed(text, cx);
        }
        let dirty = !matches_text(editor.read(cx), preview.text.as_deref().unwrap_or_default());
        let dirty_changed = local.set_dirty(dirty, cx);
        let cancelling_discard = self.discard.take().is_some();
        if dirty_changed && !dirty && local.disk == DiskState::Changed {
            drop(local.requests.clone().try_send(Request::Read));
        }
        if cancelled_format {
            cx.notify();
        }
        if dirty_changed || cancelling_discard {
            if !local.saving() {
                self.notice = None;
            }
            cx.notify();
        }
    }

    pub(super) fn check_disk(&mut self, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        let Some(local) = self.local_document() else { return };
        if !local.saving() {
            // A queued read already covers this check.
            drop(local.requests.clone().try_send(Request::Read));
            self.clear_discard_confirmation(cx);
        }
    }

    pub(super) fn copy_draft(&mut self, cx: &mut Context<Self>) {
        if !self.is_current() || !self.has_unsaved_document(cx) {
            return;
        }
        if let Some((_, editor, _)) = self.draft_source() {
            cx.write_to_clipboard(ClipboardItem::new_string(editor.read(cx).value().to_string()));
            self.discard = None;
            self.notice = Some("Draft copied.".into());
            cx.notify();
        }
    }

    pub(super) fn save(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        let State::Ready {
            preview,
            body: Body::Code {
                editor,
                local: Some(local),
            },
        } = &mut self.state
        else {
            return;
        };
        if !local.can_save_now() {
            return;
        }
        let text = editor.read(cx).value();
        let request = Request::Save {
            expected: preview.text.clone().unwrap_or_default(),
            text: text.clone(),
        };
        self.discard = None;
        self.notice = Some(match local.requests.try_send(request) {
            Ok(()) => {
                local.write = Some(PendingWrite::Saving(text));
                "Saving…".into()
            }
            Err(error) => {
                eprintln!("could not queue the file save: {error}");
                "Could not start the save. Use Read again to reopen the file.".into()
            }
        });
        cx.notify();
    }

    fn disk_reply(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        let State::Ready {
            preview,
            body: Body::Code {
                editor,
                local: Some(local),
            },
        } = &mut self.state
        else {
            return;
        };
        match reply {
            Reply::Save { result, text } => {
                local.write = None;
                self.notice = Some(match result {
                    Ok(()) => {
                        if let Some(document) = local.language.as_ref().and_then(|binding| binding.document.as_ref()) {
                            document.save(text.clone());
                        }
                        preview.size = text.len() as u64;
                        local.set_dirty(!matches_text(editor.read(cx), &text), cx);
                        preview.text = Some(text.to_string());
                        "Saved.".into()
                    }
                    Err(error) => error.into(),
                });
            }
            Reply::Read(_) if local.saving() => return,
            Reply::Read(result) => {
                let previous = local.disk;
                local.disk = match result {
                    Err(_) => DiskState::Unavailable,
                    Ok(disk) if disk.text == preview.text => DiskState::Current,
                    Ok(disk) => {
                        let on_disk = disk.text.as_deref().unwrap_or_default();
                        let state = editor.read(cx);
                        if matches!(&local.write, Some(PendingWrite::Restored(text)) if text.as_ref() == on_disk) {
                            local.write = None;
                            local.set_dirty(!matches_text(state, on_disk), cx);
                        } else if matches_text(state, on_disk) {
                            local.set_dirty(false, cx);
                        } else if local.dirty || !matches_text(state, preview.text.as_deref().unwrap_or_default()) {
                            // Unsaved edits: the other writer's lines that the person did not touch land in the
                            // buffer; lines both changed are held for the person ("nothing merges silently").
                            let merged =
                                merge::merge(preview.text.as_deref().unwrap_or_default(), &state.value(), on_disk);
                            if merged.overlaps > 0 {
                                local.disk = DiskState::Changed;
                                local.held = Some(disk);
                                cx.notify();
                                return;
                            }
                            replace_keeping_view(editor, &merged.text, window, cx);
                        } else {
                            replace_keeping_view(editor, on_disk, window, cx);
                        }
                        local.held = None;
                        *preview = disk;
                        self.discard = None;
                        if self.notice.as_deref() == Some("Saved.") {
                            self.notice = None;
                        }
                        cx.notify();
                        DiskState::Current
                    }
                };
                // A write that undid the other's change, or a file now gone: nothing is held any more.
                match local.disk {
                    DiskState::Current | DiskState::Unavailable => local.held = None,
                    DiskState::Changed => {}
                }
                if previous == local.disk {
                    return;
                }
            }
        }
        cx.notify();
    }

    /// The person's answer to a held change (Keep yours, Take the agent's, Keep both). After it the buffer starts
    /// from the disk's text again, so a save is allowed, and it writes what the buffer shows.
    pub(super) fn resolve_held(&mut self, choice: Resolve, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        let State::Ready {
            preview,
            body: Body::Code {
                editor,
                local: Some(local),
            },
        } = &mut self.state
        else {
            return;
        };
        let Some(disk) = local.held.take() else {
            return;
        };
        let on_disk = disk.text.clone().unwrap_or_default();
        let text = match choice {
            Resolve::KeepYours => None,
            Resolve::TakeTheirs => Some(on_disk.clone()),
            Resolve::KeepBoth => Some(
                merge::merge(
                    preview.text.as_deref().unwrap_or_default(),
                    &editor.read(cx).value(),
                    &on_disk,
                )
                .text,
            ),
        };
        if let Some(text) = text {
            replace_keeping_view(editor, &text, window, cx);
        }
        *preview = disk;
        local.disk = DiskState::Current;
        local.set_dirty(!matches_text(editor.read(cx), &on_disk), cx);
        self.discard = None;
        self.notice = None;
        cx.notify();
    }
}

/// Replace the buffer's text, the caret at its line and column and the view where it was: the view never scrolls
/// under the person.
fn replace_keeping_view(editor: &Entity<EditorState>, text: &str, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let cursor = editor.cursor_position();
        let scroll = editor.scroll_offset();
        editor.replace_all(text, window, cx);
        let offset = editor.text().position_to_offset(&cursor);
        editor.set_selected_range(offset..offset, cx);
        editor.set_scroll_offset(scroll, cx);
    });
}

fn matches_text(editor: &EditorState, expected: &str) -> bool {
    editor.text() == expected
}

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;
