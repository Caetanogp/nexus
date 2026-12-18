//! The session's file tree, local editor tabs, and a preview for other files.
//! The filter keeps matching paths with their folders open. Server files are listed and read through
//! the server's workbench (`server.rs`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::files;

pub use super::file_lifetime::Guard as FilesGuard;
use super::file_lifetime::{Guard, Lifetime};
use super::language_server::Servers;
use super::{INSET, Place, field_fill, note};
use crate::file_icons::FileIcon;
use crate::palette::Palette;

mod explorer_resize;
pub mod recent;
mod tabs;
mod vim;
mod vim_keys;
use explorer_resize::MAX_EXPLORER_SHARE;
use tabs::{SavedTabs, Tabs};

const ROW: f32 = 26.;
/// How much of an ignored row shows.
const IGNORED_OPACITY: f32 = 0.5;
/// The most files "Show all" lists: past it the tree would cost more to build on each click than it is worth.
const MAX_ALL: usize = 250_000;

/// One row of the tree as it shows: a folder or a file, at its depth.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    path: String,
    name: String,
    depth: usize,
    folder: bool,
    /// The file's git status letter, or a folder's mark for changes inside it.
    status: Option<char>,
    /// Git ignores it: the row shows dimmed, and a filter never lists it.
    ignored: bool,
}

/// The status map's letter for an entry git ignores (`git status`'s `!!`). A wholly ignored folder's key ends in "/".
const IGNORED: char = '!';

/// Plain navigation state; no UI entities, callbacks, tasks or native handles.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct FilesState {
    pub query: String,
    pub all: bool,
    pub expanded: HashSet<String>,
    pub scroll_top: usize,
    explorer_width: Option<f32>,
    explorer_closed: bool,
    tabs: SavedTabs,
}

type Read = (Result<(Arc<Vec<String>>, bool), String>, HashMap<String, char>);
#[cfg(test)]
type ListReply = futures::channel::oneshot::Receiver<Read>;

pub struct Files {
    lifetime: Lifetime,
    #[cfg(test)]
    pending_list: Option<ListReply>,
    place: Place,
    files: Arc<Vec<String>>,
    truncated: bool,
    /// The person asked for every file, past [`files::MAX_FILES`] (up to [`MAX_ALL`]).
    all: bool,
    status: HashMap<String, char>,
    expanded: HashSet<String>,
    rows: Vec<Row>,
    loading: bool,
    error: Option<SharedString>,
    tabs: Tabs,
    ide: bool,
    explorer_width: Option<f32>,
    explorer_open: bool,
    servers: Servers,
    completions: Option<Entity<super::file_view::completion::Project>>,
    /// "Filter files", and what it holds.
    filter: Option<Entity<InputState>>,
    query: String,
    _filter: Option<Subscription>,
    scroll: UniformListScrollHandle,
    _load: Option<Task<()>>,
    /// "Vim mode" (Settings › App): IDE mode's editor takes vim's keys (`vim_keys.rs`).
    vim_on: bool,
    vim: vim::Vim,
    /// The editor `vim`'s mode belongs to: another one starts in Normal mode.
    vim_for: Option<EntityId>,
    _vim: [Subscription; 2],
}

impl Files {
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(place: Place, window: &mut Window, cx: &mut Context<Self>) -> Files {
        Self::restore(place, FilesState::default(), Arc::new(|| true), window, cx)
    }

    pub fn restore(place: Place, state: FilesState, guard: Guard, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::for_workspace(place, state, guard, None, window, cx)
    }

    pub fn for_workspace(
        place: Place,
        state: FilesState,
        guard: Guard,
        account: Option<crate::gateway::account::AccountGateway>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut files = Self::unread(place, state, guard, account, window, cx);
        files.refresh(cx);
        files
    }

    fn unread(
        place: Place,
        state: FilesState,
        guard: Guard,
        account: Option<crate::gateway::account::AccountGateway>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let lifetime = Lifetime::new(guard);
        let servers = Servers::new(lifetime.guard());
        let completions = account
            .filter(|_| crate::services::config::ide_beta_enabled() && matches!(&place, Place::Here(Ok(_))))
            .map(|account| cx.new(|_| super::file_view::completion::Project::new(account, lifetime.guard())));
        let filter = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Filter files");
            input.set_value(state.query.clone(), window, cx);
            input
        });
        let events = cx.subscribe(&filter, |this: &mut Files, input, event: &InputEvent, cx| {
            if this.is_current() && matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().to_string();
                this.rebuild();
                cx.notify();
            }
        });
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item_strict(state.scroll_top, ScrollStrategy::Top);
        let mut files = Self {
            lifetime,
            #[cfg(test)]
            pending_list: None,
            place,
            files: Arc::default(),
            truncated: false,
            all: state.all,
            status: HashMap::new(),
            expanded: state.expanded,
            rows: Vec::new(),
            loading: false,
            error: None,
            tabs: Tabs::default(),
            ide: false,
            explorer_width: state.explorer_width,
            explorer_open: !state.explorer_closed,
            servers,
            completions,
            filter: Some(filter),
            query: state.query,
            _filter: Some(events),
            scroll,
            _load: None,
            vim_on: false,
            vim: vim::Vim::default(),
            vim_for: None,
            _vim: Self::watch_vim(cx),
        };
        files.restore_tabs(state.tabs, window, cx);
        files
    }
    #[cfg(test)]
    pub(crate) fn fixture_list(
        place: Place,
        state: FilesState,
        guard: Guard,
        pending: ListReply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut files = Self::unread(place, state, guard, None, window, cx);
        files.pending_list = Some(pending);
        files.refresh(cx);
        files
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_paths(&self) -> Option<&[String]> {
        if self.loading || self.error.is_some() || !self.is_current() {
            return None;
        }
        Some(self.files.as_slice())
    }
    /// The path of the file open in the viewer, as it was opened.
    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_open_path(&self, cx: &App) -> Option<String> {
        Some(self.tabs.current()?.read(cx).fixture_path().to_owned())
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_preview_text(&self, cx: &App) -> Option<String> {
        if !self.is_current() {
            return None;
        }
        self.tabs.current()?.read(cx).fixture_preview_text().map(str::to_owned)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn fixture_preview(&self) -> Option<Entity<super::file_view::FileView>> {
        self.tabs.current().cloned()
    }

    pub fn is_current(&self) -> bool {
        self.lifetime.current()
    }
    pub fn is_retired(&self) -> bool {
        self.lifetime.retired()
    }
    pub fn snapshot(&self, cx: &App) -> FilesState {
        FilesState {
            query: self
                .filter
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_else(|| self.query.clone()),
            all: self.all,
            expanded: self.expanded.clone(),
            scroll_top: {
                let scroll = self.scroll.0.borrow();
                scroll
                    .deferred_scroll_to_item
                    .as_ref()
                    .map(|request| request.item_index)
                    .unwrap_or_else(|| scroll.base_handle.logical_scroll_top().0)
            },
            explorer_width: self.explorer_width,
            explorer_closed: !self.explorer_open,
            tabs: self.tabs.snapshot(cx),
        }
    }
    pub fn retain(&mut self, cx: &mut Context<Self>) -> FilesState {
        let saved = self.snapshot(cx);
        self.retire(cx);
        saved
    }
    pub fn retire(&mut self, cx: &mut Context<Self>) {
        if self.is_retired() {
            return;
        }
        self.lifetime.retire();
        self._load = None;
        self._filter = None;
        self.filter = None;
        self.completions = None;
        self.tabs.retire(cx);
        self.files = Arc::default();
        self.status.clear();
        self.rows.clear();
        self.error = None;
        self.loading = false;
        cx.notify();
    }

    /// The presentation changes without replacing the tree, tabs or their editors.
    pub fn set_ide(&mut self, ide: bool, cx: &mut Context<Self>) {
        if self.ide != ide {
            self.ide = ide;
            cx.notify();
        }
    }

    fn ide_source(&self, cx: &App) -> Option<&Entity<super::file_view::FileView>> {
        let view = self.tabs.current()?;
        (self.ide && view.read(cx).visible_editor().is_some()).then_some(view)
    }

    pub fn selected_code(&self, window: &Window, cx: &App) -> Option<super::file_view::CodeSelection> {
        self.ide_source(cx)?.read(cx).selected_code(window, cx)
    }

    pub fn is_ide(&self) -> bool {
        self.ide
    }

    pub fn ide_explorer_open(&self) -> bool {
        self.ide && self.explorer_open
    }

    pub fn set_ide_explorer_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.explorer_open != open {
            self.explorer_open = open;
            cx.notify();
        }
    }

    /// The tool was shown: the tree's filter takes the keys when there is no open file.
    pub fn focus_filter(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.current().is_none() {
            self.focus_explorer(window, cx);
        }
    }

    pub fn focus_explorer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(filter) = &self.filter {
            filter.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    pub fn focus_editor_area(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(file) = self.tabs.current() {
            file.update(cx, |file, cx| file.focus_source(window, cx));
            return true;
        }
        if (!self.ide || self.explorer_open) && self.filter.is_some() {
            self.focus_explorer(window, cx);
            return true;
        }
        false
    }

    /// Whether the tree's filter currently has the keys.
    pub fn filter_focused(&self, window: &Window, cx: &App) -> bool {
        self.filter
            .as_ref()
            .is_some_and(|filter| filter.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Whether the last read failed and no file is open: there is nothing to show.
    pub fn failed(&self) -> bool {
        self.error.is_some() && self.tabs.current().is_none()
    }

    /// List the files and their git status again, off the UI thread.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        let permit = self.lifetime.next();
        let read = self.list_read(permit.guard(), cx);
        self.loading = true;
        self._load = Some(cx.spawn(async move |this, cx| {
            let (list, status) = read.await;
            let _ = this.update(cx, |this, cx| {
                if !permit.current() {
                    return;
                }
                this.loading = false;
                match list {
                    Ok((files, truncated)) => {
                        this.error = None;
                        this.files = files;
                        this.truncated = truncated;
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                this.status = status;
                this.rebuild();
                cx.notify();
            });
        }));
    }

    /// The session's machine answers again after it slept or its connection dropped: list the files again, and read
    /// what could not be read meanwhile. Unsaved edits stay.
    pub fn recover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh(cx);
        for view in self.tabs.views() {
            view.update(cx, |view, cx| view.recover(window, cx));
        }
    }

    fn list_read(&mut self, valid: Guard, cx: &mut Context<Self>) -> Task<Read> {
        #[cfg(test)]
        if let Some(read) = self.pending_list.take() {
            return cx
                .background_executor()
                .spawn(async move { read.await.expect("fixture list reply must be completed") });
        }
        let all = self.all;
        match &self.place {
            Place::Here(Err(error)) => Task::ready((Err(error.clone()), HashMap::new())),
            Place::Here(Ok(folder)) => {
                let dir = folder.path.clone();
                cx.background_executor().spawn(async move {
                    if !valid() {
                        return (Err("This Files view is no longer active.".into()), HashMap::new());
                    }
                    let list = if all { list_all(&dir) } else { files::read(&dir) };
                    let list = list.map(|list| (list.files, list.truncated));
                    let mut status = git_status(&dir);
                    status.extend(ignored(&dir).into_iter().map(|path| (path, IGNORED)));
                    (list, status)
                })
            }
            Place::Server(server) => {
                let server = server.clone();
                cx.background_executor().spawn(async move {
                    if !valid() {
                        return (Err("This Files view is no longer active.".into()), HashMap::new());
                    }
                    let (list, status) = futures::join!(server.files(), server.status());
                    (list.map(|(files, truncated)| (Arc::new(files), truncated)), status)
                })
            }
        }
    }

    fn rebuild(&mut self) {
        self.rows = rows(&self.files, &self.expanded, &self.status, &self.query);
    }

    /// A click on row `ix`: a folder opens or closes; a file opens as the preview tab, and a double click pins it.
    fn click(&mut self, ix: usize, double: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        let Some(row) = self.rows.get(ix).cloned() else {
            return;
        };
        // An ignored folder's files are not listed, and a deleted file has nothing to read.
        if row.ignored && row.folder || row.status == Some('D') && !row.folder {
            return;
        }
        if row.folder {
            if !self.expanded.remove(&row.path) {
                self.expanded.insert(row.path);
            }
            self.rebuild();
        } else if double {
            self.open_file(row.path, window, cx);
        } else {
            self.preview_file(row.path, window, cx);
        }
        cx.notify();
    }

    /// Open `path` in the viewer, read where the session runs.
    pub(crate) fn open_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.open_at(path, None, window, cx);
    }

    /// Whether the filter holds text: every folder shows open.
    fn filtering(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn show_all(&mut self, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        self.all = true;
        self.refresh(cx);
        cx.notify();
    }
}

/// Every file of `dir` up to [`MAX_ALL`], as [`files::read`] lists them (git's tracked and untracked-not-ignored, or a
/// walk that skips hidden folders and build output) but without its cap.
fn list_all(dir: &Path) -> Result<files::FileList, String> {
    const SKIPPED: &[&str] = &["node_modules", "target", "dist", "build", "__pycache__"];
    if !dir.is_dir() {
        return Err(format!("{} is not a folder.", dir.display()));
    }
    let git = Command::new("git")
        .args([
            "-c",
            "core.fsmonitor=false",
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success());
    let mut files: Vec<String> = match git {
        Some(output) => String::from_utf8_lossy(&output.stdout)
            .split('\0')
            .filter(|path| !path.is_empty() && dir.join(path).is_file())
            .take(MAX_ALL + 1)
            .map(String::from)
            .collect(),
        None => {
            let mut files = Vec::new();
            let mut queue = std::collections::VecDeque::from([PathBuf::new()]);
            'walk: while let Some(relative) = queue.pop_front() {
                let Ok(entries) = std::fs::read_dir(dir.join(&relative)) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let Ok(kind) = entry.file_type() else { continue };
                    let path = relative.join(&name);
                    if kind.is_dir() {
                        if !name.starts_with('.') && !SKIPPED.contains(&name.as_str()) {
                            queue.push_back(path);
                        }
                    } else if kind.is_file() {
                        files.push(path.to_string_lossy().replace('\\', "/"));
                        if files.len() > MAX_ALL {
                            break 'walk;
                        }
                    }
                }
            }
            files
        }
    };
    let truncated = files.len() > MAX_ALL;
    files.truncate(MAX_ALL);
    files.sort();
    files.dedup();
    Ok(files::FileList {
        files: Arc::new(files),
        truncated,
    })
}

/// What git ignores in `dir`, as `git ls-files --directory` names it: a wholly ignored folder once, ending in "/", and
/// each other ignored file. At most [`files::MAX_FILES`]. Empty outside a repository. The local walk only: a server's
/// list drops ignored entries.
fn ignored(dir: &Path) -> Vec<String> {
    let mut command = Command::new("git");
    command
        .args([
            "-c",
            "core.fsmonitor=false",
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ])
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    let Some(output) = command.output().ok().filter(|output| output.status.success()) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|path| !path.is_empty())
        .take(files::MAX_FILES)
        .map(String::from)
        .collect()
}

/// The tree's rows: folders first, then files, each sorted by name, inside the expanded folders only. A filter keeps
/// the files whose path holds it, and shows every folder open, as the Nexus app does. Ignored entries ([`IGNORED`])
/// show dimmed and a filter skips them; a deleted file keeps its row and its D.
fn rows(files: &[String], expanded: &HashSet<String>, status: &HashMap<String, char>, filter: &str) -> Vec<Row> {
    let filtering = !filter.trim().is_empty();
    #[derive(Default)]
    struct Node {
        folders: BTreeMap<String, Node>,
        files: Vec<String>,
    }
    let listed: HashSet<&str> = files.iter().map(String::as_str).collect();
    let mut deleted: Vec<&str> = status
        .iter()
        .filter(|(path, letter)| **letter == 'D' && !listed.contains(path.as_str()))
        .map(|(path, _)| path.as_str())
        .collect();
    deleted.sort_unstable();
    let mut ignored: Vec<&str> = status
        .iter()
        .filter(|(_, letter)| **letter == IGNORED)
        .map(|(path, _)| path.as_str())
        .filter(|_| !filtering)
        .collect();
    ignored.sort_unstable();
    let mut root = Node::default();
    let shown = files
        .iter()
        .map(String::as_str)
        .chain(deleted)
        .filter(|file| files::matches_filter(file, filter))
        .chain(ignored);
    for file in shown {
        let mut node = &mut root;
        let folder = file.ends_with('/');
        let mut parts = file.trim_end_matches('/').split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() && !folder {
                node.files.push(part.to_string());
            } else {
                node = node.folders.entry(part.to_string()).or_default();
            }
        }
    }
    let is_ignored = |path: &str, folder: bool| {
        let key = if folder { format!("{path}/") } else { path.to_string() };
        status.get(&key) == Some(&IGNORED)
    };
    let changed_inside = |folder: &str| {
        let prefix = format!("{folder}/");
        status
            .iter()
            .any(|(path, letter)| *letter != IGNORED && path.starts_with(&prefix))
    };
    fn walk(
        node: &Node,
        prefix: &str,
        depth: usize,
        expanded: &HashSet<String>,
        status: &HashMap<String, char>,
        marks: &Marks<'_>,
        filtering: bool,
        out: &mut Vec<Row>,
    ) {
        for (name, child) in &node.folders {
            let path = format!("{prefix}{name}");
            let open = filtering || expanded.contains(&path);
            let ignored = (marks.ignored)(&path, true);
            out.push(Row {
                status: (!ignored && (marks.changed_inside)(&path)).then_some('•'),
                path: path.clone(),
                name: name.clone(),
                depth,
                folder: true,
                ignored,
            });
            if open {
                walk(
                    child,
                    &format!("{path}/"),
                    depth + 1,
                    expanded,
                    status,
                    marks,
                    filtering,
                    out,
                );
            }
        }
        let mut names = node.files.clone();
        names.sort();
        names.dedup();
        for name in names {
            let path = format!("{prefix}{name}");
            let ignored = (marks.ignored)(&path, false);
            out.push(Row {
                status: status.get(&path).copied().filter(|letter| *letter != IGNORED),
                path,
                name,
                depth,
                folder: false,
                ignored,
            });
        }
    }
    struct Marks<'a> {
        ignored: &'a dyn Fn(&str, bool) -> bool,
        changed_inside: &'a dyn Fn(&str) -> bool,
    }
    let marks = Marks {
        ignored: &is_ignored,
        changed_inside: &changed_inside,
    };
    let mut out = Vec::new();
    walk(&root, "", 0, expanded, status, &marks, filtering, &mut out);
    out
}

/// Each changed file's status letter, as the Nexus app shows it: M modified, A added, D deleted, R renamed, U
/// untracked. Empty outside a repository.
pub fn git_status(dir: &Path) -> HashMap<String, char> {
    let git = |args: &[&str]| {
        let mut command = Command::new("git");
        command.args(args).current_dir(dir).env("GIT_OPTIONAL_LOCKS", "0");
        // A shipped Windows build has no console, and git would open one of its own on each call.
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
        command
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    // Git names files from the repository's root; the tree, from the folder, which can be inside it.
    let Some(prefix) = git(&["rev-parse", "--show-prefix"]) else {
        return HashMap::new();
    };
    let porcelain = git(&["status", "--porcelain=v1", "-z", "--untracked-files=all", "--", "."]).unwrap_or_default();
    parse_status(&porcelain, prefix.trim())
}

fn parse_status(porcelain: &str, prefix: &str) -> HashMap<String, char> {
    let mut status = HashMap::new();
    let mut entries = porcelain.split('\0');
    while let Some(entry) = entries.next() {
        if entry.len() < 4 {
            continue;
        }
        let (code, path) = entry.split_at(3);
        let mut letters = code.chars();
        let (x, y) = (letters.next().unwrap_or(' '), letters.next().unwrap_or(' '));
        let letter = match (x, y) {
            ('?', '?') => 'U',
            ('R', _) | (_, 'R') => {
                // A rename's old path follows as its own entry.
                entries.next();
                'R'
            }
            ('A', _) => 'A',
            ('D', _) | (_, 'D') => 'D',
            _ => 'M',
        };
        if let Some(path) = path.strip_prefix(prefix) {
            status.insert(path.to_string(), letter);
        }
    }
    status
}

/// The highlighter's language for a file, from its extension (or its name, for a Makefile or a Dockerfile).
pub(super) fn language_of(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name.rsplit_once('.').map(|(_, extension)| extension).unwrap_or(name);
    match extension.to_ascii_lowercase().as_str() {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "json" | "jsonc" => "json",
        "md" | "mdx" => "markdown",
        "py" | "pyi" | "pyw" => "python",
        "go" => "go",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "css" | "scss" => "css",
        "html" | "htm" => "html",
        "sh" | "bash" | "zsh" => "bash",
        "sql" => "sql",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "java" => "java",
        "cs" => "csharp",
        "rb" => "ruby",
        "swift" => "swift",
        "kt" => "kotlin",
        "makefile" => "make",
        _ => "text",
    }
}

pub(super) fn status_color(letter: char, palette: Palette) -> Hsla {
    match letter {
        'A' | 'U' => Palette::added(),
        'D' => palette.destructive,
        'M' | 'R' => rgb(0xb07d10).into(),
        _ => palette.faint,
    }
}

impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.global::<crate::pages::Theme>().0;
        let palette = if self.ide { palette } else { palette.solid() };
        if !self.is_current() {
            self.retire(cx);
            return note("This Files view is no longer active.", palette).into_any_element();
        }
        let content = match self.tabs.current() {
            Some(view) => view.clone().into_any_element(),
            None if self.ide => note("Open a file", palette).into_any_element(),
            None => self.render_tree(palette, cx),
        };
        let editor = v_flex()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .bg(palette.background)
            .when(
                self.tabs.has_documents() || self.tabs.has_preview() || self.ide_source(cx).is_some(),
                |files| files.child(self.render_tabs(palette, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .min_h(px(0.))
                    .overflow_hidden()
                    .child(content),
            )
            .children(self.render_vim(palette, cx));
        if !self.ide {
            return editor.w_full().into_any_element();
        }
        h_flex()
            .id("ide-files")
            .debug_selector(|| "ide-files".into())
            .size_full()
            .min_w(px(0.))
            .min_h(px(0.))
            .on_drag_move(cx.listener(Self::resize_explorer))
            .when(self.explorer_open, |area| {
                area.child(
                    v_flex()
                        .id("ide-explorer")
                        .debug_selector(|| "ide-explorer".into())
                        .relative()
                        .h_full()
                        .w(relative(0.32))
                        .max_w(px(224.))
                        .when_some(self.explorer_width, |tree, width| {
                            tree.w(px(width)).max_w(relative(MAX_EXPLORER_SHARE))
                        })
                        .min_w(px(0.))
                        .flex_none()
                        .overflow_hidden()
                        .px(px(crate::frost::INSET))
                        .pb(px(crate::frost::INSET))
                        .child(
                            v_flex()
                                .id("ide-explorer-card")
                                .debug_selector(|| "ide-explorer-card".into())
                                .relative()
                                .size_full()
                                .child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .child(crate::frost::panel(crate::frost::Look::now(&palette))),
                                )
                                .child(
                                    h_flex()
                                        .h(px(crate::tokens::HEAD))
                                        .flex_none()
                                        .px(px(INSET))
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(palette.foreground)
                                        .child("Files"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h(px(0.))
                                        .overflow_hidden()
                                        .child(self.render_tree(palette, cx)),
                                ),
                        )
                        .child(Files::render_explorer_resize(cx)),
                )
            })
            .child(editor.id("ide-editor").debug_selector(|| "ide-editor".into()).flex_1())
            .into_any_element()
    }
}

impl Files {
    fn render_tree(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(error) = self.error.clone() {
            return note(error, palette).into_any_element();
        }
        if self.rows.is_empty() && !self.filtering() {
            return note(
                if self.loading {
                    "Reading the folder…"
                } else {
                    "This folder is empty."
                },
                palette,
            )
            .into_any_element();
        }
        let list = uniform_list(
            "files",
            self.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let selected_path = this
                    .tabs
                    .current()
                    .map(|file| Path::new(file.read(cx).workspace_path()));
                range
                    .filter_map(|ix| this.rows.get(ix).cloned().map(|row| (ix, row)))
                    .map(|(ix, row)| {
                        let open = row.folder && (this.filtering() || this.expanded.contains(&row.path));
                        let selected = !row.folder && selected_path == Some(Path::new(&row.path));
                        let deleted = !row.folder && row.status == Some('D');
                        h_flex()
                            .id(("file-row", ix))
                            .w_full()
                            .h(px(ROW))
                            .pl(px(INSET - 4. + 14. * row.depth as f32))
                            .pr(px(INSET))
                            .gap(px(4.))
                            .text_size(px(13.))
                            .text_color(palette.foreground)
                            .cursor_pointer()
                            // Ignored rows are dimmed (the design's "ignored rows dimmed").
                            .when(row.ignored, |row| row.opacity(IGNORED_OPACITY))
                            .when(selected, |row| row.bg(palette.selected))
                            .when(!selected, |row| row.hover(|style| style.bg(palette.hover)))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                this.click(ix, event.click_count() >= 2, window, cx)
                            }))
                            // A chevron says a folder opens; a file keeps its place so the names line up. An ignored
                            // folder's files are not listed, so it has none.
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(14.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(row.folder && !row.ignored, |slot| {
                                        slot.child(
                                            Icon::new(if open {
                                                Lucide::ChevronDown
                                            } else {
                                                Lucide::ChevronRight
                                            })
                                            .size(px(12.))
                                            .text_color(palette.faint),
                                        )
                                    }),
                            )
                            // The file type's icon: a few lookups for each row on screen (`uniform_list` builds
                            // only those), cheaper than resolving every row of a large tree on each rebuild.
                            .child(
                                img(if row.folder {
                                    FileIcon::folder(&row.path, open)
                                } else {
                                    FileIcon::file(&row.path)
                                }
                                .asset(palette.dark))
                                .flex_none()
                                .size(px(14.))
                                .mr(px(2.)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .when(deleted, |name| name.line_through().text_color(palette.faint))
                                    .child(row.name.clone()),
                            )
                            .when_some(row.status, |row_el, letter| {
                                row_el.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(status_color(letter, palette))
                                        .child(letter.to_string()),
                                )
                            })
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h(px(0.))
        .py(px(4.));
        // The filter over the tree, as the Nexus app's `wb-files-filter`.
        let filter = h_flex()
            .flex_none()
            .mx(px(INSET))
            .mt(px(8.))
            .mb(px(4.))
            .h(px(30.))
            .px(px(8.))
            .gap(px(6.))
            .rounded(px(crate::tokens::radius::CONTROL))
            .bg(field_fill(palette))
            .text_size(px(13.))
            .child(Icon::new(Lucide::Search).size(px(14.)).text_color(palette.faint))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Input::new(self.filter.as_ref().expect("current filter")).appearance(false)),
            );
        v_flex()
            .size_full()
            .child(filter)
            .child(list)
            .when(self.truncated, |view| {
                let all = self.all;
                view.child(
                    h_flex()
                        .flex_none()
                        .h(px(36.))
                        .pl(px(INSET))
                        .pr(px(INSET - 8.))
                        .gap(px(8.))
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(div().flex_1().min_w(px(0.)).truncate().child(if all {
                            format!(
                                "Showing the first {} files: the folder has more",
                                crate::ui::format::count(MAX_ALL as u64)
                            )
                        } else {
                            format!(
                                "Showing the first {} files",
                                crate::ui::format::count(files::MAX_FILES as u64)
                            )
                        }))
                        .when(!all, |footer| {
                            footer.child(
                                div()
                                    .id("files-show-all")
                                    .flex_none()
                                    .h(px(24.))
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .text_color(palette.foreground)
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .hover(|style| style.bg(palette.hover))
                                    .on_click(cx.listener(|this, _, _, cx| this.show_all(cx)))
                                    .child(if self.loading { "Reading…" } else { "Show all" }),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_tree_shows_folders_first_and_only_open_ones_inside() {
        let files = vec!["src/main.rs".to_string(), "README.md".into(), "src/lib/a.rs".into()];
        let status = HashMap::from([("src/main.rs".to_string(), 'M')]);
        let closed = rows(&files, &HashSet::new(), &status, "");
        let names: Vec<&str> = closed.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["src", "README.md"]);
        assert_eq!(closed[0].status, Some('•'));
        let open = rows(&files, &HashSet::from(["src".to_string()]), &status, "");
        let names: Vec<(&str, usize)> = open.iter().map(|row| (row.name.as_str(), row.depth)).collect();
        assert_eq!(names, [("src", 0), ("lib", 1), ("main.rs", 1), ("README.md", 0)]);
        assert_eq!(open[2].status, Some('M'));
    }

    #[test]
    fn the_filter_keeps_matching_paths_with_their_folders_open() {
        let files = vec!["src/Store.ts".to_string(), "src/view.ts".into(), "README.md".into()];
        let kept = rows(&files, &HashSet::new(), &HashMap::new(), "store");
        let names: Vec<(&str, usize)> = kept.iter().map(|row| (row.name.as_str(), row.depth)).collect();
        assert_eq!(names, [("src", 0), ("Store.ts", 1)]);
        assert!(rows(&files, &HashSet::new(), &HashMap::new(), "nothing").is_empty());
    }

    /// "ignored rows dimmed" (the explorer's design), and file search skips them.
    #[test]
    fn ignored_entries_show_dimmed_and_a_filter_skips_them() {
        let files = vec!["src/main.rs".to_string(), "README.md".into()];
        let status = HashMap::from([
            ("build/".to_string(), IGNORED),
            (".env".to_string(), IGNORED),
            ("src/gen/".to_string(), IGNORED),
        ]);
        let tree = rows(&files, &HashSet::from(["src".to_string()]), &status, "");
        let shown: Vec<(&str, bool, bool, Option<char>)> = tree
            .iter()
            .map(|row| (row.path.as_str(), row.folder, row.ignored, row.status))
            .collect();
        assert_eq!(
            shown,
            [
                ("build", true, true, None),
                ("src", true, false, None),
                ("src/gen", true, true, None),
                ("src/main.rs", false, false, None),
                (".env", false, true, None),
                ("README.md", false, false, None),
            ],
            "an ignored folder is one dimmed row, and it marks no change on its parent"
        );
        for filter in ["build", "env", "gen", "s"] {
            let found = rows(&files, &HashSet::new(), &status, filter);
            assert!(found.iter().all(|row| !row.ignored), "{filter} found an ignored entry");
        }
    }

    /// "A and D in the diff colours": a deleted file keeps its row and its D.
    #[test]
    fn a_deleted_file_keeps_its_row_and_its_d() {
        let files = vec!["src/kept.rs".to_string()];
        let status = HashMap::from([("src/gone.rs".to_string(), 'D'), ("old.md".to_string(), 'D')]);
        let tree = rows(&files, &HashSet::from(["src".to_string()]), &status, "");
        let shown: Vec<(&str, Option<char>)> = tree.iter().map(|row| (row.path.as_str(), row.status)).collect();
        assert_eq!(
            shown,
            [
                ("src", Some('•')),
                ("src/gone.rs", Some('D')),
                ("src/kept.rs", None),
                ("old.md", Some('D'))
            ]
        );
        let found = rows(&files, &HashSet::new(), &status, "gone");
        assert_eq!(found.last().map(|row| row.status), Some(Some('D')));
    }

    /// The local walk: what git ignores, a wholly ignored folder once.
    #[test]
    fn the_local_walk_names_what_git_ignores() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let git = |args: &[&str]| {
            let ok = Command::new("git")
                .current_dir(root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(root.join(".gitignore"), "build/\n*.log\n").unwrap();
        std::fs::create_dir_all(root.join("build/deep")).unwrap();
        std::fs::write(root.join("build/deep/out.bin"), "x").unwrap();
        std::fs::write(root.join("run.log"), "x").unwrap();
        std::fs::write(root.join("main.rs"), "x").unwrap();
        let mut found = ignored(root);
        found.sort();
        assert_eq!(found, ["build/", "run.log"]);
        let empty = tempfile::tempdir().unwrap();
        assert!(ignored(empty.path()).is_empty(), "outside a repository");
    }

    #[test]
    fn git_status_letters() {
        let status = parse_status(
            " M app/a.rs\0?? app/b.rs\0A  app/c.rs\0 D app/d.rs\0R  app/new.rs\0app/old.rs\0",
            "app/",
        );
        assert_eq!(status.get("a.rs"), Some(&'M'));
        assert_eq!(status.get("b.rs"), Some(&'U'));
        assert_eq!(status.get("c.rs"), Some(&'A'));
        assert_eq!(status.get("d.rs"), Some(&'D'));
        assert_eq!(status.get("new.rs"), Some(&'R'));
        assert_eq!(status.get("old.rs"), None);
    }
}

#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod vim_tests;
