//! Open a file or search the current session or IDE project folder.
//! The picker and search open results in Files at the requested line.
//! Without a folder, project search filters sessions in the sidebar.

use crate::workspace::glass::FloatingGround;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::project_files::{self, SearchMatch, SearchResult};

use super::project_files::{
    PICKER_LIMIT, group_matches, in_folder, in_name, match_ranges, match_span, offered, pick_files, picker_query,
};
use super::slash::mention::FileIndex;
use super::{View, Workspace, side_pane::Scope};
use crate::file_icons::FileIcon;
use crate::motion;
use crate::palette::Palette;
use crate::side::Place;
use crate::side::files::recent::recent_then_changed;

/// How long typing must pause before a search runs (`SEARCH_DELAY_MS`).
const SEARCH_DELAY: Duration = Duration::from_millis(250);
const WIDTH: f32 = 640.;
const TOP: f32 = 96.;

/// Which of the two the overlay is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// Ctrl+P: a file by name.
    Files,
    /// Ctrl+Shift+F: the lines that hold the text.
    Search,
}

/// What the overlay asks of the workspace.
pub(super) enum PickerEvent {
    /// Open `path` (relative to the session's folder) at `line` (from 1) in the Files tool.
    Open {
        path: String,
        line: Option<u32>,
    },
    Close,
    /// Project search's text and Match case, kept for its next open, as an editor's search keeps its last query.
    Searched {
        text: String,
        case_sensitive: bool,
    },
}

/// One row the cursor reaches.
#[derive(Debug, Clone, PartialEq)]
enum Pick {
    File(String),
    Line { path: String, line: u32 },
}

pub(super) struct FilePicker {
    mode: Mode,
    place: Place,
    input: Entity<InputState>,
    text: String,
    case_sensitive: bool,
    /// The folder's files, and whether the list was cut; None while they are read.
    files: Option<Result<(Arc<FileIndex>, bool), String>>,
    /// Files the open-files limit closed in this session, newest first (`side::files::recent`).
    recent: Vec<String>,
    /// The folder's git-changed files that can open (not deleted), by path.
    changed: Vec<String>,
    /// How many of the rows show under Changed, after the recently closed ones: only while nothing is typed.
    changed_rows: usize,
    /// The picker's rows for `text`: with nothing typed, the first [`FilePicker::recent_rows`] are recently closed.
    shown: Vec<String>,
    /// The last search's answer and the key (case and text) it is for.
    found: Option<(String, Result<SearchResult, String>)>,
    cursor: usize,
    scroll: ScrollHandle,
    _input: Subscription,
    _work: Option<Task<()>>,
    _search: Option<Task<()>>,
}

impl EventEmitter<PickerEvent> for FilePicker {}

impl FilePicker {
    pub(super) fn new(
        mode: Mode,
        place: Place,
        (text, case_sensitive): (String, bool),
        recent: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FilePicker {
        let placeholder = match mode {
            Mode::Files => "Find a file by name (add :42 for a line)…",
            Mode::Search => "Search the folder's files…",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let text = if mode == Mode::Search { text } else { String::new() };
        input.update(cx, |state, cx| {
            state.set_value(text.clone(), window, cx);
            state.focus(window, cx);
        });
        let subscription = cx.subscribe_in(&input, window, |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                let text = state.read(cx).value().to_string();
                if text != this.text {
                    this.typed(text, cx);
                }
            }
        });
        let mut picker = FilePicker {
            mode,
            place,
            input,
            text,
            case_sensitive,
            files: None,
            recent,
            changed: Vec::new(),
            changed_rows: 0,
            shown: Vec::new(),
            found: None,
            cursor: 0,
            scroll: ScrollHandle::new(),
            _input: subscription,
            _work: None,
            _search: None,
        };
        match mode {
            Mode::Files => picker.list(cx),
            Mode::Search => picker.search(cx),
        }
        picker
    }

    /// Read the folder's files, off the UI thread: each open lists them again, so files an agent just wrote show.
    fn list(&mut self, cx: &mut Context<Self>) {
        type Listed = (Result<(Arc<Vec<String>>, bool), String>, HashMap<String, char>);
        let read: Task<Listed> = match &self.place {
            Place::Here(Err(error)) => Task::ready((Err(error.clone()), HashMap::new())),
            Place::Here(Ok(folder)) => {
                let dir = folder.path.clone();
                cx.background_executor().spawn(async move {
                    let list = nexus_workbench::files::list(&dir).map(|list| (list.files, list.truncated));
                    (list, crate::side::files::git_status(&dir))
                })
            }
            Place::Server(server) => {
                let server = server.clone();
                cx.background_executor().spawn(async move {
                    let (list, status) = futures::join!(server.files(), server.status());
                    (list.map(|(files, truncated)| (Arc::new(files), truncated)), status)
                })
            }
        };
        self._work = Some(cx.spawn(async move |this, cx| {
            let (read, status) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.changed = changed_files(&status);
                this.files = Some(read.map(|(files, truncated)| (Arc::new(FileIndex::new(files)), truncated)));
                this.rank();
                cx.notify();
            });
        }));
    }

    fn rank(&mut self) {
        self.changed_rows = 0;
        self.shown = match &self.files {
            Some(Ok((index, _))) if self.text.trim().is_empty() => {
                // Closed files still in the folder come first, then the changed ones.
                let recent: Vec<String> = self
                    .recent
                    .iter()
                    .filter(|path| index.paths.contains(path))
                    .cloned()
                    .collect();
                self.recent = recent;
                self.changed.retain(|path| index.paths.contains(path));
                let (rows, changed) =
                    recent_then_changed(&self.recent, &self.changed, pick_files(index, &self.text, PICKER_LIMIT));
                self.changed_rows = changed;
                rows
            }
            Some(Ok((index, _))) => pick_files(index, &self.text, PICKER_LIMIT),
            _ => Vec::new(),
        };
        self.cursor = 0;
        self.scroll.scroll_to_item(0);
    }

    /// How many of the rows are recently closed files, under their heading: only while nothing is typed.
    fn recent_rows(&self) -> usize {
        if self.mode == Mode::Files && self.text.trim().is_empty() {
            self.recent.len()
        } else {
            0
        }
    }

    /// How many rows show under Changed: only while nothing is typed.
    fn changed_rows(&self) -> usize {
        if self.mode == Mode::Files && self.text.trim().is_empty() {
            self.changed_rows
        } else {
            0
        }
    }

    fn key(&self) -> String {
        format!("{}\n{}", self.case_sensitive, self.text)
    }

    /// Search once typing pauses; nothing typed shows nothing.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.cursor = 0;
        self.scroll.scroll_to_item(0);
        cx.emit(PickerEvent::Searched {
            text: self.text.clone(),
            case_sensitive: self.case_sensitive,
        });
        if self.text.trim().is_empty() {
            self._search = None;
            return;
        }
        let key = self.key();
        let (query, case_sensitive) = (self.text.clone(), self.case_sensitive);
        let place = self.place.clone();
        self._search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let found = match place {
                Place::Here(Err(error)) => Err(error),
                Place::Here(Ok(folder)) => {
                    cx.background_executor()
                        .spawn(async move { project_files::search(&folder.path, &query, case_sensitive) })
                        .await
                }
                Place::Server(server) => server.search(&query, case_sensitive).await,
            };
            let _ = this.update(cx, |this, cx| {
                this.found = Some((key, found));
                this.cursor = 0;
                cx.notify();
            });
        }));
    }

    fn typed(&mut self, text: String, cx: &mut Context<Self>) {
        self.text = text;
        match self.mode {
            Mode::Files => self.rank(),
            Mode::Search => self.search(cx),
        }
        cx.notify();
    }

    fn toggle_case(&mut self, cx: &mut Context<Self>) {
        self.case_sensitive = !self.case_sensitive;
        self.search(cx);
        cx.notify();
    }

    /// The search answer for what is typed now, if it came.
    fn current(&self) -> Option<&Result<SearchResult, String>> {
        self.found
            .as_ref()
            .filter(|(key, _)| *key == self.key())
            .map(|(_, found)| found)
    }

    /// The rows the cursor reaches, in order.
    fn picks(&self) -> Vec<Pick> {
        match self.mode {
            Mode::Files => self.shown.iter().cloned().map(Pick::File).collect(),
            Mode::Search => match self.current() {
                Some(Ok(result)) => group_matches(&result.matches)
                    .into_iter()
                    .flat_map(|(path, found)| {
                        found.into_iter().map(move |hit| Pick::Line {
                            path: path.clone(),
                            line: hit.line,
                        })
                    })
                    .collect(),
                _ => Vec::new(),
            },
        }
    }

    fn open(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let (path, line) = match pick {
            Pick::File(path) => (path, picker_query(&self.text).1),
            Pick::Line { path, line } => (path, Some(line)),
        };
        cx.emit(PickerEvent::Open { path, line });
    }

    /// Up, Down, Enter and Esc while the overlay is open; whether the key was its.
    pub(super) fn key_down(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let picks = self.picks();
        let count = picks.len();
        match key {
            "escape" => cx.emit(PickerEvent::Close),
            "up" if count > 0 => self.cursor = (self.cursor + count - 1) % count,
            "down" if count > 0 => self.cursor = (self.cursor + 1) % count,
            "enter" => {
                if let Some(pick) = picks.into_iter().nth(self.cursor) {
                    self.open(pick, cx);
                }
                return true;
            }
            "up" | "down" => return true,
            _ => return false,
        }
        self.scroll.scroll_to_item(self.child_of(self.cursor));
        cx.notify();
        true
    }

    pub(super) fn mode(&self) -> Mode {
        self.mode
    }
}

/// `text` with `ranges` (bytes) marked, as the Nexus app's `<mark>` in the picker (`file-view.css`).
fn marked(text: String, ranges: &[Range<usize>], palette: Palette) -> StyledText {
    let mark = HighlightStyle {
        background_color: Some(palette.selected),
        font_weight: Some(FontWeight::MEDIUM),
        ..Default::default()
    };
    let highlights: Vec<(Range<usize>, HighlightStyle)> = ranges
        .iter()
        .filter(|range| range.start < range.end && range.end <= text.len())
        .filter(|range| text.is_char_boundary(range.start) && text.is_char_boundary(range.end))
        .map(|range| (range.clone(), mark))
        .collect();
    StyledText::new(text).with_highlights(highlights)
}

/// The heading over the files the open-files limit closed.
const RECENTLY_CLOSED: &str = "Recently closed";
/// The heading over the folder's git-changed files.
const CHANGED: &str = "Changed";

/// The git-changed files a picker offers, by path: a deleted file has nothing to open.
fn changed_files(status: &HashMap<String, char>) -> Vec<String> {
    let mut changed: Vec<String> = status
        .iter()
        .filter(|(_, letter)| **letter != 'D')
        .map(|(path, _)| path.clone())
        .collect();
    changed.sort();
    changed
}

/// The list child of file row `cursor` when the rows sit in headed groups of `lead` sizes (Recently closed, Changed),
/// and the rest under "Files". No heading when only the rest has rows; an empty group has none.
fn grouped_child(cursor: usize, lead: &[usize]) -> usize {
    if lead.iter().all(|rows| *rows == 0) {
        return cursor;
    }
    let mut headings = 0;
    let mut start = 0;
    for &rows in lead.iter().filter(|rows| **rows > 0) {
        headings += 1;
        if cursor < start + rows {
            return cursor + headings;
        }
        start += rows;
    }
    cursor + headings + 1
}

/// A group's heading in the list, as search's file headings.
fn heading(text: impl Into<SharedString>, palette: Palette) -> AnyElement {
    div()
        .pt(px(10.))
        .px(px(12.))
        .pb(px(4.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.faint)
        .truncate()
        .child(text.into())
        .into_any_element()
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

impl FilePicker {
    fn row(&self, ix: usize, selected: bool, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        h_flex()
            .id(("file-pick", ix))
            .min_h(px(36.))
            .px(px(12.))
            .py(px(6.))
            .gap(px(10.))
            .rounded(px(6.))
            .text_size(px(13.))
            .cursor_pointer()
            .when(selected, |row| row.bg(palette.selected))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.cursor != ix {
                    this.cursor = ix;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(pick) = this.picks().into_iter().nth(ix) {
                    this.open(pick, cx);
                }
            }))
    }

    fn empty(text: impl Into<SharedString>, palette: Palette) -> Div {
        v_flex()
            .py(px(28.))
            .px(px(12.))
            .items_center()
            .text_size(px(13.))
            .text_color(palette.muted)
            .child(text.into())
    }

    fn file_rows(&self, palette: Palette, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<String>) {
        let mut rows = Vec::new();
        let foot = match &self.files {
            None => {
                rows.push(Self::empty("Listing the folder's files…", palette).into_any_element());
                return (rows, None);
            }
            Some(Err(error)) => {
                rows.push(Self::empty(error.clone(), palette).into_any_element());
                return (rows, None);
            }
            Some(Ok((_, truncated))) => truncated.then(|| {
                format!(
                    "The folder has more files than the picker lists: only the {} nearest its top.",
                    crate::ui::format::count(nexus_workbench::files::MAX_FILES as u64)
                )
            }),
        };
        if self.shown.is_empty() {
            rows.push(Self::empty("No file matches.", palette).into_any_element());
        }
        let recent = self.recent_rows();
        let changed = self.changed_rows();
        let grouped = recent + changed > 0;
        for (ix, path) in self.shown.iter().enumerate() {
            if recent > 0 && ix == 0 {
                rows.push(heading(RECENTLY_CLOSED, palette));
            }
            if changed > 0 && ix == recent {
                rows.push(heading(CHANGED, palette));
            }
            if grouped && ix == recent + changed {
                rows.push(heading("Files", palette));
            }
            let selected = ix == self.cursor;
            let ranges = match_ranges(path, &self.text);
            let cut = path.rfind('/').map_or(0, |slash| slash + 1);
            let (folder, name) = path.split_at(cut);
            rows.push(
                self.row(ix, selected, palette, cx)
                    .child(img(FileIcon::file(path).asset(palette.dark)).flex_none().size(px(16.)))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(0.))
                            .gap(px(8.))
                            .items_baseline()
                            .child(div().flex_none().max_w(relative(0.7)).truncate().child(marked(
                                name.to_string(),
                                &in_name(&ranges, path),
                                palette,
                            )))
                            .when(!folder.is_empty(), |text| {
                                text.child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(palette.faint)
                                        .child(marked(folder.to_string(), &in_folder(&ranges, path), palette)),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }
        (rows, foot)
    }

    fn search_rows(&self, palette: Palette, cx: &mut Context<Self>) -> (Vec<AnyElement>, Option<String>) {
        let mut rows = Vec::new();
        if self.text.trim().is_empty() {
            return (rows, None);
        }
        let result = match self.current() {
            None => {
                rows.push(Self::empty("Searching…", palette).into_any_element());
                return (rows, None);
            }
            Some(Err(error)) => {
                rows.push(Self::empty(error.clone(), palette).into_any_element());
                return (rows, None);
            }
            Some(Ok(result)) => result,
        };
        if result.matches.is_empty() {
            rows.push(Self::empty("Nothing in the folder's files matches.", palette).into_any_element());
            return (rows, None);
        }
        let groups = group_matches(&result.matches);
        let mut foot = format!(
            "{} in {}",
            plural(result.matches.len(), "line"),
            plural(groups.len(), "file")
        );
        if result.truncated {
            foot.push_str(". The search stopped early: make it narrower to see every match.");
        }
        let mut ix = 0;
        for (path, found) in groups {
            rows.push(heading(path, palette));
            for hit in found {
                rows.push(self.hit_row(ix, &hit, palette, cx).into_any_element());
                ix += 1;
            }
        }
        (rows, Some(foot))
    }

    fn hit_row(&self, ix: usize, hit: &SearchMatch, palette: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let text = hit.text.trim_end().to_string();
        let span = match_span(hit, &self.text, self.case_sensitive);
        self.row(ix, ix == self.cursor, palette, cx)
            .child(
                div()
                    .flex_none()
                    .min_w(px(24.))
                    .text_right()
                    .text_size(px(11.))
                    .text_color(palette.faint)
                    .child(hit.line.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .font_family("Geist Mono")
                    .text_size(px(12.))
                    .child(marked(text, span.as_slice(), palette)),
            )
    }

    /// The child each row the cursor reaches is, in the list (search's file headings are children too).
    fn child_of(&self, cursor: usize) -> usize {
        if self.mode == Mode::Files {
            return grouped_child(cursor, &[self.recent_rows(), self.changed_rows()]);
        }
        let Some(Ok(result)) = self.current() else {
            return cursor;
        };
        let mut child = 0;
        let mut seen = 0;
        for (_, found) in group_matches(&result.matches) {
            child += 1;
            if cursor < seen + found.len() {
                return child + cursor - seen;
            }
            seen += found.len();
            child += found.len();
        }
        child
    }
}

impl Render for FilePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.global::<crate::pages::Theme>().0;
        let (rows, foot) = match self.mode {
            Mode::Files => self.file_rows(palette, cx),
            Mode::Search => self.search_rows(palette, cx),
        };
        let case = self.case_sensitive;
        let head = h_flex()
            .h(px(52.))
            .pl(px(16.))
            .pr(px(14.))
            .gap(px(10.))
            .child(
                Icon::new(match self.mode {
                    Mode::Files => Lucide::File,
                    Mode::Search => Lucide::Search,
                })
                .size(px(16.))
                .text_color(palette.icon),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(15.))
                    .child(Input::new(&self.input).appearance(false)),
            )
            .when(self.mode == Mode::Search, |head| {
                head.child(
                    div()
                        .id("file-search-case")
                        .size(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(case, |button| button.bg(palette.selected))
                        .hover(|button| button.bg(palette.hover))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Match case").build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_case(cx)))
                        .child(Icon::new(Lucide::CaseSensitive).size(px(16.)).text_color(if case {
                            palette.foreground
                        } else {
                            palette.icon
                        })),
                )
            })
            .child(
                div()
                    .id("file-picker-esc")
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .bg(palette.hover)
                    .text_size(px(11.))
                    .text_color(palette.faint)
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.selected).text_color(palette.muted))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Close)))
                    .child("esc"),
            );
        let dialog = v_flex()
            .id("file-picker")
            .occlude()
            .w(px(WIDTH))
            .max_w(relative(0.94))
            .max_h((window.viewport_size().height - px(TOP + 16.)).max(px(120.)))
            .rounded(px(14.))
            .floating_ground(14., palette.pop, false, &palette)
            .shadow(palette.pop_shadow(palette.border))
            .overflow_hidden()
            .text_color(palette.foreground)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(
                div()
                    .id("file-picker-list")
                    .flex_1()
                    .min_h(px(0.))
                    .max_h(px(520.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(v_flex().px(px(6.)).pt(px(2.)).pb(px(8.)).children(rows)),
            )
            .when_some(foot, |dialog, foot| {
                // The dialog clips to a rectangle, not to its rounded corners: the foot rounds its own.
                dialog.child(
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .rounded_b(px(14.))
                        .bg(palette.hover)
                        .text_size(px(12.))
                        .text_color(palette.faint)
                        .child(foot),
                )
            });
        div()
            .id("file-picker-overlay")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .bg(palette.scrim)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Close)),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_center()
                    .pt(px(TOP))
                    .child(dialog.with_animation(
                        "file-picker-in",
                        Animation::new(motion::UI).with_easing(motion::ease_out),
                        |dialog, delta| dialog.opacity(delta).mt(px(-6. * (1. - delta))),
                    )),
            )
    }
}

/// The workspace's picker: the open one, and project search's last text and Match case.
#[derive(Default)]
pub(super) struct PickerState {
    /// The folder's scope, the picker, and what it asks.
    open: Option<(Scope, Entity<FilePicker>, Subscription)>,
    search: (String, bool),
}

impl Workspace {
    fn picker_scope(&self) -> Option<Scope> {
        match &self.view {
            View::Code(view) if !view.is_draft() => Some(Scope::Session(view.id.clone())),
            _ if self.ide_active() => self.local_ide_project().map(|id| Scope::Project(id.to_owned())),
            _ => None,
        }
    }

    /// Ctrl+P and Ctrl+Shift+F (Cmd on macOS), and the open overlay's own keys; whether the key was theirs.
    pub(super) fn file_picker_keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = &keystroke.modifiers;
        let chord = if cfg!(target_os = "macos") {
            modifiers.platform && !modifiers.control
        } else {
            modifiers.control && !modifiers.platform
        } && !modifiers.alt;
        let mode = match keystroke.key.as_str() {
            "p" if chord && !modifiers.shift => Some(Mode::Files),
            "f" if chord && modifiers.shift => Some(Mode::Search),
            _ => None,
        };
        if let Some(mode) = mode {
            if self.picker_scope().is_none() {
                return false;
            }
            self.open_file_picker(mode, window, cx);
            return true;
        }
        let Some((_, picker, _)) = &self.file_picker.open else {
            return false;
        };
        if modifiers.modified() {
            return false;
        }
        let picker = picker.clone();
        picker.update(cx, |picker, cx| picker.key_down(&keystroke.key, cx))
    }

    /// Open the picker or search over the folder on screen, when its machine offers them.
    pub(super) fn open_file_picker(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.picker_scope() else {
            return;
        };
        if self
            .file_picker
            .open
            .as_ref()
            .is_some_and(|(open, picker, _)| *open == scope && picker.read(cx).mode() == mode)
        {
            return;
        }
        let place = self.scope_place(&scope);
        if let Place::Server(server) = &place
            && !offered(Some(&server.machine))
        {
            let keys = if cfg!(target_os = "macos") {
                "⌘P and ⇧⌘F"
            } else {
                "Ctrl+P and Ctrl+Shift+F"
            };
            self.show_notice(
                format!("This machine's Nexus host cannot open or search files yet. Update it to use {keys}."),
                None,
                Duration::from_secs(6),
                cx,
            );
            return;
        }
        self.close_palette(window, cx);
        let last = self.file_picker.search.clone();
        let recent = self.side.recently_closed_files(cx);
        let picker = cx.new(|cx| FilePicker::new(mode, place, last, recent, window, cx));
        let events = cx.subscribe_in(&picker, window, |this, picker, event: &PickerEvent, window, cx| {
            if !this
                .file_picker
                .open
                .as_ref()
                .is_some_and(|(scope, open, _)| open == picker && this.picker_scope().as_ref() == Some(scope))
            {
                return;
            }
            match event {
                PickerEvent::Close => this.close_file_picker(window, cx),
                PickerEvent::Searched { text, case_sensitive } => {
                    this.file_picker.search = (text.clone(), *case_sensitive);
                }
                PickerEvent::Open { path, line } => {
                    let (path, line) = (path.clone(), *line);
                    this.close_file_picker(window, cx);
                    this.open_in_files(path, line, window, cx);
                }
            }
        });
        self.file_picker.open = Some((scope, picker, events));
        cx.notify();
    }

    fn close_file_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.file_picker.open.take().is_some() {
            self.focus_page(window, cx);
            cx.notify();
        }
    }

    pub(super) fn file_picker_open(&self) -> bool {
        self.file_picker.open.is_some()
    }

    /// The overlay over the window, while open.
    pub(super) fn render_file_picker(&mut self) -> Option<AnyElement> {
        // A picker closes when its folder leaves the screen.
        let scope = self.picker_scope();
        if self
            .file_picker
            .open
            .as_ref()
            .is_some_and(|(open, _, _)| scope.as_ref() != Some(open))
        {
            self.file_picker.open = None;
        }
        let (_, picker, _) = self.file_picker.open.as_ref()?;
        Some(deferred(picker.clone()).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn recently_closed_rows_sit_under_their_heading_and_the_rest_under_files() {
        assert_eq!(grouped_child(3, &[0, 0]), 3, "no recently closed file: no heading");
        assert_eq!(grouped_child(0, &[2, 0]), 1, "under Recently closed");
        assert_eq!(grouped_child(1, &[2, 0]), 2);
        assert_eq!(grouped_child(2, &[2, 0]), 4, "under Files");
    }

    /// "Go to file (⌘P, fuzzy, recent first)": Recent, then Changed, then Files, each under its heading.
    #[test]
    fn changed_rows_sit_between_recent_and_files() {
        assert_eq!(grouped_child(0, &[1, 2]), 1, "under Recently closed");
        assert_eq!(grouped_child(1, &[1, 2]), 3, "under Changed");
        assert_eq!(grouped_child(2, &[1, 2]), 4);
        assert_eq!(grouped_child(3, &[1, 2]), 6, "under Files");
        assert_eq!(grouped_child(0, &[0, 1]), 1, "Changed alone");
        assert_eq!(grouped_child(1, &[0, 1]), 3);
        let status = HashMap::from([
            ("b.rs".to_string(), 'M'),
            ("gone.rs".to_string(), 'D'),
            ("a.rs".to_string(), 'U'),
        ]);
        assert_eq!(
            changed_files(&status),
            ["a.rs", "b.rs"],
            "a deleted file has nothing to open"
        );
    }

    /// ⌘P matches on the path, fuzzily: letters in order across folders and the name.
    #[test]
    fn the_picker_matches_the_path_fuzzily() {
        let index = FileIndex::new(Arc::new(vec![
            "apps/desktop/src/side/file_view.rs".to_string(),
            "apps/desktop/src/main.rs".into(),
            "README.md".into(),
        ]));
        assert_eq!(
            pick_files(&index, "sidfv", PICKER_LIMIT),
            ["apps/desktop/src/side/file_view.rs"]
        );
        assert_eq!(
            pick_files(&index, "dskmain", PICKER_LIMIT),
            ["apps/desktop/src/main.rs"]
        );
    }
}
