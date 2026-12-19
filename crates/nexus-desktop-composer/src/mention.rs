//! Mentions in a Code session's composer, as the Nexus app's (`file-mentions.ts`, `mentions.ts`,
//! `mention-menu.tsx`): "@" (at the start or after a space) lists other sessions, each with its state, project and
//! age, then the folder's files and folders in one list (`mention/files.rs`); "#" (or "!", GitLab's sign) lists the
//! repository's open pull requests. The words after the sign narrow the list. Up and Down move, Enter or a click puts
//! the pick in place of what was typed, Tab on a folder lists what it holds instead, Esc closes the menu for that
//! text. While a folder's files are read the menu shows still placeholder rows, and a word that matches nothing says
//! so. The rows are drawn by the composer menus' popup (`nexus_desktop_composer::menu`), so all three menus look and behave the
//! same.
//!
//! A pick is plain text, as the Nexus app inserts it: `@src/app.ts` (`@"my notes.md"` with a space), a folder as
//! `@src/`, a session as `[Fix the login](session:t_1a2b)`, a pull request as `#123` (`!123` on GitLab). The shared
//! core reads the session links and numbers when the message is sent (nexus-workbench `mentions.rs`) and tells the
//! agent what each one is.
//!
//! The files come from nexus-workbench `files::list` (what git knows of, less what .gitignore hides, capped at 25k),
//! read off the UI thread and kept per folder, with each path's lowercase made once, so typing ranks a big repository
//! in a few milliseconds. They are asked for again when the menu opens after [`FILES_FRESH`], as the Nexus app does,
//! and the old list shows meanwhile. Pull requests come from `gh` (`mentions::pull_requests`, which keeps them 30s).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::git::PullRequestInfo;
use nexus_workbench::source_host::Host;

use gpui_kit::component::input::TextareaState;

use crate::menu::{Glyph, MenuRow, RowKind};
use nexus_desktop_models::code_sessions::{CodeSession, Status};
use nexus_desktop_ui::file_icons::FileIcon;

mod files;
use files::{Entry, MentionFiles, last_part, parent};

pub mod pills;

/// How many files the "@" menu lists (`MENU_LIMIT`).
pub const FILE_LIMIT: usize = 50;
/// How many sessions it lists above the files, typed and with nothing typed yet (`SESSION_LIMIT`, `RECENT_SESSIONS`).
const SESSION_LIMIT: usize = 5;
const RECENT_SESSIONS: usize = 3;
/// How many pull requests the "#" menu lists (`PR_LIMIT`).
const PR_LIMIT: usize = 30;
/// A folder's files are asked for again when the menu opens this long after they were (the core keeps them 10s).
const FILES_FRESH: Duration = Duration::from_secs(10);
/// And its pull requests (the core keeps them 30s).
const PRS_FRESH: Duration = Duration::from_secs(30);

pub use nexus_desktop_models::mention_text::{MentionQuery, clamp, word_start};

/// The "@" mention being typed at `caret` (`mentionQuery`), or None. The "@" must start the text or follow a space or
/// a line break, so an email address opens nothing; `@"` (a quoted path typed by hand) is left alone.
pub fn mention_query(text: &str, caret: usize) -> Option<MentionQuery> {
    let end = clamp(text, caret);
    let start = word_start(text, end);
    let query = text[start..end].strip_prefix('@')?;
    (!query.starts_with('"')).then(|| MentionQuery {
        query: query.into(),
        start,
        end,
    })
}

/// The pull request mention being typed at `caret` (`pullRequestQuery`): "#" or "!" at the start or after a space, then
/// letters, digits, "-" or "_" up to the caret. "a#1" and "#!" open nothing.
pub fn pull_request_query(text: &str, caret: usize) -> Option<MentionQuery> {
    let end = clamp(text, caret);
    let start = word_start(text, end);
    let query = text[start..end].strip_prefix(['#', '!'])?;
    query
        .chars()
        .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
        .then(|| MentionQuery {
            query: query.into(),
            start,
            end,
        })
}

/// How a picked path reads in the message (`mentionText`).
pub fn mention_text(path: &str) -> String {
    if path.chars().any(char::is_whitespace) {
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

/// A session's title as a link's text (`linkTitle`): no brackets, parentheses, backslashes or line breaks, at most 60
/// characters.
fn link_title(title: &str) -> String {
    let spaced: String = title
        .chars()
        .map(|c| {
            if matches!(c, '[' | ']' | '(' | ')' | '\\') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let spaced = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clip(&spaced, 60);
    let clean = clean.trim();
    if clean.is_empty() {
        "session".into()
    } else {
        clean.into()
    }
}

/// `clip.ts`: at most `max` characters, the last one an ellipsis when cut.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.into();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// How a picked session reads in the message (`sessionLink`).
pub fn session_link(id: &str, title: &str) -> String {
    format!("[{}](session:{id})", link_title(title))
}

/// A pull request's number as its host writes it (`requestRef`): `#123`, or `!123` for a GitLab merge request.
pub fn request_ref(host: Host, number: u64) -> String {
    match host {
        Host::GitLab => format!("!{number}"),
        Host::GitHub => format!("#{number}"),
    }
}

/// The text with the mention `at` replaced by `token` and a space (none added when one already follows), and where the
/// caret goes: after that space (`insertToken`).
pub fn insert_token(text: &str, at: &MentionQuery, token: &str) -> (String, usize) {
    let rest = &text[at.end..];
    let spaced = rest.starts_with(char::is_whitespace);
    let inserted = if spaced { token.to_string() } else { format!("{token} ") };
    let caret = at.start
        + inserted.len()
        + if spaced {
            rest.chars().next().map_or(0, char::len_utf8)
        } else {
            0
        };
    (format!("{}{inserted}{rest}", &text[..at.start]), caret)
}

/// Put `token` in place of the word `at` in `input` (`insert_token`), the caret after it, and the focus there. Only the
/// typed word is replaced, so undo takes the pick back.
pub fn put_token<T: 'static>(
    input: &Entity<TextareaState>,
    at: &MentionQuery,
    token: &str,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let text = input.read(cx).value();
    if let Some(pill) = pills::token_of(token) {
        let following = text[at.end..].chars().next().filter(|c| c.is_whitespace());
        let after = at.start + token.len();
        let put = input.update(cx, |state, cx| {
            if let Err(error) = state.replace_range_with_token(at.start..at.end, pill, window, cx) {
                log::warn!("mention pill not inserted: {error}");
                return false;
            }
            state.set_selected_range(after..after, cx);
            if following.is_none() {
                state.replace(" ".to_string(), window, cx);
            }
            let caret = after + following.map_or(1, char::len_utf8);
            state.set_selected_range(caret..caret, cx);
            state.focus(window, cx);
            true
        });
        if put {
            return;
        }
    }
    let (next, caret) = insert_token(&text, at, token);
    let inserted = next[at.start..next.len() - (text.len() - at.end)].to_string();
    input.update(cx, |state, cx| {
        state.set_selected_range(at.start..at.end, cx);
        state.replace(inserted, window, cx);
        state.set_selected_range(caret..caret, cx);
        state.focus(window, cx);
    });
}

/// A folder's files with each path's lowercase, made once when the list arrives.
#[derive(Default)]
pub struct FileIndex {
    pub paths: Arc<Vec<String>>,
    pub lower: Vec<String>,
}

impl FileIndex {
    pub fn new(paths: Arc<Vec<String>>) -> FileIndex {
        let lower = paths.iter().map(|path| path.to_lowercase()).collect();
        FileIndex { paths, lower }
    }
}

fn is_separator(c: char) -> bool {
    matches!(c, '/' | '-' | '_' | '.' | ' ')
}

/// How well `query` (lowercase) matches `path` as a subsequence (`fuzzyScore`), or None: each letter scores, more when
/// it starts a word (after a separator, or a capital after a small letter) or follows the one before, less the further
/// it skips ahead. Each place the first letter appears is tried as a start, and the best counts.
pub fn fuzzy_score(path: &str, query: &str) -> Option<f64> {
    let chars: Vec<char> = path.chars().collect();
    let lower: Vec<char> = chars.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let query: Vec<char> = query.chars().collect();
    let first = *query.first()?;
    let mut best: Option<f64> = None;
    for start in (0..lower.len()).filter(|&ix| lower[ix] == first) {
        // A later start can't find letters an earlier one couldn't.
        let Some(score) = score_from(&chars, &lower, &query, start) else {
            break;
        };
        if best.is_none_or(|best| score > best) {
            best = Some(score);
        }
    }
    best
}

fn score_from(chars: &[char], lower: &[char], query: &[char], start: usize) -> Option<f64> {
    let mut score = 0.;
    let mut from = start;
    let mut last = start as isize - 1;
    for &c in query {
        let at = from + lower[from..].iter().position(|&l| l == c)?;
        let before = if at > 0 { chars[at - 1] } else { '/' };
        let boundary = is_separator(before) || (before.is_ascii_lowercase() && chars[at].is_ascii_uppercase());
        score += 1. + if boundary { 3. } else { 0. } + if at as isize == last + 1 { 2. } else { 0. }
            - ((at - from) as f64 / 8.).min(3.);
        last = at as isize;
        from = at + 1;
    }
    Some(score)
}

/// How well `path` (`lower`, its lowercase) matches `q` (lowercase), or None: the tiers [`rank_files`] says. A
/// folder's path ends in a slash; its name is its last part.
fn score(path: &str, lower: &str, q: &str) -> Option<f64> {
    let name = last_part(lower);
    if q.is_empty() {
        Some(0.)
    } else if name == q {
        Some(5000.)
    } else if name.starts_with(q) {
        Some(4000.)
    } else if name.contains(q) {
        Some(3000.)
    } else if let Some(at) = lower.find(q) {
        Some(2000. - lower[..at].chars().count() as f64 / 100.)
    } else if lower.contains(q.chars().next().unwrap_or_default()) {
        // Capped, so a long query never lifts a scattered match above one that contains it.
        fuzzy_score(path.strip_suffix('/').unwrap_or(path), q).map(|score| score.min(1999.))
    } else {
        None
    }
}

/// Best score first; then shallower, then shorter paths (a folder's without its slash), then alphabetical order.
fn rank_order(a: (f64, &str), b: (f64, &str)) -> std::cmp::Ordering {
    let (pa, pb) = (
        a.1.strip_suffix('/').unwrap_or(a.1),
        b.1.strip_suffix('/').unwrap_or(b.1),
    );
    b.0.total_cmp(&a.0)
        .then_with(|| pa.matches('/').count().cmp(&pb.matches('/').count()))
        .then_with(|| pa.chars().count().cmp(&pb.chars().count()))
        .then_with(|| pa.cmp(pb))
}

/// The files that match `query`, best first, at most `limit` (`rankFiles`). Case aside: a name that is the query, then
/// names that start with it, names that contain it, paths that contain it (earlier is better), and last paths that
/// hold its letters in order. Inside a tier, shallower and shorter paths win, then alphabetical order. Nothing typed:
/// the files nearest the top of the folder.
pub fn rank_files(index: &FileIndex, query: &str, limit: usize) -> Vec<String> {
    let q = query.to_lowercase();
    let mut scored: Vec<(f64, usize)> = Vec::new();
    for (ix, lower) in index.lower.iter().enumerate() {
        if let Some(score) = score(&index.paths[ix], lower, &q) {
            scored.push((score, ix));
        }
    }
    let paths = &index.paths;
    let order = |a: &(f64, usize), b: &(f64, usize)| rank_order((a.0, &paths[a.1]), (b.0, &paths[b.1]));
    // Only the best `limit` are put in order: nothing typed in a 25k-file folder sorts 50, not 25k.
    if scored.len() > limit {
        scored.select_nth_unstable_by(limit, order);
        scored.truncate(limit);
    }
    scored.sort_unstable_by(order);
    scored.into_iter().map(|(_, ix)| paths[ix].clone()).collect()
}

/// The sessions the "@" menu offers (`rankSessions`): not `self_id`, not archived. Typed: titles that start with the
/// query, then those with a word that does, then those that contain it, newest first inside each, at most
/// [`SESSION_LIMIT`]. Nothing typed: the [`RECENT_SESSIONS`] last worked in.
pub fn rank_sessions<'a>(
    sessions: impl IntoIterator<Item = &'a CodeSession>,
    query: &str,
    self_id: Option<&str>,
) -> Vec<&'a CodeSession> {
    let q = query.to_lowercase();
    let mut scored: Vec<(u8, &CodeSession)> = Vec::new();
    for session in sessions {
        if Some(session.id.as_str()) == self_id || session.archived {
            continue;
        }
        let title = session.title.to_lowercase();
        let tier = if q.is_empty() || title.starts_with(&q) {
            0
        } else if title
            .split(|c: char| c.is_whitespace() || matches!(c, '/' | '.' | '_' | '-'))
            .any(|word| word.starts_with(&q))
        {
            1
        } else if title.contains(&q) {
            2
        } else {
            continue;
        };
        scored.push((tier, session));
    }
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.updated_at.cmp(&a.1.updated_at)));
    let limit = if q.is_empty() { RECENT_SESSIONS } else { SESSION_LIMIT };
    scored.into_iter().take(limit).map(|(_, session)| session).collect()
}

/// The sessions part of the "@" menu: [`rank_sessions`], each with its state, its project's name and its age at
/// `now_ms`.
pub fn session_rows(sessions: &[(&CodeSession, &str)], query: &str, self_id: Option<&str>, now_ms: i64) -> Vec<Choice> {
    rank_sessions(sessions.iter().map(|(session, _)| *session), query, self_id)
        .into_iter()
        .map(|session| {
            let project = sessions
                .iter()
                .find(|(listed, _)| std::ptr::eq(*listed, session))
                .map_or("", |(_, project)| project);
            Choice {
                hint: project.into(),
                end: nexus_desktop_sessions::code::age(session.updated_at, now_ms),
                token: session_link(&session.id, &session.title),
                status: Some(session.status),
                ..Choice::row(Kind::Session, session.title.clone())
            }
        })
        .collect()
}

/// How many still rows stand for the files while they are read.
const LOADING_ROWS: usize = 3;

/// The files part of the "@" menu for `query`: files and folders ranked together. A query that names a folder and
/// ends in a slash lists that folder ("This folder" first, to insert it whole), then what it holds. While `files` is
/// None (being read) it is [`LOADING_ROWS`] placeholders; when nothing matches a typed query, one note that says so in
/// `place`, the folder's name.
pub fn file_rows(files: Option<&MentionFiles>, query: &str, place: &str) -> Vec<Choice> {
    let Some(files) = files else {
        return (0..LOADING_ROWS).map(|_| Choice::row(Kind::Loading, "")).collect();
    };
    let rows: Vec<Choice> = match files.folder(query) {
        Some(folder) => std::iter::once(Choice {
            end: files_label(files.count(folder)),
            token: mention_text(folder),
            ..Choice::row(Kind::Folder, "This folder")
        })
        .chain(files.children(folder, FILE_LIMIT).into_iter().map(Choice::entry))
        .collect(),
        None => files.rank(query, FILE_LIMIT).into_iter().map(Choice::entry).collect(),
    };
    if rows.is_empty() && !query.is_empty() {
        return vec![Choice::row(Kind::Note, no_match(query, place))];
    }
    rows
}

/// The pull requests the "#" menu offers (`rankPullRequests`): digits match the number's start (`#12` finds 12 and
/// 123), words the title or the branch. The list's own order (newest first) is kept.
pub fn rank_pull_requests<'a>(prs: &'a [PullRequestInfo], query: &str) -> Vec<&'a PullRequestInfo> {
    let q = query.to_lowercase();
    let digits = !q.is_empty() && q.chars().all(|c| c.is_ascii_digit());
    prs.iter()
        .filter(|pr| {
            q.is_empty()
                || if digits {
                    pr.number.to_string().starts_with(&q)
                } else {
                    pr.title.to_lowercase().contains(&q) || pr.head.to_lowercase().contains(&q)
                }
        })
        .take(PR_LIMIT)
        .collect()
}

/// What a row is: the menu groups rows by it, under a small label, each with its glyph (`KINDS`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Session,
    File,
    Folder,
    PullRequest,
    /// Why the list is empty: not a pick.
    Note,
    /// A still row while the folder's files are read: not a pick.
    Loading,
}

impl Kind {
    pub fn pickable(self) -> bool {
        !matches!(self, Kind::Note | Kind::Loading)
    }

    /// The group the row shows under: files and folders share one.
    fn group(self) -> &'static str {
        match self {
            Kind::Session => "Sessions",
            Kind::File | Kind::Folder | Kind::Note | Kind::Loading => "Files",
            Kind::PullRequest => "Pull requests",
        }
    }
}

/// One row of the menu, and what a pick puts in the message.
#[derive(Clone, Debug)]
pub struct Choice {
    pub kind: Kind,
    pub name: String,
    /// Dimmed after the name: a file's or folder's own folder, a session's project, a pull request's title.
    pub hint: String,
    /// After the hint: a session's age, a folder's file count.
    pub end: String,
    pub token: String,
    /// What Tab puts in place of the query instead of `token`: a folder's `@path/`, to list what it holds.
    pub open: Option<String>,
    /// A session's state, drawn as its dot.
    pub status: Option<Status>,
}

impl Choice {
    fn row(kind: Kind, name: impl Into<String>) -> Choice {
        Choice {
            kind,
            name: name.into(),
            hint: String::new(),
            end: String::new(),
            token: String::new(),
            open: None,
            status: None,
        }
    }

    fn file(path: &str) -> Choice {
        Choice {
            hint: parent(path).trim_end_matches('/').into(),
            token: mention_text(path),
            ..Choice::row(Kind::File, last_part(path))
        }
    }

    /// A folder (`path` with its slash) that holds `files`. Tab opens it, unless its path has a space: a quoted
    /// mention is not a query.
    fn folder(path: &str, files: usize) -> Choice {
        Choice {
            hint: parent(path).trim_end_matches('/').into(),
            end: files_label(files),
            token: mention_text(path),
            open: (!path.chars().any(char::is_whitespace)).then(|| format!("@{path}")),
            ..Choice::row(Kind::Folder, format!("{}/", last_part(path)))
        }
    }

    fn entry(entry: Entry) -> Choice {
        match entry {
            Entry::File(path) => Choice::file(&path),
            Entry::Folder(path, files) => Choice::folder(&path, files),
        }
    }
}

/// "1 file", "412 files".
pub fn files_label(files: usize) -> String {
    if files == 1 {
        "1 file".into()
    } else {
        format!("{files} files")
    }
}

/// What the menu says when nothing matches `query` in the folder named `folder`.
pub fn no_match(query: &str, folder: &str) -> String {
    format!("Nothing named “{query}” in {folder}. Type a path from the folder’s top, or press Esc.")
}

/// What Enter (`tab` false) or Tab does with the highlighted row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Put this in place of the query, and a space.
    Insert(String),
    /// Put this in place of the query, and keep the menu open on it: a folder's contents.
    Open(String),
}

/// What `tab` or Enter does with `choice`: Tab opens a folder, any other key or row inserts. None for a row that is
/// not a pick.
pub fn pick_of(choice: &Choice, tab: bool) -> Option<Pick> {
    if !choice.kind.pickable() {
        return None;
    }
    Some(match (&choice.open, tab) {
        (Some(open), true) => Pick::Open(open.clone()),
        _ => Pick::Insert(choice.token.clone()),
    })
}

/// A folder's list, and when it was read.
struct Loaded<T> {
    value: T,
    at: Instant,
}

/// The menu's state between frames.
#[derive(Default)]
pub struct MentionState {
    active: usize,
    /// The query the highlight is for (sign's place and the words): another starts again at the top.
    key: Option<(usize, String)>,
    /// The composer's text when Esc closed the menu, or a pick filled it.
    dismissed: RefCell<Option<String>>,
    files: RefCell<HashMap<PathBuf, Loaded<Arc<MentionFiles>>>>,
    prs: RefCell<HashMap<PathBuf, Loaded<Arc<Vec<PullRequestInfo>>>>>,
    /// Folders being read now, files and pull requests apart.
    loading: RefCell<HashSet<(PathBuf, bool)>>,
    /// Folders that a frame found missing or stale: render reads them (it has the context to spawn on).
    wanted: RefCell<Vec<(PathBuf, bool)>>,
    /// The open view's folder: (session or project id, its folder).
    folder: RefCell<Option<(String, Option<PathBuf>)>>,
    /// The last rows made: (folder, query start, query, pull requests?, files list's age) and the choices.
    rows: RefCell<Option<(RowsKey, Arc<Vec<Choice>>)>>,
    scroll: ScrollHandle,
}

type RowsKey = (PathBuf, usize, String, bool, Option<Instant>, Option<Instant>, usize);

impl MentionState {
    /// The folder for `key` ("t:" and a session id, or "p:" and a project's), read by `resolve` only when the key
    /// changed since the last ask.
    pub fn folder_for(&self, key: String, resolve: impl FnOnce(&str) -> Option<PathBuf>) -> Option<PathBuf> {
        if let Some((cached, folder)) = &*self.folder.borrow()
            && *cached == key
        {
            return folder.clone();
        }
        let folder = resolve(&key);
        *self.folder.borrow_mut() = Some((key, folder.clone()));
        folder
    }

    /// The menu's query and rows for `text` with the caret at `caret`: an "@" or "#" word there, not dismissed, not
    /// under a selection, in a composer with a folder (`folder`), with something to list. `sessions` are the ones "@"
    /// may name, each with its project's name; `self_id` is the composer's own session, which it never lists.
    pub fn matches<'a>(
        &self,
        text: &str,
        caret: usize,
        selected: bool,
        folder: impl FnOnce() -> Option<PathBuf>,
        sessions: impl FnOnce() -> Vec<(&'a CodeSession, &'a str)>,
        self_id: Option<&str>,
    ) -> Option<(MentionQuery, Arc<Vec<Choice>>)> {
        let state = self;
        {
            let mut dismissed = state.dismissed.borrow_mut();
            match dismissed.as_deref() {
                Some(closed) if closed == text => return None,
                Some(_) => *dismissed = None,
                None => {}
            }
        }
        // A selection is not a mention being typed.
        if selected {
            return None;
        }
        let (at, prs) = match mention_query(text, caret) {
            Some(at) => (at, false),
            None => (pull_request_query(text, caret)?, true),
        };
        let folder = folder()?;
        let files_at = self.want(&folder, false);
        let prs_at = prs.then(|| self.want(&folder, true)).flatten();
        let sessions = sessions();
        let key: RowsKey = (
            folder.clone(),
            at.start,
            at.query.clone(),
            prs,
            files_at,
            prs_at,
            sessions.len(),
        );
        if let Some((cached, rows)) = &*state.rows.borrow()
            && *cached == key
        {
            return (!rows.is_empty()).then(|| (at, rows.clone()));
        }
        let mut rows = Vec::new();
        if prs {
            if let Some(list) = state.prs.borrow().get(&folder) {
                for pr in rank_pull_requests(&list.value, &at.query) {
                    let number = request_ref(pr.host, pr.number);
                    rows.push(Choice {
                        hint: pr.title.clone(),
                        token: number.clone(),
                        ..Choice::row(Kind::PullRequest, number)
                    });
                }
            }
        } else {
            rows.extend(session_rows(
                &sessions,
                &at.query,
                self_id,
                nexus_desktop_sessions::code::now_ms(),
            ));
            let files = state.files.borrow();
            let place = folder
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            rows.extend(file_rows(
                files.get(&folder).map(|loaded| &*loaded.value),
                &at.query,
                &place,
            ));
            // A session matched: the files' "nothing named" would only contradict it.
            if rows.iter().any(|row| row.kind == Kind::Session) {
                rows.retain(|row| row.kind != Kind::Note);
            }
        }
        let rows = Arc::new(rows);
        *state.rows.borrow_mut() = Some((key, rows.clone()));
        (!rows.is_empty()).then_some((at, rows))
    }

    /// When `folder`'s files (or pull requests) were read; asks for them again when they never were, or are stale.
    fn want(&self, folder: &PathBuf, prs: bool) -> Option<Instant> {
        let state = self;
        let at = if prs {
            state.prs.borrow().get(folder).map(|loaded| loaded.at)
        } else {
            state.files.borrow().get(folder).map(|loaded| loaded.at)
        };
        let fresh = if prs { PRS_FRESH } else { FILES_FRESH };
        let key = (folder.clone(), prs);
        if at.is_none_or(|at| at.elapsed() >= fresh) && !state.loading.borrow().contains(&key) {
            let mut wanted = state.wanted.borrow_mut();
            if !wanted.contains(&key) {
                wanted.push(key);
            }
        }
        at
    }

    /// Read what the last frames asked for, off the UI thread, into the state `state` finds on `T`.
    pub fn load_wanted<T: 'static>(&self, cx: &mut Context<T>, state: fn(&T) -> &MentionState) {
        let wanted = std::mem::take(&mut *self.wanted.borrow_mut());
        for (folder, prs) in wanted {
            if !self.loading.borrow_mut().insert((folder.clone(), prs)) {
                continue;
            }
            let dir = folder.clone();
            if prs {
                let read = cx.background_executor().spawn(async move {
                    let path = nexus_desktop_sessions::code_run::agent_env()
                        .remove("PATH")
                        .unwrap_or_default();
                    nexus_workbench::mentions::pull_requests(&dir, &path).unwrap_or_default()
                });
                cx.spawn(async move |this, cx| {
                    let list = read.await;
                    let _ = this.update(cx, |this, cx| {
                        let state = state(this);
                        state.loading.borrow_mut().remove(&(folder.clone(), true));
                        state.prs.borrow_mut().insert(
                            folder,
                            Loaded {
                                value: Arc::new(list),
                                at: Instant::now(),
                            },
                        );
                        cx.notify();
                    });
                })
                .detach();
            } else {
                let read = cx.background_executor().spawn(async move {
                    let files = nexus_workbench::files::list(&dir)
                        .map(|list| list.files)
                        .unwrap_or_default();
                    MentionFiles::new(files)
                });
                cx.spawn(async move |this, cx| {
                    let index = read.await;
                    let _ = this.update(cx, |this, cx| {
                        let state = state(this);
                        state.loading.borrow_mut().remove(&(folder.clone(), false));
                        state.files.borrow_mut().insert(
                            folder,
                            Loaded {
                                value: Arc::new(index),
                                at: Instant::now(),
                            },
                        );
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    /// The highlighted row for the mention `at`: another starts again at the first pick.
    pub fn active_for(&self, at: &MentionQuery, rows: &[Choice]) -> usize {
        if self.key.as_ref() == Some(&(at.start, at.query.clone())) {
            self.active.min(rows.len().saturating_sub(1))
        } else {
            rows.iter().position(|row| row.kind.pickable()).unwrap_or(0)
        }
    }

    /// Up or Down: the next pick, wrapping, scrolled into view. Notes and placeholders are passed over.
    pub fn step(&mut self, at: MentionQuery, rows: &[Choice], down: bool) {
        let active = self.active_for(&at, rows);
        self.active = next_pick(rows, active, down);
        self.key = Some((at.start, at.query));
        self.scroll.scroll_to_item(row_child(rows, self.active));
    }

    /// What Enter (`tab` false) or Tab does with the highlighted row of `rows`.
    pub fn pick_active(&self, at: &MentionQuery, rows: &[Choice], tab: bool) -> Option<Pick> {
        pick_of(rows.get(self.active_for(at, rows))?, tab)
    }

    /// Esc: the menu stays closed while the text is `text`.
    pub fn dismiss(&self, text: String) {
        *self.dismissed.borrow_mut() = Some(text);
    }

    /// A pick filled the word: the next menu starts at the top.
    pub fn picked(&mut self) {
        self.active = 0;
        self.key = None;
    }

    pub fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }
}

/// The name's bytes that match the typed word, case aside: the query's last part (after its last slash), where it
/// first appears in the name. None when the cases change the name's length (no byte offsets to share).
pub fn name_marks(name: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let needle = query.rsplit('/').next().unwrap_or_default().to_lowercase();
    let lower = name.to_lowercase();
    if needle.is_empty() || lower.len() != name.len() {
        return Vec::new();
    }
    lower
        .find(&needle)
        .map(|at| at..at + needle.len())
        .into_iter()
        .collect()
}

/// The mention menu's rows as the popup draws them: a group header over each group (files and folders share one),
/// then a glyph, the name with the letters `query` matched, the dimmed hint and the end mark.
pub fn menu_rows(rows: &[Choice], query: &str) -> Vec<MenuRow> {
    rows.iter()
        .map(|choice| {
            let icon = match choice.kind {
                Kind::Session => choice.status.map_or(Lucide::MessageSquare.into(), Glyph::Status),
                // The file's type icon. Its hint is its folder, so the folder can pick it (`.config/…`).
                Kind::File => Glyph::File(FileIcon::file(&format!("{}/{}", choice.hint, choice.name))),
                Kind::Folder => Glyph::File(FileIcon::folder(&choice.name, false)),
                Kind::PullRequest => Lucide::GitFork.into(),
                Kind::Note | Kind::Loading => Glyph::None,
            };
            let kind = match choice.kind {
                Kind::Note => RowKind::Note,
                Kind::Loading => RowKind::Placeholder,
                _ => RowKind::Pick,
            };
            let marks = match choice.kind {
                Kind::Session | Kind::File | Kind::Folder => name_marks(&choice.name, query),
                _ => Vec::new(),
            };
            MenuRow {
                group: choice.kind.group(),
                icon,
                name: choice.name.clone().into(),
                marks,
                hint: choice.hint.clone().into(),
                end: choice.end.clone().into(),
                opens: choice.open.is_some(),
                dim: false,
                kind,
                arrived: false,
            }
        })
        .collect()
}

/// Put `pick` in place of the mention `at` in `input`: a token and a space, or a folder's path to list what it holds
/// (no space, so the menu stays open on it).
pub fn put_pick<T: 'static>(
    input: &Entity<TextareaState>,
    at: &MentionQuery,
    pick: &Pick,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    match pick {
        Pick::Insert(token) => put_token(input, at, token, window, cx),
        Pick::Open(path) => input.update(cx, |state, cx| {
            state.set_selected_range(at.start..at.end, cx);
            state.replace(path.clone(), window, cx);
            let caret = at.start + path.len();
            state.set_selected_range(caret..caret, cx);
            state.focus(window, cx);
        }),
    }
}

fn row_child(rows: &[Choice], active: usize) -> usize {
    crate::menu::menu_row_child(rows.iter().map(|row| row.kind.group()), active)
}

/// The pick after (or before) `active` in `rows`, wrapping; `active` itself when it is the only one.
pub fn next_pick(rows: &[Choice], active: usize, down: bool) -> usize {
    let len = rows.len();
    (1..=len)
        .map(|step| {
            if down {
                (active + step) % len
            } else {
                (active + len * 2 - step) % len
            }
        })
        .find(|&ix| rows[ix].kind.pickable())
        .unwrap_or(active)
}

#[cfg(test)]
mod tests;
