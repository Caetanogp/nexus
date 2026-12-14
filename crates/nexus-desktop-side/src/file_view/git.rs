use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use file_watch::{RecommendedWatcher, RecursiveMode, Watcher as _};
use futures::channel::mpsc;
use futures::{FutureExt as _, SinkExt as _, StreamExt as _};
use gpui_kit::component::input::{EditorState, GutterDecoration, GutterDecorationCollection, Rope};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::{git::editor as git, output_files::MAX_TEXT};

use super::super::{file_lifetime::Permit, files::status_color};
use super::{Body, FileView, INSET, State};
use crate::palette::Palette;

mod diff;
use diff::{Blame, Snapshot};

type Buffer = (u64, Rope);

pub(super) struct GitView {
    buffer: Arc<Mutex<Buffer>>,
    changes: mpsc::Sender<()>,
    revision: u64,
    line: usize,
    shown: Option<(u64, Snapshot)>,
    gutter: GutterDecorationCollection,
    _cursor: Subscription,
    _delivery: Task<()>,
}

impl GitView {
    pub(super) fn open(
        editor: &Entity<EditorState>,
        path: PathBuf,
        permit: Permit,
        window: &Window,
        cx: &mut Context<FileView>,
    ) -> Self {
        let line = editor.read(cx).cursor_position().line as usize;
        let gutter = editor.update(cx, |state, cx| {
            state.create_gutter_decorations_collection(Vec::new(), cx)
        });
        let buffer = Arc::new(Mutex::new((0, editor.read(cx).text().clone())));
        let (mut changes, mut pending) = mpsc::channel(0);
        let (mut replies, mut received) = mpsc::channel(0);
        let test = cx.is_test();
        let watcher = (!test).then(|| changes.clone());
        drop(changes.try_send(()));
        let valid = permit.guard();
        let executor = cx.background_executor().clone();
        let worker = executor.spawn({
            let buffer = buffer.clone();
            let executor = executor.clone();
            async move {
                if !valid() {
                    return;
                }
                let mut file = None;
                let mut watcher = watcher;
                let mut watch = None;
                let mut baseline = None;
                while pending.next().await.is_some() {
                    if !test {
                        executor.timer(Duration::from_millis(150)).await;
                        while pending.next().now_or_never().flatten().is_some() {}
                    }
                    if !valid() {
                        break;
                    }
                    if file.is_none() {
                        file = git::File::open(&path);
                    }
                    if let Some(file) = &file
                        && let Some(sender) = watcher.take()
                    {
                        watch = watch_repository(file, sender);
                    }
                    let (revision, text) = buffer.lock().expect("editor Git buffer").clone();
                    let result = file.as_ref().and_then(|file| {
                        if text.len() as u64 > MAX_TEXT {
                            return None;
                        }
                        let head = file.head().ok()?;
                        if baseline.as_ref().is_none_or(|(id, _)| id != &head) {
                            let value = file.baseline(head.as_deref());
                            baseline = Some((head, value));
                        }
                        let (_, base) = baseline.as_ref()?;
                        let base = base.as_ref()?;
                        if !base.tracked && file.ignored() {
                            return None;
                        }
                        Some(Snapshot::compare(base, &text.to_string()))
                    });
                    if !valid() || replies.send((revision, result)).await.is_err() {
                        break;
                    }
                }
                drop(watch);
            }
        });
        let _delivery = cx.spawn_in(window, {
            let permit = permit.clone();
            let id = editor.entity_id();
            async move |this, cx| {
                let _worker = worker;
                while let Some((revision, snapshot)) = received.next().await {
                    if !permit.current()
                        || this
                            .update(cx, |view, cx| {
                                if let Some(git) = view.git_mut(id) {
                                    git.received(revision, snapshot, cx);
                                }
                            })
                            .is_err()
                    {
                        break;
                    }
                }
            }
        });
        let _cursor = cx.observe(editor, move |view, editor, cx| {
            if permit.current() {
                let line = editor.read(cx).cursor_position().line as usize;
                if let Some(git) = view.git_mut(editor.entity_id()) {
                    git.move_cursor(line, cx);
                }
            }
        });
        Self {
            buffer,
            changes,
            revision: 0,
            line,
            shown: None,
            gutter,
            _cursor,
            _delivery,
        }
    }

    pub(super) fn changed(&mut self, text: Rope, cx: &mut Context<FileView>) {
        if self.blame_at(self.line).is_some() {
            cx.notify();
        }
        self.revision += 1;
        *self.buffer.lock().expect("editor Git buffer") = (self.revision, text);
        drop(self.changes.try_send(()));
    }

    fn received(&mut self, revision: u64, snapshot: Option<Snapshot>, cx: &mut Context<FileView>) {
        // A diff may finish after another edit, even after the text is changed back to its previous value.
        if revision != self.revision || (self.shown.is_none() && snapshot.is_none()) {
            return;
        }
        let palette = cx.global::<crate::pages::Theme>().0.solid();
        let decorations = snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.marks)
            .map(|(range, change)| {
                GutterDecoration::new(range.clone()).with_color(status_color(change.letter(), palette))
            })
            .collect();
        self.gutter.set(decorations, cx);
        self.shown = snapshot.map(|snapshot| (revision, snapshot));
        cx.notify();
    }

    fn move_cursor(&mut self, line: usize, cx: &mut Context<FileView>) {
        if self.line != line {
            if self.blame_at(self.line) != self.blame_at(line) {
                cx.notify();
            }
            self.line = line;
        }
    }

    fn blame_at(&self, line: usize) -> Option<&Blame> {
        let (revision, snapshot) = self.shown.as_ref()?;
        (*revision == self.revision).then(|| snapshot.blame.get(line)).flatten()
    }

    pub(super) fn footer(&self) -> Option<(String, Option<String>)> {
        self.shown.as_ref()?;
        let label = match self.blame_at(self.line) {
            Some(Blame::Committed(commit)) => {
                let date = chrono::DateTime::from_timestamp(commit.time, 0)
                    .map(|date| date.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string())
                    .unwrap_or_default();
                return Some((
                    format!("{} · {} · {}", commit.author, date, commit.summary),
                    Some(format!(
                        "{} · {}\n{}\n{}",
                        commit.author, date, commit.summary, commit.id
                    )),
                ));
            }
            Some(Blame::Uncommitted) => "Uncommitted changes",
            Some(Blame::Unavailable) => "Blame unavailable",
            None => "",
        };
        Some((label.into(), None))
    }

    pub(super) fn render(&self, palette: Palette) -> Option<AnyElement> {
        let (label, detail) = self.footer()?;
        Some(
            div()
                .id("editor-git-blame")
                .flex_none()
                .h(px(24.))
                .px(px(INSET))
                .border_t_1()
                .border_color(palette.border)
                .bg(palette.background)
                .flex()
                .items_center()
                .text_size(px(11.))
                .text_color(palette.muted)
                .child(div().truncate().child(label))
                .when_some(detail, |row, detail| {
                    row.tooltip(move |window, cx| Tooltip::new(detail.clone()).build(window, cx))
                })
                .into_any_element(),
        )
    }
}

impl FileView {
    fn git_mut(&mut self, id: EntityId) -> Option<&mut GitView> {
        match &mut self.state {
            State::Ready {
                body: Body::Code {
                    editor,
                    local: Some(local),
                },
                ..
            } if editor.entity_id() == id => local.git.as_mut(),
            _ => None,
        }
    }
}

fn watch_repository(file: &git::File, mut changes: mpsc::Sender<()>) -> Option<RecommendedWatcher> {
    let (worktree, common) = file.metadata_dirs()?;
    let roots = [worktree, common];
    let mut watcher = file_watch::recommended_watcher({
        let roots = roots.clone();
        move |event: file_watch::Result<file_watch::Event>| {
            if event.is_ok_and(|event| {
                event.need_rescan()
                    || (!event.kind.is_access()
                        && event
                            .paths
                            .iter()
                            .any(|path| roots.iter().any(|root| affects_head(path, root))))
            }) {
                drop(changes.try_send(()));
            }
        }
    })
    .ok()?;
    for root in &roots[..if roots[0] == roots[1] { 1 } else { 2 }] {
        if let Err(error) = watcher.watch(root, RecursiveMode::NonRecursive) {
            eprintln!("could not watch Git metadata: {error}");
        }
        for refs in [root.join("refs"), root.join("reftable")]
            .iter()
            .filter(|dir| dir.is_dir())
        {
            if let Err(error) = watcher.watch(refs, RecursiveMode::Recursive) {
                eprintln!("could not watch Git references: {error}");
            }
        }
    }
    Some(watcher)
}

fn affects_head(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root).is_ok_and(|name| {
        name.as_os_str().is_empty()
            || matches!(name.to_str(), Some("HEAD" | "index" | "packed-refs"))
            || name.starts_with("refs")
            || name.starts_with("reftable")
    })
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
