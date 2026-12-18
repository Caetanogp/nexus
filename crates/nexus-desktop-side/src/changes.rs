//! The Code session's Changes tab, as the Nexus app's (`changes-view.tsx`): what the session
//! changed (from its checkpoints) or one of its turns, the branch against its base branch, what is not committed yet,
//! or one of the branch's newest commits, as a diff; then a commit box. The scopes' rules and reads are
//! `nexus_workbench::changes_source`'s and `diff_source`'s, shared with the Nexus app. The diff is read from git
//! directly, so it shows while the Nexus app runs the session too. A server's session reads it from the server's
//! workbench (`server.rs`). The views of the folder as it is now reload shortly after the agent writes a file. Committing
//! needs this build to run the sessions, or the session to be on a server.
//!
//! A folder that is not a repository but holds some (a project of several repositories, each checked out inside its
//! folder) shows one of them at a time, picked from a chip before the views, as the git panel picks one. A commit and
//! "Write it" go to that repository, a followed edit or a file chip shows the repository with the file, and a diff
//! comment names its file from the session's folder. The session's views (the whole session, one turn) are not offered
//! there: the workbench takes checkpoints only in a folder that is a repository. Only a folder with no repository in it
//! shows the empty state, with "Run git init".
//!
//! In a session, selected diff lines open a comment box.
//! Comments join the composer draft through `nexus_workbench::diff_comment`.
//!
//! Find (Ctrl+F, Cmd+F on macOS, while the view has focus) is the Nexus app's (`changes-find.ts`,
//! `changes-find-view.ts`): a bar over the diff, "3 of 12", Enter and Shift+Enter step, Esc closes. It finds the text in
//! the parsed lines (`nexus_workbench::find::changes_matches`), so a folded file is found too: a step opens its file
//! and scrolls to its line. Unlike the Nexus app, which marks the text itself, the diff here marks each matching line,
//! and the line of the match shown more strongly.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::diff::{
    Diff, DiffAnnotation, DiffDecoration, DiffFile, DiffLinePosition, DiffLineRange, DiffParseOptions, DiffSide,
    DiffState,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::changes_source::{self, ChangesSource as Source};
use nexus_workbench::diff_comment::{self, DiffComment, DiffLine};
use nexus_workbench::diff_source::{self, COMMIT_LIMIT, DiffTargets};
use nexus_workbench::find::{ChangesMatch, changes_matches};
use nexus_workbench::{GitState, Repo, git};

use super::changes_filter::{FilterState, PathFilter};
use super::diff_pane::DiffPane;
use super::git_identity::IdentityForm;
use super::{INSET, Place, empty_state, error_note, field_fill};
use crate::code::SessionFolder;
use crate::palette::Palette;
use crate::ui::find_bar::{Bar, find_bar, mark_colors, step};

actions!(changes, [FindInChanges]);

/// Quiet time after a file edit before the view reloads, as the Nexus app's (`EDIT_DEBOUNCE_MS`).
const EDIT_DEBOUNCE: Duration = Duration::from_millis(600);

/// The Changes tab asks the workspace to commit, draft a message, or put a diff comment in the composer.
pub enum ChangesEvent {
    /// Commit everything uncommitted as `message`: in the session's folder, or (`repo`) the repository picked inside it.
    Commit {
        message: String,
        repo: Option<String>,
    },
    /// Draft the commit message from the session's folder, or (`repo`) the repository picked inside it.
    WriteIt {
        repo: Option<String>,
    },
    Comment(DiffComment),
    /// The person scrolled, clicked or typed in the diff, or picked a view: following the agent's edits pauses
    /// (`workspace/side_pane/follow_edits.rs`).
    Touched,
    /// A setup line's fix to run in the window ("Run git init"): the workspace runs it (`setup::Fixer`).
    Fix(crate::setup::FixKey, crate::setup::Fix),
}

/// "Run git init"'s setup line, by its key.
const GIT_INIT: &str = "changes:git-init";

/// The comment box under picked lines: the lines, and what is typed.
struct CommentBox {
    range: DiffLineRange,
    /// Keep the quote stable when the agent edits and the diff reloads.
    lines: Vec<DiffLine>,
    place: Option<String>,
    input: Entity<InputState>,
    _submit: Subscription,
}

/// Find in the diff: the field, the text, every match and the one shown.
#[derive(Default)]
struct Find {
    open: bool,
    input: Option<(Entity<InputState>, Subscription)>,
    query: String,
    matches: Vec<ChangesMatch>,
    shown: Option<ChangesMatch>,
}

impl Find {
    /// "3 of 12", "No matches", or nothing with no text, as the Nexus app counts (`countLabel`).
    fn label(&self) -> String {
        count_label(&self.query, self.at(), self.matches.len())
    }

    fn at(&self) -> Option<usize> {
        let shown = self.shown?;
        self.matches.iter().position(|found| *found == shown)
    }
}

fn count_label(query: &str, at: Option<usize>, count: usize) -> String {
    if query.is_empty() {
        String::new()
    } else if count == 0 {
        "No matches".into()
    } else {
        format!("{} of {count}", at.map_or(0, |at| at + 1))
    }
}

/// Where a diff line is drawn: removed lines by the old file's number, the others by the new file's.
fn position_of(line: &DiffLine) -> Option<(DiffSide, usize)> {
    match line.sign {
        '-' => Some((DiffSide::Original, line.old?)),
        _ => Some((DiffSide::Modified, line.new?)),
    }
}

/// One read: the diff, what a commit would take, the turns with changes and the picker's base branch and commits.
struct Read {
    diff: Result<(String, bool), String>,
    uncommitted: Option<git::Stat>,
    turns: Vec<i64>,
    targets: Option<DiffTargets>,
    /// In a folder that is not a repository: the repositories directly inside it, and the one read ([`Repos`]).
    repos: Option<(Vec<Repo>, String)>,
    /// What was read: the source asked for, or in a repository inside the folder, its uncommitted changes in place of
    /// the session's views, which need checkpoints the folder has none of ([`repo_source`]).
    source: Source,
}

/// A folder that is not a git repository but holds some, as a project of several repositories does (a project folder
/// with each of its repositories checked out inside). The tab reads one of them at a time, picked from a chip before
/// the views, as the git panel does (`workspace/git_panel.rs`).
#[derive(Default)]
struct Repos {
    /// The repositories directly inside the folder, changed ones first (`nexus_workbench::child_repos`).
    list: Vec<Repo>,
    /// The one read, by its folder's name. It stays while it is in the folder; else the first in the list.
    picked: Option<String>,
    /// The chip's menu, while open.
    menu: bool,
}

pub struct Changes {
    /// The session, for its checkpoints; `None` for a project's folder outside a session, which has no session views.
    thread_id: Option<String>,
    /// Its folder here, or its server.
    place: Place,
    source: Source,
    /// The session's turns with changes, by their end events, oldest first.
    turns: Vec<i64>,
    /// The session's turn ends from its first event, to number the turns from its start; None while its transcript is
    /// not all read ([`turn_number`]).
    ends: Option<Vec<i64>>,
    /// The base branch and the newest commits, for the picker.
    targets: Option<DiffTargets>,
    /// The picker's menu, while open.
    picking: bool,
    diff: Entity<DiffState>,
    /// The diff's own cached view (`diff_pane.rs`).
    diff_pane: Entity<DiffPane>,
    /// Each file's lines, by path, for a comment's quote and range.
    lines: Vec<(SharedString, Vec<DiffLine>)>,
    /// The comment box, while open.
    comment: Option<CommentBox>,
    files: usize,
    truncated: bool,
    loading: bool,
    error: Option<SharedString>,
    /// The folder is not in a git repository and holds none: no sources to pick, no commit box, just the empty state.
    not_repo: bool,
    /// The repositories inside a folder that is not one itself; empty in a repository.
    repos: Repos,
    /// Whether a read has come back: until then nothing shows, so the git bars don't flash outside a repository.
    read_once: bool,
    /// What a commit would take: files, lines added and removed.
    uncommitted: Option<git::Stat>,
    message: Entity<InputState>,
    /// Whether this build runs the sessions, so it can commit.
    can_commit: bool,
    write_refused: Option<&'static str>,
    committing: bool,
    /// "Write it" is drafting the message.
    drafting: bool,
    commit_note: Option<SharedString>,
    /// The last commit failed because git has no name or email (`git::NO_IDENTITY`): the note offers the form.
    needs_identity: bool,
    /// The form for git's name and email, while open.
    identity: Option<IdentityForm>,
    _draft: Option<Task<()>>,
    _load: Option<Task<()>>,
    /// The reload after the agent's last file edit, while it waits.
    _edited: Option<Task<()>>,
    /// The file to scroll to once the next read lands (`focus`).
    focus: Option<String>,
    /// The file the agent edited, as its tool named it, to scroll to once the diff has it (`follow_file`).
    follow: Option<String>,
    find: Find,
    /// The path filter's rule (`changes_filter.rs`), its field, and the window that clears the field.
    filter: PathFilter,
    filter_input: Entity<InputState>,
    _filter_change: Subscription,
    window: AnyWindowHandle,
    /// Every file and its lines from the last read, before the filter: `lines` and the diff hold the kept ones.
    read_files: Vec<DiffFile>,
    read_lines: Vec<(SharedString, Vec<DiffLine>)>,
}

impl EventEmitter<ChangesEvent> for Changes {}

impl Changes {
    pub fn new(
        thread_id: Option<String>,
        place: Place,
        can_commit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Changes {
        let this = cx.entity();
        let diff = cx.new(|cx| DiffState::new(Vec::new(), cx));
        let diff_pane = cx.new(|cx| DiffPane::new(&this, &diff, cx));
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by path"));
        let filter_change = cx.subscribe_in(&filter_input, window, |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                let text = state.read(cx).value().to_string();
                this.filter_to(&text, cx);
            }
        });
        let mut changes = Changes {
            source: if thread_id.is_some() {
                Source::Session
            } else {
                Source::Uncommitted
            },
            thread_id,
            place,
            turns: Vec::new(),
            ends: None,
            targets: None,
            picking: false,
            diff,
            diff_pane,
            lines: Vec::new(),
            comment: None,
            files: 0,
            truncated: false,
            loading: false,
            error: None,
            not_repo: false,
            repos: Repos::default(),
            read_once: false,
            uncommitted: None,
            message: cx.new(|cx| InputState::new(window, cx).placeholder("Commit message")),
            can_commit,
            write_refused: None,
            committing: false,
            drafting: false,
            commit_note: None,
            needs_identity: false,
            identity: None,
            _draft: None,
            _load: None,
            _edited: None,
            focus: None,
            follow: None,
            find: Find::default(),
            filter: PathFilter::default(),
            filter_input,
            _filter_change: filter_change,
            window: window.window_handle(),
            read_files: Vec::new(),
            read_lines: Vec::new(),
        };
        changes.refresh(cx);
        changes
    }

    pub fn set_can_commit(&mut self, can_commit: bool, cx: &mut Context<Self>) {
        if self.can_commit != can_commit {
            self.can_commit = can_commit;
            cx.notify();
        }
    }

    pub fn set_write_refusal(&mut self, reason: Option<&'static str>, cx: &mut Context<Self>) {
        if self.write_refused != reason {
            self.write_refused = reason;
            cx.notify();
        }
    }

    /// The session's turn ends, to number the turns ("Turn 3"): every one from its first event, or None while its
    /// transcript is not all read (a long session reads its newest events first).
    pub fn set_turn_ends(&mut self, ends: Option<Vec<i64>>, cx: &mut Context<Self>) {
        if self.ends != ends {
            self.ends = ends;
            cx.notify();
        }
    }

    /// The agent wrote a file: a view of the folder as it is now reloads once the agent pauses, as the Nexus app's.
    pub fn agent_edited(&mut self, cx: &mut Context<Self>) {
        if !self.source.follows_edits() {
            return;
        }
        self._edited = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(EDIT_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        }));
    }

    /// Show the file the agent edited (`path`, as its tool named it): the view moves to the whole session when it
    /// shows a fixed diff (a past turn, a commit), and scrolls to the file once a read has it.
    pub fn follow_file(&mut self, path: String, cx: &mut Context<Self>) {
        // In a folder of repositories, the one with the file shows.
        let other = repo_of(&self.repos.list, &path).filter(|repo| self.repos.picked.as_deref() != Some(*repo));
        if let Some(repo) = other.map(str::to_string) {
            self.follow = Some(path);
            self.show_repo(repo, cx);
            return;
        }
        self.follow = Some(path);
        if !self.source.follows_edits() && self.thread_id.is_some() {
            self.source = Source::Session;
            self.comment = None;
            self.refresh(cx);
        }
        self.reveal_followed(cx);
    }

    /// Whether a comment box is open: following the agent's edits waits while it is.
    pub fn commenting(&self) -> bool {
        self.comment.is_some()
    }

    /// The followed file, once the diff has it: its header scrolls to the top, opened.
    fn reveal_followed(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = self.follow.as_deref() else {
            return;
        };
        let wanted = match &self.repos.picked {
            Some(repo) => match in_repo_path(wanted, repo) {
                Some(inside) => inside,
                None => return,
            },
            None => wanted,
        };
        let Some(path) = diff_path_of(self.lines.iter().map(|(path, _)| path.as_ref()), wanted) else {
            return;
        };
        self.follow = None;
        self.diff.update(cx, |state, cx| {
            if state.is_file_collapsed(&path) {
                state.set_file_collapsed(&path, false, cx);
            }
            state.scroll_to_file(&path, cx);
        });
    }

    /// "Run git init" under the empty state of a folder on this computer that is not in a git repository: it runs in
    /// the Workbench terminal, where the person sees it, and the view reads the folder again once it exits 0. A failed
    /// run shows the red ✕ with its last line and Try again.
    fn render_git_init(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let Place::Here(Ok(folder)) = &self.place else {
            return None;
        };
        let step = crate::setup::TerminalStep {
            command: "git init".into(),
            cwd: Some(folder.path.clone()),
            name: Some("git init".into()),
            installs: None,
        };
        let changes = cx.entity().downgrade();
        let fixer = crate::setup::Fixer::new(None, move |key, fix, _, cx| {
            // Once it exits 0, this view reads the folder again: Changes shows the new repository.
            if !crate::setup::state::waiting(&key, cx) {
                let refresh = changes.clone();
                crate::setup::on_done(key.clone(), cx, move |_, cx| {
                    if let Err(error) = refresh.update(cx, |changes, cx| changes.refresh(cx)) {
                        eprintln!("nexus-desktop-gpui: changes after git init: {error}");
                    }
                });
            }
            if let Err(error) = changes.update(cx, |_, cx| cx.emit(ChangesEvent::Fix(key, fix))) {
                eprintln!("nexus-desktop-gpui: git init: {error}");
            }
        });
        let line = crate::setup::SetupLine::new(GIT_INIT, Lucide::GitBranch, "This folder isn't a git repository.")
            .fix("Run git init", crate::setup::Fix::RunInTerminal(step));
        Some(div().w_full().max_w(px(380.)).child(line.render(&fixer, palette, cx)))
    }

    /// The person's own work in the view: a pending follow is dropped, and the workspace pauses following.
    fn touched(&mut self, cx: &mut Context<Self>) {
        self.follow = None;
        cx.emit(ChangesEvent::Touched);
    }

    fn pick(&mut self, source: Source, cx: &mut Context<Self>) {
        self.picking = false;
        if self.source != source {
            self.source = source;
            self.comment = None;
            self.diff.update(cx, |state, cx| state.set_selected_lines(None, cx));
            self.refresh(cx);
        }
        cx.notify();
    }

    /// Show `source`, scrolled to file `path` (relative to the folder) once it is read: a file chip at the top of an
    /// answer opens its turn on the file (`workspace/answer_links.rs`).
    pub fn focus(&mut self, source: Source, path: Option<String>, cx: &mut Context<Self>) {
        self.picking = false;
        self.source = source;
        self.follow = None;
        // In a folder of repositories, the file's own repository shows, and the diff names the file from there.
        let repo = path
            .as_deref()
            .and_then(|path| repo_of(&self.repos.list, path))
            .map(str::to_string);
        self.focus = match (&repo, path) {
            (Some(repo), Some(path)) => in_repo_path(&path, repo).map(str::to_string),
            (_, path) => path,
        };
        if let Some(repo) = repo
            && self.repos.picked.as_deref() != Some(repo.as_str())
        {
            self.repos.picked = Some(repo);
            self.targets = None;
            self.comment = None;
            self.clear_filter(cx);
        }
        self.refresh(cx);
    }

    /// The repository by this name inside the folder, as a person picks it from the chip or a followed edit lands in
    /// it. A commit picked in another repository is not in this one, so the view shows what is not committed instead.
    fn show_repo(&mut self, repo: String, cx: &mut Context<Self>) {
        self.repos.menu = false;
        if self.repos.picked.as_deref() == Some(repo.as_str()) || self.committing || self.drafting {
            cx.notify();
            return;
        }
        self.repos.picked = Some(repo);
        if matches!(self.source, Source::Commit(_)) {
            self.source = Source::Uncommitted;
        }
        self.targets = None;
        self.comment = None;
        self.commit_note = None;
        self.diff.update(cx, |state, cx| state.set_selected_lines(None, cx));
        self.clear_filter(cx);
        self.refresh(cx);
    }

    /// The person typed in the path filter: the diff keeps the files it matches.
    fn filter_to(&mut self, text: &str, cx: &mut Context<Self>) {
        let paths = self.read_files.iter().map(|file| file.path().as_ref());
        if self.filter.set_text(text, paths) {
            self.show_filtered(cx);
            self.refind(cx);
        }
    }

    /// Another repository shows: its files are not the ones the text was typed for, so the filter and its field clear.
    /// The field needs the window, which a followed edit's call does not have, so it clears once this update ends.
    fn clear_filter(&mut self, cx: &mut Context<Self>) {
        if !self.filter.has_text() {
            return;
        }
        self.filter.clear();
        let (input, window) = (self.filter_input.clone(), self.window);
        cx.defer(move |cx| {
            let cleared = window.update(cx, |_, window, cx| {
                input.update(cx, |state, cx| state.set_value("", window, cx));
            });
            if let Err(error) = cleared {
                eprintln!("nexus-desktop-gpui: clear the changes filter: {error}");
            }
        });
        self.show_filtered(cx);
    }

    /// The files read that the filter keeps, into the diff and the lines find and comments read.
    fn show_filtered(&mut self, cx: &mut Context<Self>) {
        let filter = &self.filter;
        let kept: Vec<DiffFile> = self
            .read_files
            .iter()
            .filter(|file| filter.keeps(file.path()))
            .cloned()
            .collect();
        self.lines = self
            .read_lines
            .iter()
            .filter(|(path, _)| filter.keeps(path))
            .cloned()
            .collect();
        self.diff.update(cx, |state, cx| state.set_files(kept, cx));
        cx.notify();
    }

    /// A read's files land: the filter counts them again, and the diff shows the ones it keeps.
    fn show_read(
        &mut self,
        files: Vec<DiffFile>,
        lines: Vec<(SharedString, Vec<DiffLine>)>,
        truncated: bool,
        cx: &mut Context<Self>,
    ) {
        self.filter.recount(files.iter().map(|file| file.path().as_ref()));
        self.error = None;
        self.files = files.len();
        self.truncated = truncated;
        self.read_files = files;
        self.read_lines = lines;
        self.show_filtered(cx);
    }

    /// Whether the last read failed, so there is no diff to show.
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }

    /// Read the diff again, off the UI thread, with the turns and the picker's base branch and commits.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let (thread_id, source) = (self.thread_id.clone(), self.source.clone());
        let read: Task<Option<Read>> = match &self.place {
            Place::Here(Err(error)) => {
                self.error = Some(error.clone().into());
                cx.notify();
                return;
            }
            Place::Here(Ok(folder)) => {
                let (folder, wanted) = (folder.clone(), self.repos.picked.clone());
                cx.background_executor().spawn(async move {
                    // A folder of repositories: one of them, read as a folder of its own. The session's checkpoints are
                    // taken only in a folder that is a repository, so there are no session views to read in it.
                    let (folder, thread_id, source, repos) = if git::in_repo(&folder.path) {
                        (folder, thread_id, source, None)
                    } else {
                        let list = nexus_workbench::child_repos(&folder.path);
                        let name = pick_repo(&list, wanted.as_deref())?;
                        let inside = SessionFolder {
                            path: folder.path.join(&name),
                            base: None,
                        };
                        (inside, None, repo_source(source), Some((list, name)))
                    };
                    let dir = &folder.path;
                    Some(Read {
                        diff: read_diff(thread_id.as_deref(), &folder, &source),
                        uncommitted: git::uncommitted(dir).ok(),
                        turns: thread_id
                            .as_deref()
                            .map(|thread| changes_source::changed_turns(dir, thread))
                            .unwrap_or_default(),
                        targets: Some(DiffTargets {
                            base: diff_source::base_branch(dir, folder.base.as_deref()),
                            commits: diff_source::commits(dir, COMMIT_LIMIT).unwrap_or_default(),
                        }),
                        repos,
                        source,
                    })
                })
            }
            Place::Server(server) => {
                let server = server.clone();
                cx.background_executor().spawn(async move {
                    let (diff, uncommitted, turns, targets) = futures::join!(
                        server.diff(&source),
                        server.uncommitted(),
                        server.turns(),
                        server.targets()
                    );
                    Some(Read {
                        diff,
                        uncommitted,
                        turns,
                        targets,
                        repos: None,
                        source,
                    })
                })
            }
        };
        self.loading = true;
        cx.notify();
        self._load = Some(cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.read_once = true;
                this.not_repo = read.is_none();
                let Some(read) = read else {
                    this.uncommitted = None;
                    this.repos = Repos::default();
                    this.show_read(Vec::new(), Vec::new(), this.truncated, cx);
                    return;
                };
                let (list, picked) = match read.repos {
                    Some((list, name)) => (list, Some(name)),
                    None => (Vec::new(), None),
                };
                if picked != this.repos.picked {
                    // Another repository's commits and files are not this one's.
                    this.targets = None;
                    this.clear_filter(cx);
                }
                this.repos.list = list;
                this.repos.picked = picked;
                this.source = read.source;
                this.uncommitted = read.uncommitted;
                this.turns = read.turns;
                if read.targets.is_some() {
                    this.targets = read.targets;
                }
                match read.diff.and_then(|(patch, truncated)| {
                    parse_patch(&patch, truncated).map(|files| {
                        let lines = file_lines(&files, &patch);
                        (files, lines, truncated)
                    })
                }) {
                    Ok((files, lines, truncated)) => {
                        this.show_read(files, lines, truncated, cx);
                        this.reveal_followed(cx);
                        if let Some(path) = this.focus.take() {
                            this.diff.update(cx, |state, cx| {
                                state.set_file_collapsed(&path, false, cx);
                                state.scroll_to_file(&path, cx);
                            });
                        }
                        this.refind(cx);
                    }
                    Err(error) => {
                        this.not_repo = error.contains("not a git repository");
                        this.show_read(Vec::new(), Vec::new(), this.truncated, cx);
                        this.error = Some(error.into());
                    }
                }
                cx.notify();
            });
        }));
    }

    fn on_find(&mut self, _: &FindInChanges, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
    }

    /// Open find, or take the focus back to its field, with its text picked.
    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in changes"));
            let subscription = cx.subscribe_in(&input, window, |this, state, event: &InputEvent, _, cx| match event {
                InputEvent::Change => {
                    let query = state.read(cx).value().to_string();
                    if query != this.find.query {
                        this.find.query = query;
                        this.refind(cx);
                    }
                }
                InputEvent::PressEnter { shift, .. } => this.find_step(if *shift { -1 } else { 1 }, cx),
                _ => {}
            });
            self.find.input = Some((input, subscription));
        }
        self.find.open = true;
        if let Some((input, _)) = &self.find.input {
            input.update(cx, |state, cx| {
                state.select_all(window, cx);
                state.focus(window, cx);
            });
        }
        self.refind(cx);
    }

    /// Close find: its marks go, and the diff takes the focus back.
    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        self.find.open = false;
        self.find.matches.clear();
        self.find.shown = None;
        let focus = self.diff.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Find the text again in the lines read. The match shown stays when it is still there; else the first one shows.
    fn refind(&mut self, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        self.find.matches = changes_matches(self.lines.iter().map(|(_, lines)| lines.as_slice()), &self.find.query);
        if self.find.at().is_none() {
            self.find.shown = self.find.matches.first().copied();
            self.reveal_found(cx);
        }
        cx.notify();
    }

    fn find_step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.find.matches.is_empty() {
            return;
        }
        let at = step(self.find.at().unwrap_or(0), self.find.matches.len(), delta);
        self.find.shown = Some(self.find.matches[at]);
        self.reveal_found(cx);
        cx.notify();
    }

    /// The line of the match shown, with its file opened and its line drawn.
    fn place_of(&self, found: ChangesMatch) -> Option<DiffLinePosition> {
        let (path, lines) = self.lines.get(found.file)?;
        let (side, number) = position_of(lines.get(found.line)?)?;
        Some(DiffLinePosition::new(path.clone(), side, number))
    }

    fn reveal_found(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.find.shown.and_then(|found| self.place_of(found)) else {
            return;
        };
        self.diff.update(cx, |state, cx| state.scroll_to_line(place, cx));
    }

    /// Each matching line's mark, the line of the match shown in the stronger colour.
    fn find_marks(&self) -> Vec<DiffDecoration> {
        if !self.find.open {
            return Vec::new();
        }
        let (plain, strong) = mark_colors();
        let shown = self.find.shown.and_then(|found| self.place_of(found));
        let mut seen = std::collections::HashSet::new();
        self.find
            .matches
            .iter()
            .filter(|found| seen.insert((found.file, found.line)))
            .filter_map(|found| self.place_of(*found))
            .map(|place| {
                let color = if Some(&place) == shown.as_ref() { strong } else { plain };
                DiffDecoration::new(DiffLineRange::new(
                    place.path().clone(),
                    place.side(),
                    place.line(),
                    place.line(),
                ))
                .with_background(color)
            })
            .collect()
    }

    fn render_find(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        find_bar(
            Bar {
                input: self.find.input.as_ref().map(|(input, _)| input.clone()),
                label: self.find.label(),
                none: !self.find.query.is_empty() && self.find.matches.is_empty(),
                empty: self.find.matches.is_empty(),
                step: |this: &mut Changes, delta, cx| this.find_step(delta, cx),
                close: |this: &mut Changes, window, cx| this.close_find(window, cx),
                footer: None,
                options: None,
            },
            palette,
            cx,
        )
    }

    /// Open the comment box under `range`'s last line. Only a session's diff takes comments: they go to its agent.
    fn open_comment(&mut self, range: DiffLineRange, window: &mut Window, cx: &mut Context<Self>) {
        if self.thread_id.is_none() {
            return;
        }
        let lines = self.picked(&range).to_vec();
        if !lines.iter().any(diff_comment::pickable) {
            return;
        }
        let label = diff_comment::range_label(&lines);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(format!("Comment on {label}")));
        let submit = cx.subscribe_in(
            &input,
            window,
            |this: &mut Changes, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.add_comment(window, cx);
                }
            },
        );
        input.update(cx, |state, cx| state.focus(window, cx));
        self.comment = Some(CommentBox {
            range,
            lines,
            place: self.source.comment_place(),
            input,
            _submit: submit,
        });
        cx.notify();
    }

    /// The lines `range` picks, in its file's diff.
    fn picked(&self, range: &DiffLineRange) -> &[DiffLine] {
        let side = |side: DiffSide| match side {
            DiffSide::Original => diff_comment::Side::Old,
            DiffSide::Modified => diff_comment::Side::New,
        };
        self.lines
            .iter()
            .find(|(path, _)| path == range.path())
            .map(|(_, lines)| {
                diff_comment::lines_between(
                    lines,
                    side(range.side()),
                    range.start(),
                    side(range.end_side()),
                    range.end(),
                )
            })
            .unwrap_or_default()
    }

    /// "Add comment": the comment on the picked lines goes to the composer, and the box and the pick close.
    fn add_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.comment else {
            return;
        };
        let text = open.input.read(cx).value().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        // The agent works in the session's folder: a file in a repository inside it is named from there.
        let path = match &self.repos.picked {
            Some(repo) => format!("{repo}/{}", open.range.path()),
            None => open.range.path().to_string(),
        };
        let Some(comment) = diff_comment::make_comment(&path, &open.lines, &text, &id, open.place.as_deref()) else {
            return;
        };
        cx.emit(ChangesEvent::Comment(comment));
        self.cancel_comment(window, cx);
    }

    fn cancel_comment(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.comment = None;
        self.diff.update(cx, |state, cx| state.set_selected_lines(None, cx));
        cx.notify();
    }

    /// Where the comment box goes: under its last line.
    fn comment_at(&self) -> Option<DiffAnnotation> {
        let range = &self.comment.as_ref()?.range;
        Some(DiffAnnotation::line(
            "diff-comment",
            DiffLinePosition::new(range.path().clone(), range.end_side(), range.end()),
        ))
    }

    /// The comment box.
    fn comment_box(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(open) = self.comment.as_ref() else {
            return div().into_any_element();
        };
        let can = !open.input.read(cx).value().trim().is_empty();
        let button = |id: &'static str, label: &'static str, primary: bool| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .text_size(px(12.5))
                .cursor_pointer()
                .when(primary, |button| {
                    button
                        .bg(palette.primary)
                        .text_color(palette.primary_foreground)
                        .when(!can, |button| button.opacity(0.4))
                })
                .when(!primary, |button| {
                    button
                        .border_1()
                        .border_color(palette.border)
                        .hover(|style| style.bg(palette.hover))
                })
                .child(label)
        };
        v_flex()
            .mx(px(12.))
            .mt(px(4.))
            .mb(px(6.))
            .p(px(8.))
            .gap(px(8.))
            .rounded(px(10.))
            .bg(palette.raised)
            .border_1()
            .border_color(palette.border)
            .text_size(px(13.))
            .child(Input::new(&open.input).appearance(false))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .text_color(palette.faint)
                            .child("Goes in your message as a chip"),
                    )
                    .child(
                        button("diff-comment-cancel", "Cancel", false)
                            .on_click(cx.listener(|this, _, window, cx| this.cancel_comment(window, cx))),
                    )
                    .child(button("diff-comment-add", "Add comment", true).when(can, |button| {
                        button.on_click(cx.listener(|this, _, window, cx| this.add_comment(window, cx)))
                    })),
            )
            .into_any_element()
    }

    fn commit(&mut self, cx: &mut Context<Self>) {
        if self.drafting || self.committing {
            return;
        }
        let message = self.message.read(cx).value().trim().to_string();
        if message.is_empty() {
            self.commit_note = Some("Write a commit message.".into());
            cx.notify();
            return;
        }
        self.committing = true;
        self.commit_note = None;
        self.needs_identity = false;
        let repo = self.repos.picked.clone();
        cx.emit(ChangesEvent::Commit { message, repo });
        cx.notify();
    }

    fn write_it(&mut self, cx: &mut Context<Self>) {
        if self.drafting || self.committing {
            return;
        }
        self.drafting = true;
        self.commit_note = None;
        let repo = self.repos.picked.clone();
        cx.emit(ChangesEvent::WriteIt { repo });
        cx.notify();
    }

    /// The workspace's draft of the message (None: it could not ask), into the message box; on an error the box stays
    /// as it was and the error shows under it.
    pub fn drafted(
        &mut self,
        work: Option<futures::future::LocalBoxFuture<'static, Result<nexus_workbench::draft::Draft, String>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(work) = work else {
            self.drafting = false;
            cx.notify();
            return;
        };
        let original = self.message.read(cx).value().to_string();
        self._draft = Some(cx.spawn_in(window, async move |this, cx| {
            let drafted = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.drafting = false;
                if this.message.read(cx).value().as_ref() != original {
                    cx.notify();
                    return;
                }
                match drafted {
                    Ok(draft) => this
                        .message
                        .update(cx, |input, cx| input.set_value(draft.title, window, cx)),
                    Err(error) => this.commit_note = Some(error.into()),
                }
                cx.notify();
            });
        }));
    }

    /// The workspace's answer to a commit: the folder's git state after it, or why it failed.
    pub fn committed(
        &mut self,
        answer: futures::channel::oneshot::Receiver<Result<GitState, String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self._load = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("The commit was cut off.".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                this.committing = false;
                match answer {
                    Ok(state) => {
                        this.commit_note = Some(match &state.branch {
                            Some(branch) => format!("Committed on {branch}.").into(),
                            None => "Committed.".into(),
                        });
                        this.message.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    Err(error) => {
                        this.needs_identity = error == git::NO_IDENTITY;
                        this.commit_note = Some(error.into());
                    }
                }
                this.refresh(cx);
            });
        }));
    }

    /// Open the form for git's name and email. Only for a folder on this computer: a server's git is its own.
    fn open_identity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.identity.is_none() {
            self.identity = Some(IdentityForm::new(window, cx));
        }
        cx.notify();
    }

    pub(super) fn close_identity(&mut self, cx: &mut Context<Self>) {
        self.identity = None;
        cx.notify();
    }

    /// Save the form's name and email, then commit again with the message still in the box.
    pub(super) fn save_identity(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.identity.as_mut() else {
            return;
        };
        form.save(cx, |this, saved, cx| match saved {
            Ok(()) => {
                this.identity = None;
                this.needs_identity = false;
                this.commit_note = None;
                this.commit(cx);
            }
            Err(error) => {
                if let Some(form) = this.identity.as_mut() {
                    form.failed(error);
                }
                cx.notify();
            }
        });
    }

    /// The line under the commit box: git's answer, or with a missing identity, the way to give it.
    fn render_commit_note(&self, text: SharedString, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let note = div().text_size(px(12.)).text_color(palette.muted).child(text);
        if !self.needs_identity || !matches!(self.place, Place::Here(_)) {
            return note.into_any_element();
        }
        match &self.identity {
            Some(form) => v_flex()
                .gap(px(8.))
                .child(note)
                .child(form.render(palette, cx))
                .into_any_element(),
            None => h_flex()
                .gap(px(8.))
                .child(note.flex_1().min_w(px(0.)))
                .child(
                    crate::pages::ui::button("git-identity-open", "Set name and email", palette)
                        .flex_none()
                        .on_click(cx.listener(|this, _, window, cx| this.open_identity(window, cx))),
                )
                .into_any_element(),
        }
    }

    /// The diff, its notes and its find bar: what [`DiffPane`] draws, from its own cached view.
    pub(super) fn render_diff_body(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(test)]
        tests::DIFF_BUILDS.with(|builds| builds.set(builds.get() + 1));
        let palette = cx.global::<crate::pages::Theme>().0;
        v_flex()
            .relative()
            .size_full()
            .min_h(px(0.))
            // The person's own scrolling, clicks and keys here pause following the agent's edits.
            .on_scroll(cx.listener(|this, _, _, cx| this.touched(cx)))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.touched(cx)))
            .capture_key_down(cx.listener(|this, _, _, cx| this.touched(cx)))
            .when(self.truncated, |body| {
                body.child(
                    div()
                        .px(px(12.))
                        .py(px(6.))
                        .text_size(px(12.))
                        .text_color(palette.muted)
                        .child("The diff is too large to show whole; it is cut short."),
                )
            })
            .child({
                let diff = Diff::new(&self.diff)
                    .size_full()
                    .flex_1()
                    .text_size(px(12.5))
                    .decorations(self.find_marks());
                let diff = match self.thread_id.is_some() {
                    true => {
                        let this = cx.entity().downgrade();
                        diff.on_add_annotation(move |range, window, cx| {
                            let _ = this.update(cx, |this, cx| this.open_comment(range.clone(), window, cx));
                        })
                    }
                    false => diff,
                };
                match self.comment_at() {
                    Some(at) => {
                        let this = cx.entity().downgrade();
                        diff.annotations([at]).render_annotation(move |_, _, cx| {
                            this.update(cx, |this, cx| this.comment_box(palette, cx))
                                .unwrap_or_else(|_| div().into_any_element())
                        })
                    }
                    None => diff,
                }
            })
            .when(self.find.open, |body| body.child(self.render_find(palette, cx)))
            .into_any_element()
    }

    /// What the picker calls `source`, as the Nexus app's select does.
    fn label(&self, source: &Source) -> String {
        source_label(source, &self.turns, self.ends.as_deref(), self.targets.as_ref())
    }

    /// The picker's choices, in the Nexus app's order: the session's views (with a session), then the git ones, then
    /// the newest commits with the picked one kept when it is not among them. Group headings ride along as `None`.
    fn choices(&self) -> Vec<(Option<&'static str>, Source)> {
        let mut out = Vec::new();
        // A repository inside the folder has no checkpoints of the session's: only its git views.
        if self.thread_id.is_some() && self.repos.picked.is_none() {
            out.push((None, Source::Session));
            out.extend(self.turns.iter().map(|seq| (None, Source::Turn(*seq))));
        }
        if self.targets.as_ref().is_some_and(|targets| targets.base.is_some()) {
            out.push((Some("Git"), Source::Branch));
            out.push((None, Source::Uncommitted));
        } else {
            out.push((Some("Git"), Source::Uncommitted));
        }
        let commits = self
            .targets
            .as_ref()
            .map(|targets| targets.commits.as_slice())
            .unwrap_or_default();
        let picked = match &self.source {
            Source::Commit(id) if !commits.iter().any(|commit| &commit.id == id) => Some(Source::Commit(id.clone())),
            _ => None,
        };
        let listed = picked
            .into_iter()
            .chain(commits.iter().map(|commit| Source::Commit(commit.id.clone())));
        for (n, source) in listed.enumerate() {
            out.push(((n == 0).then_some("Commits"), source));
        }
        out
    }

    /// The chip of a folder of repositories: the repository read, and a menu of the others, each with what is not
    /// committed in it, or else its branch.
    fn render_repo_picker(&self, palette: Palette, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let picked = self.repos.picked.clone()?;
        let open = self.repos.menu;
        let trigger = h_flex()
            .id("changes-repo")
            .h(px(26.))
            .px(px(8.))
            .gap(px(6.))
            .rounded(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .text_color(palette.foreground)
            .when(open, |trigger| trigger.bg(palette.selected))
            .when(!open, |trigger| trigger.hover(|style| style.bg(palette.hover)))
            .child(Icon::new(Lucide::FolderGit2).size(px(13.)).text_color(palette.muted))
            .child(div().max_w(px(160.)).truncate().child(picked.clone()))
            .child(Icon::new(Lucide::ChevronDown).size(px(12.)).text_color(palette.muted))
            .on_click(cx.listener(|this, _, _, cx| {
                this.repos.menu = !this.repos.menu;
                this.picking = false;
                this.touched(cx);
                cx.notify();
            }));
        let menu = open.then(|| {
            let rows = self.repos.list.iter().enumerate().map(|(n, repo)| {
                let name = repo.name.clone();
                crate::ui::menu::menu_row(
                    ("changes-repo-pick", n),
                    repo.name.clone().into(),
                    repo_hint(repo).map(Into::into),
                    repo.name == picked,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.show_repo(name.clone(), cx)))
            });
            div().absolute().left_0().top(px(28.)).child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            crate::ui::menu::menu_box("changes-repo-menu", 300., palette)
                                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.repos.menu = false;
                                    cx.notify();
                                }))
                                .child(crate::ui::menu::menu_label("Repositories", palette))
                                .children(rows),
                        ),
                )
                .with_priority(1),
            )
        });
        Some(div().relative().child(trigger).children(menu))
    }

    fn render_picker(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger = h_flex()
            .id("changes-source")
            .h(px(26.))
            .px(px(8.))
            .gap(px(4.))
            .rounded(px(6.))
            .text_size(px(12.))
            .cursor_pointer()
            .text_color(palette.foreground)
            .when(self.picking, |trigger| trigger.bg(palette.selected))
            .when(!self.picking, |trigger| trigger.hover(|style| style.bg(palette.hover)))
            .child(div().max_w(px(240.)).truncate().child(self.label(&self.source)))
            .child(Icon::new(Lucide::ChevronDown).size(px(12.)).text_color(palette.muted))
            .on_click(cx.listener(|this, _, _, cx| {
                this.picking = !this.picking;
                this.repos.menu = false;
                this.touched(cx);
                cx.notify();
            }));
        let newest = self.targets.as_ref().map_or(0, |targets| targets.commits.len()).max(1);
        let menu = self.picking.then(|| {
            let rows = self
                .choices()
                .into_iter()
                .enumerate()
                .flat_map(|(n, (heading, source))| {
                    let heading = heading.map(|heading| match heading {
                        "Commits" => menu_heading(format!("Commits (newest {newest})"), palette).into_any_element(),
                        other => crate::ui::menu::menu_label(other, palette).into_any_element(),
                    });
                    let picked = source == self.source;
                    let row = crate::ui::menu::menu_row(
                        ("changes-pick", n),
                        self.label(&source).into(),
                        None,
                        picked,
                        palette,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(source.clone(), cx)))
                    .into_any_element();
                    heading.into_iter().chain([row])
                });
            div().absolute().left_0().top(px(28.)).child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            crate::ui::menu::menu_box("changes-source-menu", 300., palette)
                                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                    this.picking = false;
                                    cx.notify();
                                }))
                                .children(rows),
                        ),
                )
                .with_priority(1),
            )
        });
        div().relative().child(trigger).children(menu)
    }
}

/// The files of `patch`. A patch the read cut (`truncated`) may end inside a hunk, so its last hunk is read up to the
/// cut; a whole one must match its hunk headers.
fn parse_patch(patch: &str, truncated: bool) -> Result<Vec<DiffFile>, String> {
    DiffFile::parse_with(patch, DiffParseOptions::new().truncated_hunks(truncated)).map_err(|error| error.to_string())
}

/// Each parsed file's lines, by its path, for comments: none when the two readings do not agree on the files.
fn file_lines(files: &[DiffFile], patch: &str) -> Vec<(SharedString, Vec<DiffLine>)> {
    let lines = diff_comment::parse_lines(patch);
    if lines.len() != files.len() {
        return Vec::new();
    }
    files.iter().map(|file| file.path().clone()).zip(lines).collect()
}

/// The diff's path for the followed file (relative to the folder Changes diffs, `follow_edits::in_folder`): the same
/// path, as the Nexus app's `diffPathOf`. None while the diff does not have it.
fn diff_path_of<'a>(mut paths: impl Iterator<Item = &'a str>, relative: &str) -> Option<String> {
    paths.find(|path| *path == relative).map(str::to_string)
}

/// A group heading with words made at run time ("Commits (newest 100)"), as `menu_label` draws one.
fn menu_heading(text: String, palette: Palette) -> Div {
    div()
        .px(px(10.))
        .pt(px(6.))
        .pb(px(2.))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.faint)
        .child(text)
}

/// What the picker calls `source`: "This session", "Turn 3" ([`turn_number`]), "Against origin/main", "Uncommitted
/// changes" or a commit's `a1b2c3d Subject`.
pub fn source_label(source: &Source, turns: &[i64], ends: Option<&[i64]>, targets: Option<&DiffTargets>) -> String {
    match source {
        Source::Session => "This session".into(),
        Source::Turn(seq) => match turn_number(*seq, turns, ends) {
            Some(n) => format!("Turn {n}"),
            None => "A turn".into(),
        },
        Source::Branch => match targets.and_then(|targets| targets.base.as_deref()) {
            Some(base) => format!("Against {base}"),
            None => "Against the base branch".into(),
        },
        Source::Uncommitted => "Uncommitted changes".into(),
        Source::Commit(_) => {
            let commits = targets.map(|targets| targets.commits.as_slice()).unwrap_or_default();
            changes_source::picked_commit(source, commits)
                .map(|(_, label)| label)
                .unwrap_or_default()
        }
    }
}

/// The picker's number for the changed turn that ended at event `seq`; None when `turns` does not have it. It counts
/// from the session's start (`changes_source::turn_numbers`) when `ends` holds every turn end from the session's first
/// event and each changed turn is among them. Otherwise each turn takes its place in `turns`, as the Nexus app's
/// `changes-view.tsx` does while its log is not all read. One count serves every turn, so no two share a number.
fn turn_number(seq: i64, turns: &[i64], ends: Option<&[i64]>) -> Option<usize> {
    let place = turns.iter().position(|turn| *turn == seq)? + 1;
    if let Some(ends) = ends {
        let numbers: HashMap<i64, usize> = changes_source::turn_numbers(turns, ends.iter().copied());
        if numbers.len() == turns.len() {
            return numbers.get(&seq).copied();
        }
    }
    Some(place)
}

/// What the Changes tab reads from a session's transcript: its turn ends, to number the turns, and how many file
/// writes it shows that did not fail, which grows as the agent edits (the Nexus app's `fileEdits`, by tool rows).
/// The turn ends are None when `more` says older events exist before `blocks`: counted from the transcript's first
/// read event, they would number its turns from there, not from the session's start.
pub fn transcript_marks(blocks: &[crate::code::Block], more: bool) -> (Option<Vec<i64>>, usize) {
    let mut ends = Vec::new();
    let mut edits = 0;
    for block in blocks {
        match block.inner() {
            crate::code::Block::Turn { seq, .. } => ends.push(*seq),
            crate::code::Block::Tool { name, error: None, .. }
                if changes_source::FILE_TOOLS.contains(&name.as_str()) =>
            {
                edits += 1
            }
            _ => {}
        }
    }
    ((!more).then_some(ends), edits)
}

/// A repository's hint in the chip's menu: how many files are not committed in it, or else its branch.
fn repo_hint(repo: &Repo) -> Option<String> {
    match repo.uncommitted.filter(|stat| stat.files > 0) {
        Some(stat) if stat.files == 1 => Some("1 file".into()),
        Some(stat) => Some(format!("{} files", stat.files)),
        None => repo.branch.clone(),
    }
}

/// The repository to read among `repos`: `wanted` while it is still there, else the first (a changed one when any is).
fn pick_repo(repos: &[Repo], wanted: Option<&str>) -> Option<String> {
    wanted
        .filter(|wanted| repos.iter().any(|repo| repo.name == *wanted))
        .or_else(|| repos.first().map(|repo| repo.name.as_str()))
        .map(str::to_string)
}

/// What a repository inside the folder shows for `source`. The session's views need its checkpoints, and a folder of
/// repositories has none (the workbench takes them only in a folder that is a repository), so they show what is not
/// committed in it.
fn repo_source(source: Source) -> Source {
    match source {
        Source::Session | Source::Turn(_) => Source::Uncommitted,
        other => other,
    }
}

/// The repository among `repos` that holds `path`, a path relative to the folder they are in.
fn repo_of<'a>(repos: &'a [Repo], path: &str) -> Option<&'a str> {
    let first = path.split(['/', '\\']).next()?;
    repos.iter().map(|repo| repo.name.as_str()).find(|name| *name == first)
}

/// `path`, relative to the folder, as a path in repository `repo` inside it; None for a path outside it.
fn in_repo_path<'a>(path: &'a str, repo: &str) -> Option<&'a str> {
    path.strip_prefix(repo)?.strip_prefix(['/', '\\'])
}

/// The patch for `source` in the session's folder, and whether it was cut.
fn read_diff(thread_id: Option<&str>, folder: &SessionFolder, source: &Source) -> Result<(String, bool), String> {
    let (dir, base) = (&folder.path, folder.base.as_deref());
    match (source, thread_id) {
        (Source::Session, Some(thread)) => changes_source::session_diff(dir, thread, base, None),
        (Source::Turn(seq), Some(thread)) => changes_source::session_diff(dir, thread, base, Some(*seq)),
        (Source::Session | Source::Turn(_), None) => {
            diff_source::diff(dir, &diff_source::DiffSource::Uncommitted, None)
        }
        (other, _) => match other.diff_source() {
            Some(read) => diff_source::diff(dir, &read, base),
            None => Err("Nothing to compare.".into()),
        },
    }
}

impl Render for Changes {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.global::<crate::pages::Theme>().0;
        // Outside a repository there is nothing git here to show: no sources, no commit box, one centred line.
        if !self.read_once && self.error.is_none() {
            return div().size_full().into_any_element();
        }
        if self.not_repo {
            let state = match self.render_git_init(palette, cx) {
                Some(line) => v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .px(px(24.))
                    .pb(px(40.))
                    .child(Icon::new(Lucide::GitBranch).size(px(28.)).text_color(palette.faint))
                    .child(line),
                // A server's folder: the step would run on this computer, so there is none to offer.
                None => empty_state(
                    Some(Lucide::GitBranch),
                    Some("Not a git repository"),
                    "Changes show once this folder is in a git repository.",
                    palette,
                ),
            };
            return v_flex().size_full().child(state).into_any_element();
        }
        // The chips' text lines up with the pane's first tab: 12px in, less the chip's own 8px.
        let picker = h_flex()
            .flex_none()
            .h(px(40.))
            .pl(px(INSET - 8.))
            .pr(px(INSET - 6.))
            .gap(px(4.))
            .children(self.render_repo_picker(palette, cx))
            .child(self.render_picker(palette, cx))
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(if self.loading {
                        "Reading…".to_string()
                    } else if self.error.is_some() {
                        String::new()
                    } else {
                        match self.files {
                            1 => "1 file".to_string(),
                            files => format!("{files} files"),
                        }
                    }),
            )
            .child(
                super::icon_button("changes-refresh", Lucide::RefreshCw, palette)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            );
        let body = if let Some(error) = self.error.clone() {
            error_note("changes-error", error, palette).into_any_element()
        } else if self.files == 0 && !self.loading {
            match &self.source {
                // The pane's first view, as the Nexus app's (`PaneEmpty`).
                Source::Session => empty_state(
                    Some(Lucide::FileDiff),
                    Some("No changes yet"),
                    "Edits the agent makes show here, file by file.",
                    palette,
                ),
                source => {
                    let base = self.targets.as_ref().and_then(|targets| targets.base.as_deref());
                    let note: SharedString = source.empty_note(base).into();
                    empty_state(Some(Lucide::FileDiff), None, note, palette)
                }
            }
            .into_any_element()
        } else {
            match self.filter.state() {
                FilterState::NoMatch { .. } => {
                    let line: SharedString = self.filter.no_results().unwrap_or_default().into();
                    empty_state(Some(Lucide::FileDiff), None, line, palette).into_any_element()
                }
                FilterState::Empty | FilterState::Filtering { .. } => DiffPane::element(&self.diff_pane),
            }
        };
        // The path filter, under the views, while there are files to filter or text to clear.
        let filter = (self.error.is_none() && (self.files > 0 || self.filter.has_text())).then(|| {
            h_flex()
                .flex_none()
                .gap(px(8.))
                .px(px(INSET))
                .pb(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .h(px(28.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(crate::tokens::radius::CONTROL))
                        .bg(field_fill(palette))
                        .text_size(px(12.5))
                        .child(Input::new(&self.filter_input).appearance(false)),
                )
                .children(self.filter.count_label().map(|count| {
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(count)
                }))
        });
        let stat = self.uncommitted.as_ref().filter(|stat| stat.files > 0);
        let footer = v_flex()
            .flex_none()
            .gap(px(8.))
            .px(px(INSET))
            .pt(px(8.))
            .pb(px(INSET))
            .child(
                h_flex()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .child(Icon::new(Lucide::GitCommitHorizontal).size(px(14.)))
                    .child(match stat {
                        Some(stat) => format!(
                            "{} {} to commit",
                            stat.files,
                            if stat.files == 1 { "file" } else { "files" }
                        ),
                        None => "Nothing to commit".to_string(),
                    })
                    .when_some(stat, |row, stat| {
                        row.child(
                            div()
                                .text_color(Palette::added())
                                .child(format!("+{}", stat.insertions)),
                        )
                        .child(
                            div()
                                .text_color(palette.destructive)
                                .child(format!("−{}", stat.deletions)),
                        )
                    }),
            )
            .when(self.can_commit, |footer| {
                footer.child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .h(px(30.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .rounded(px(crate::tokens::radius::CONTROL))
                                .bg(field_fill(palette))
                                .text_size(px(13.))
                                .child(Input::new(&self.message).appearance(false)),
                        )
                        .child({
                            let write = self.write_refused.is_none() && !self.drafting && !self.committing;
                            crate::ui::buttons::write_button(
                                "changes-write",
                                self.drafting,
                                write,
                                self.write_refused,
                                palette,
                            )
                            .when(write, |button| {
                                button.on_click(cx.listener(|this, _, _, cx| this.write_it(cx)))
                            })
                        })
                        .child(
                            div()
                                .id("commit")
                                .h(px(30.))
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .rounded(px(crate::tokens::radius::CONTROL))
                                .bg(palette.primary)
                                .text_color(palette.primary_foreground)
                                .text_size(px(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .when(stat.is_none() || self.committing, |button| button.opacity(0.4))
                                .when(stat.is_some() && !self.committing, |button| {
                                    button
                                        .cursor_pointer()
                                        .hover(|style| style.opacity(0.88))
                                        .on_click(cx.listener(|this, _, _, cx| this.commit(cx)))
                                })
                                .child(if self.committing { "Committing…" } else { "Commit" }),
                        ),
                )
            })
            .when(!self.can_commit, |footer| {
                footer.child(
                    div()
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child("The Nexus app runs this session: commit from there."),
                )
            })
            .children(
                self.commit_note
                    .clone()
                    .map(|text| self.render_commit_note(text, palette, cx)),
            );
        v_flex()
            .size_full()
            .key_context("Changes")
            .on_action(cx.listener(Self::on_find))
            .child(picker)
            .children(filter)
            .child(body)
            .child(footer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Source, count_label, diff_path_of, source_label, transcript_marks};
    use nexus_workbench::diff_source::{Commit, DiffTargets};

    thread_local! {
        /// How many times the diff body was built, for the test that guards what a key in the message draws.
        pub(super) static DIFF_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// A key in the commit message drew the whole tab again, diff included, so a burst of keys on a slow
    /// frame showed seconds late. The diff is its own cached view now: the message box redraws, the diff does not,
    /// and a change to the tab still redraws it.
    #[gpui_kit::test]
    fn a_key_in_the_commit_message_redraws_the_box_not_the_diff(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
                crate::palette::ThemeChoice::Light,
                gpui_kit::WindowAppearance::Light,
            )));
        });
        let (changes, cx) = cx.add_window_view(|window, cx| {
            let place = super::Place::Here(Err("test".into()));
            let mut changes = super::Changes::new(Some("t".into()), place, true, window, cx);
            changes.error = None;
            changes.read_once = true;
            changes.files = 1;
            let files = super::parse_patch(BLANK_LAST, false).unwrap_or_else(|e| panic!("{e}"));
            changes.diff.update(cx, |state, cx| state.set_files(files, cx));
            changes
        });
        cx.run_until_parked();
        let builds = DIFF_BUILDS.with(|builds| builds.get());
        assert!(builds > 0, "the diff shows");
        // The first key after the mouse turns the window to keyboard input, and GPUI draws the whole window once
        // for that (focus rings, hover), past every view's cache. A key before the box has focus makes that turn
        // here, so the count below is what each key in the message costs.
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let message = changes.read_with(cx, |changes, _| changes.message.clone());
        cx.update(|window, cx| message.update(cx, |input, cx| input.focus(window, cx)));
        cx.run_until_parked();
        let builds = DIFF_BUILDS.with(|builds| builds.get());
        cx.simulate_input("Fix");
        cx.run_until_parked();
        assert_eq!(message.read_with(cx, |input, _| input.value().to_string()), "Fix");
        assert_eq!(
            DIFF_BUILDS.with(|builds| builds.get()),
            builds,
            "typing left the diff in the cache"
        );
        changes.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        assert!(
            DIFF_BUILDS.with(|builds| builds.get()) > builds,
            "a change to the tab draws the diff again"
        );
    }

    /// A patch of 48 changed files, 7 of them under `tests/`.
    fn forty_eight_patch() -> String {
        let paths = (1..=7)
            .map(|n| format!("tests/case_{n}.rs"))
            .chain((1..=41).map(|n| format!("src/module_{n}.rs")));
        paths
            .map(|path| {
                format!(
                    "diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n\
                     @@ -1,1 +1,1 @@\n-old\n+new\n"
                )
            })
            .collect()
    }

    /// The filter field narrows the diff and the lines find reads, says "7 of 48", gives way to the No results line,
    /// and clears, field included, when another repository shows.
    #[gpui_kit::test]
    fn the_path_filter_narrows_the_diff_and_clears_on_another_repository(cx: &mut gpui_kit::TestAppContext) {
        use super::FilterState;
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(crate::pages::Theme(crate::palette::Palette::for_choice(
                crate::palette::ThemeChoice::Light,
                gpui_kit::WindowAppearance::Light,
            )));
        });
        let (changes, cx) = cx.add_window_view(|window, cx| {
            let place = super::Place::Here(Err("test".into()));
            let mut changes = super::Changes::new(None, place, true, window, cx);
            changes.read_once = true;
            let patch = forty_eight_patch();
            let files = super::parse_patch(&patch, false).unwrap_or_else(|e| panic!("{e}"));
            let lines = super::file_lines(&files, &patch);
            changes.show_read(files, lines, false, cx);
            changes.error = None;
            changes
        });
        cx.run_until_parked();
        let read = |cx: &mut gpui_kit::VisualTestContext| {
            changes.read_with(cx, |changes, cx| {
                (
                    changes.filter.state(),
                    changes.lines.len(),
                    changes.files,
                    changes.filter_input.read(cx).value().to_string(),
                )
            })
        };
        assert_eq!(
            read(cx),
            (FilterState::Empty, 48, 48, String::new()),
            "no filter: every file"
        );
        let input = changes.read_with(cx, |changes, _| changes.filter_input.clone());
        let type_in = |text: &str, cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|window, cx| {
                input.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                    state.focus(window, cx);
                })
            });
            cx.run_until_parked();
            cx.simulate_input(text);
            cx.run_until_parked();
        };
        type_in("TESTS/", cx);
        assert_eq!(read(cx).0, FilterState::Filtering { kept: 7, total: 48 });
        assert_eq!(read(cx).1, 7, "find and comments read only the kept files");
        assert_eq!(
            changes
                .read_with(cx, |changes, _| changes.filter.count_label())
                .as_deref(),
            Some("7 of 48")
        );
        type_in("billing/", cx);
        assert_eq!(read(cx).0, FilterState::NoMatch { total: 48 });
        assert_eq!(read(cx).1, 0);
        changes.update(cx, |changes, cx| changes.show_repo("other".into(), cx));
        cx.run_until_parked();
        let (state, _, _, text) = read(cx);
        assert_eq!(
            (state, text.as_str()),
            (FilterState::Empty, ""),
            "another repository clears the filter"
        );
    }

    fn repo(name: &str, files: u32, branch: Option<&str>) -> nexus_workbench::Repo {
        nexus_workbench::Repo {
            name: name.into(),
            branch: branch.map(str::to_string),
            uncommitted: Some(nexus_workbench::git::Stat {
                files,
                insertions: files,
                deletions: 0,
            }),
        }
    }

    #[test]
    fn a_folder_of_repositories_keeps_the_picked_one_while_it_is_there() {
        let repos = [repo("api", 2, Some("main")), repo("web", 0, Some("main"))];
        assert_eq!(super::pick_repo(&repos, Some("web")).as_deref(), Some("web"));
        assert_eq!(
            super::pick_repo(&repos, Some("gone")).as_deref(),
            Some("api"),
            "the first, a changed one"
        );
        assert_eq!(super::pick_repo(&repos, None).as_deref(), Some("api"));
        assert_eq!(super::pick_repo(&[], None), None, "no repository: the git init state");
    }

    #[test]
    fn a_repository_inside_the_folder_shows_its_git_views_for_the_sessions() {
        assert_eq!(super::repo_source(Source::Session), Source::Uncommitted);
        assert_eq!(super::repo_source(Source::Turn(4)), Source::Uncommitted);
        assert_eq!(super::repo_source(Source::Branch), Source::Branch);
        assert_eq!(
            super::repo_source(Source::Commit("a1b2".into())),
            Source::Commit("a1b2".into())
        );
    }

    #[test]
    fn a_file_in_the_folder_is_found_in_its_repository() {
        let repos = [repo("api", 0, None), repo("api-docs", 0, None)];
        assert_eq!(super::repo_of(&repos, "api/src/main.rs"), Some("api"));
        assert_eq!(super::repo_of(&repos, "api-docs/README.md"), Some("api-docs"));
        assert_eq!(super::repo_of(&repos, "notes.md"), None);
        assert_eq!(super::in_repo_path("api/src/main.rs", "api"), Some("src/main.rs"));
        assert_eq!(
            super::in_repo_path("api-docs/README.md", "api"),
            None,
            "not a prefix of a name"
        );
        assert_eq!(super::in_repo_path("web/a.rs", "api"), None);
    }

    #[test]
    fn the_repository_menu_says_what_is_uncommitted_or_else_the_branch() {
        assert_eq!(
            super::repo_hint(&repo("api", 1, Some("main"))).as_deref(),
            Some("1 file")
        );
        assert_eq!(
            super::repo_hint(&repo("api", 3, Some("main"))).as_deref(),
            Some("3 files")
        );
        assert_eq!(super::repo_hint(&repo("api", 0, Some("main"))).as_deref(), Some("main"));
        assert_eq!(super::repo_hint(&repo("api", 0, None)), None);
    }

    #[test]
    fn find_counts_as_the_session_find_does() {
        assert_eq!(count_label("retry", Some(2), 5), "3 of 5");
        assert_eq!(count_label("nope", None, 0), "No matches");
        assert_eq!(count_label("", None, 0), "");
    }

    /// git's diff of `notes.md` whose last line is a blank context line: one space, then the newline.
    const BLANK_LAST: &str = "diff --git a/notes.md b/notes.md\nindex 1111111..2222222 100644\n--- a/notes.md\n\
        +++ b/notes.md\n@@ -1,4 +1,4 @@\n-# Old\n+# New\n one\n two\n \n";

    #[test]
    fn patch_ending_on_a_blank_context_line_parses_whole() {
        let files = super::parse_patch(BLANK_LAST, false).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(files.len(), 1);
        assert!(!files[0].is_truncated());
        // Trimmed, as the read once returned it, the hunk is a line short of its header.
        let trimmed = super::parse_patch(BLANK_LAST.trim_end(), false)
            .map(|_| ())
            .unwrap_err();
        assert!(
            trimmed.contains("hunk ended before its declared line counts"),
            "{trimmed}"
        );
    }

    #[test]
    fn cut_patch_parses_up_to_the_cut() {
        let second = "diff --git a/b.rs b/b.rs\nindex 3333333..4444444 100644\n--- a/b.rs\n+++ b/b.rs\n\
            @@ -1,3 +1,3 @@\n-fn old() {}\n+fn new() {}\n";
        let patch = format!("{BLANK_LAST}{second}");
        assert!(
            super::parse_patch(&patch, false).is_err(),
            "a cut hunk is short of its header"
        );
        let files = super::parse_patch(&patch, true).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(files.len(), 2);
        assert!(!files[0].is_truncated() && files[1].is_truncated());
        assert_eq!((files[1].additions(), files[1].deletions()), (1, 1));
    }

    #[test]
    fn follow_edits_finds_the_edited_file_in_the_diff() {
        let paths = ["a.rs", "src/a.rs", "src/b.rs"];
        let find = |edited| diff_path_of(paths.iter().copied(), edited);
        assert_eq!(find("src/a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(find("src/b.rs").as_deref(), Some("src/b.rs"));
        assert_eq!(find("src/c.rs"), None);
        assert_eq!(find("/other-worktree/src/a.rs"), None, "only the exact relative path");
    }

    #[test]
    fn the_picker_names_each_source_as_the_nexus_app_does() {
        let targets = DiffTargets {
            base: Some("origin/main".into()),
            commits: vec![Commit {
                id: "a1b2c3d4e5".into(),
                short: "a1b2c3d".into(),
                subject: "Fix the retry".into(),
                author: "You".into(),
                time: 1,
            }],
        };
        let turns = [4, 15];
        let label = |source: Source, ends: Option<&[i64]>| source_label(&source, &turns, ends, Some(&targets));
        assert_eq!(label(Source::Session, None), "This session");
        // Numbered from the session's start once its turn ends are known, by place until then.
        assert_eq!(label(Source::Turn(15), Some(&[4, 9, 15])), "Turn 3");
        assert_eq!(label(Source::Turn(15), None), "Turn 2");
        assert_eq!(label(Source::Turn(16), None), "A turn");
        assert_eq!(label(Source::Branch, None), "Against origin/main");
        assert_eq!(
            source_label(&Source::Branch, &[], None, None),
            "Against the base branch"
        );
        assert_eq!(label(Source::Uncommitted, None), "Uncommitted changes");
        assert_eq!(
            label(Source::Commit("a1b2c3d4e5".into()), None),
            "a1b2c3d Fix the retry"
        );
        assert_eq!(label(Source::Commit("ffffeeee11".into()), None), "ffffeee");
    }

    /// A session of `turns` turns, each a message (odd event) and its end (even event), read from event `start` on.
    fn transcript(turns: i64, start: i64) -> crate::code::Transcript {
        use nexus_workbench::event::{TurnStatus, WbEvent};
        let events = (start..=turns * 2)
            .map(|seq| {
                let event = if seq % 2 == 1 {
                    WbEvent::User {
                        text: format!("Message {}", (seq + 1) / 2),
                        from: None,
                        images: Vec::new(),
                        inbox_ids: vec![],
                    }
                } else {
                    WbEvent::TurnEnd {
                        turn_id: format!("turn {}", seq / 2),
                        status: TurnStatus::Completed,
                        cost_usd: None,
                        duration_ms: 10,
                        error: None,
                        cursor: None,
                    }
                };
                (seq, 0, event)
            })
            .collect();
        crate::code::Transcript::of(events)
    }

    /// The picker's turn labels, in its order.
    fn turn_labels(turns: &[i64], read: &crate::code::Transcript) -> Vec<String> {
        let (ends, _) = transcript_marks(&read.blocks, read.more);
        turns
            .iter()
            .map(|seq| source_label(&Source::Turn(*seq), turns, ends.as_deref(), None))
            .collect()
    }

    #[test]
    fn partly_read_session_numbers_its_turns_once_and_in_order() {
        // 200 turns that each changed files; only the newest 19 are read, as a long session opens.
        let turns: Vec<i64> = (1..=200).map(|turn| turn * 2).collect();
        let read = transcript(200, 363);
        assert!(read.more);
        let labels = turn_labels(&turns, &read);
        let expected: Vec<String> = (1..=200).map(|n| format!("Turn {n}")).collect();
        assert_eq!(labels, expected);
    }

    #[test]
    fn all_read_session_counts_turns_that_changed_nothing() {
        // Turns 2 and 4 changed nothing, so they have no checkpoint; the rest keep their numbers from the start.
        let turns = [2, 6, 10];
        let read = transcript(5, 1);
        assert!(!read.more);
        assert_eq!(turn_labels(&turns, &read), ["Turn 1", "Turn 3", "Turn 5"]);
    }

    #[test]
    fn changed_turn_missing_from_the_transcript_numbers_every_turn_by_place() {
        // The transcript is all read but lacks the turn ending at event 12: mixing counts would make two "Turn 3"s.
        let turns = [2, 6, 12];
        let read = transcript(5, 1);
        assert_eq!(turn_labels(&turns, &read), ["Turn 1", "Turn 2", "Turn 3"]);
    }

    #[test]
    fn empty_session_has_no_turns_to_number() {
        let read = transcript(0, 1);
        assert_eq!(read.start, None);
        assert!(turn_labels(&[], &read).is_empty());
        assert_eq!(source_label(&Source::Turn(2), &[], Some(&[]), None), "A turn");
    }
}
