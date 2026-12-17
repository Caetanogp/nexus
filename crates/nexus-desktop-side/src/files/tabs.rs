use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{Files, Palette, recent};
use crate::file_view::{FileView, FileViewEvent, FileViewState, SavedFile, file_name};

/// Open file tabs per session: the Workbench's open-files limit. Past it the oldest tab closes; its file stays in the
/// tree, where a click opens it again.
pub(super) const MAX_FILE_TABS: usize = 20;

/// The tab to close while more than [`MAX_FILE_TABS`] are open: the oldest one that is not `selected` and has no unsaved
/// edits. `unsaved` holds each tab's state in the order they opened. None within the limit, or when every other tab
/// has unsaved edits: those stay open rather than lose work.
fn archived(unsaved: &[bool], selected: Option<usize>) -> Option<usize> {
    if unsaved.len() <= MAX_FILE_TABS {
        return None;
    }
    unsaved
        .iter()
        .enumerate()
        .position(|(index, unsaved)| Some(index) != selected && !unsaved)
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct SavedTabs {
    documents: Vec<SavedFile>,
    selection: SavedSelection,
    recent: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
enum SavedSelection {
    #[default]
    Tree,
    Document(usize),
    Preview {
        file: SavedFile,
        pin_on_load: bool,
    },
}

struct OpenFile {
    view: Entity<FileView>,
    _events: Subscription,
}

impl OpenFile {
    fn matches_path(&self, path: &str, cx: &App) -> bool {
        let view = self.view.read(cx);
        view.path() == path || view.resolved_path() == Some(path)
    }
}

struct Preview {
    file: OpenFile,
    pin_on_load: bool,
}

/// Who opened a file, and so where it lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opened {
    /// The person, from a link, the picker, a definition or a double click: an editable file gets its own tab.
    Pinned,
    /// The person, with one click in the tree: the preview tab, until an edit or a double click.
    Preview,
    /// The agent's activity: the preview tab, and never over the person's unsaved work.
    Followed,
}

#[derive(Default)]
enum Selection {
    #[default]
    Tree,
    Document(EntityId),
    Preview(Preview),
}

/// Each editor has one live buffer. Other file types share one preview slot.
#[derive(Default)]
pub(super) struct Tabs {
    documents: Vec<OpenFile>,
    selection: Selection,
    scroll: ScrollHandle,
    /// Files [`Files::archive_oldest`] closed, newest first ([`recent`]).
    recent: Vec<String>,
}

impl Tabs {
    pub(super) fn current(&self) -> Option<&Entity<FileView>> {
        match &self.selection {
            Selection::Tree => None,
            Selection::Document(id) => self.document(*id).map(|file| &file.view),
            Selection::Preview(preview) => Some(&preview.file.view),
        }
    }

    /// Every open file, the preview tab's included.
    pub(super) fn views(&self) -> Vec<Entity<FileView>> {
        let preview = match &self.selection {
            Selection::Preview(preview) => Some(&preview.file),
            Selection::Tree | Selection::Document(_) => None,
        };
        self.documents
            .iter()
            .chain(preview)
            .map(|file| file.view.clone())
            .collect()
    }

    fn document(&self, id: EntityId) -> Option<&OpenFile> {
        self.documents.iter().find(|file| file.view.entity_id() == id)
    }

    pub(super) fn has_documents(&self) -> bool {
        !self.documents.is_empty()
    }

    /// Whether a file shows in the preview tab.
    pub(super) fn has_preview(&self) -> bool {
        match &self.selection {
            Selection::Preview(_) => true,
            Selection::Tree | Selection::Document(_) => false,
        }
    }

    pub(super) fn snapshot(&self, cx: &App) -> SavedTabs {
        let documents = self
            .documents
            .iter()
            .map(|file| file.view.read(cx).saved_file(cx))
            .collect();
        let selection = match &self.selection {
            Selection::Tree => SavedSelection::Tree,
            Selection::Document(id) => self
                .documents
                .iter()
                .position(|file| file.view.entity_id() == *id)
                .map(SavedSelection::Document)
                .unwrap_or_default(),
            Selection::Preview(preview) => SavedSelection::Preview {
                file: preview.file.view.read(cx).saved_file(cx),
                pin_on_load: preview.pin_on_load,
            },
        };
        SavedTabs {
            documents,
            selection,
            recent: self.recent.clone(),
        }
    }

    pub(super) fn retire(&mut self, cx: &mut App) {
        if let Selection::Preview(preview) = std::mem::take(&mut self.selection) {
            preview.file.view.update(cx, |view, cx| view.retire(cx));
        }
        for file in self.documents.drain(..) {
            file.view.update(cx, |view, cx| view.retire(cx));
        }
    }

    fn find_path(&self, path: &str, cx: &App) -> Option<Entity<FileView>> {
        self.documents
            .iter()
            .find(|file| file.matches_path(path, cx))
            .map(|file| file.view.clone())
    }
}

impl Files {
    pub(super) fn restore_tabs(&mut self, saved: SavedTabs, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        self.tabs.recent = saved.recent;
        for saved_file in saved.documents {
            let file = self.resume_file(saved_file, window, cx);
            file.view.update(cx, |view, cx| {
                view.mark_tabbed(self.servers.clone(), self.completions.clone(), cx)
            });
            self.tabs.documents.push(file);
        }
        self.tabs.selection = match saved.selection {
            SavedSelection::Tree => Selection::Tree,
            SavedSelection::Document(index) => self
                .tabs
                .documents
                .get(index)
                .map(|file| {
                    self.tabs.scroll.scroll_to_item(index);
                    Selection::Document(file.view.entity_id())
                })
                .unwrap_or_default(),
            SavedSelection::Preview { file, pin_on_load } => Selection::Preview(Preview {
                file: self.resume_file(file, window, cx),
                pin_on_load,
            }),
        };
        if let Selection::Preview(preview) = &self.tabs.selection
            && preview.file.view.read(cx).has_unsaved_document(cx)
        {
            self.pin_preview(cx);
        }
    }

    fn resume_file(&self, saved: SavedFile, window: &mut Window, cx: &mut Context<Self>) -> OpenFile {
        let place = self.place.clone();
        let guard = self.lifetime.guard();
        let view = cx.new(|cx| FileView::resume(place, saved, guard, window, cx));
        Self::subscribe_file(view, window, cx)
    }

    fn subscribe_file(view: Entity<FileView>, window: &mut Window, cx: &mut Context<Self>) -> OpenFile {
        let events = cx.subscribe_in(&view, window, |this, view, event, window, cx| {
            if !this.is_current() || !view.read(cx).is_current() {
                return;
            }
            let active = this.tabs.current() == Some(view);
            match event {
                FileViewEvent::Browse if active => this.browse(window, cx),
                FileViewEvent::Open(path) if active => this.open_file(path.clone(), window, cx),
                FileViewEvent::Definition(path, position) if active => {
                    this.open_at(path.clone(), Some(position.line.saturating_add(1)), window, cx);
                    if let Some(target) = this.tabs.current() {
                        target.update(cx, |target, cx| target.jump_to_definition(*position, window, cx));
                    }
                }
                FileViewEvent::Editable if active => this.preview_loaded(window, cx),
                // An edit pins the preview tab.
                FileViewEvent::DirtyChanged => {
                    if active && matches!(this.tabs.selection, Selection::Preview(_)) && view.read(cx).dirty() {
                        this.pin_preview(cx);
                    }
                    cx.notify();
                }
                // A file that is not on screen asks nothing of the tool.
                FileViewEvent::Browse
                | FileViewEvent::Open(_)
                | FileViewEvent::Definition(..)
                | FileViewEvent::Editable => {}
            }
        });
        OpenFile { view, _events: events }
    }

    /// Open a file chosen by the person. Editable files get a tab.
    pub fn open_at(&mut self, path: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate_file(path, line, Opened::Pinned, window, cx);
    }

    /// A single click in the tree: the file shows in the preview tab (italic) until an edit or a double click pins it.
    pub(super) fn preview_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate_file(path, None, Opened::Preview, window, cx);
    }

    /// Agent activity uses the preview and leaves the person's unsaved work in view.
    pub fn follow_at(&mut self, path: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate_file(path, line, Opened::Followed, window, cx);
    }

    fn navigate_file(
        &mut self,
        path: String,
        line: Option<u32>,
        opened: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pin_on_load = match opened {
            Opened::Pinned => true,
            Opened::Preview | Opened::Followed => false,
        };
        let follows = match opened {
            Opened::Followed => true,
            Opened::Pinned | Opened::Preview => false,
        };
        if !self.is_current()
            || (follows
                && self
                    .tabs
                    .current()
                    .is_some_and(|file| file.read(cx).has_unsaved_document(cx)))
        {
            return;
        }
        if let Some(view) = self.tabs.find_path(&path, cx) {
            self.select_tab(view.entity_id(), cx);
            if let Some(line) = line {
                view.update(cx, |view, cx| {
                    view.jump_to_line(line, cx);
                    if pin_on_load {
                        view.focus_source(window, cx);
                    }
                });
            } else if pin_on_load && self.ide {
                view.update(cx, |view, cx| view.focus_source(window, cx));
            }
            return;
        }
        if let Selection::Preview(preview) = &mut self.tabs.selection
            && preview.file.view.read(cx).editable()
            && preview.file.matches_path(&path, cx)
        {
            preview.pin_on_load |= pin_on_load;
            if let Some(line) = line {
                preview.file.view.update(cx, |view, cx| {
                    view.jump_to_line(line, cx);
                    if pin_on_load {
                        view.focus_source(window, cx);
                    }
                });
            } else if pin_on_load && self.ide {
                preview.file.view.update(cx, |view, cx| view.focus_source(window, cx));
            }
            self.preview_loaded(window, cx);
            return;
        }
        let saved = FileViewState {
            path,
            line,
            source: line.is_some(),
            ..Default::default()
        };
        let place = self.place.clone();
        let guard = self.lifetime.guard();
        let view = cx.new(|cx| {
            let mut view = FileView::restore(place, saved, guard, window, cx);
            if pin_on_load && (line.is_some() || self.ide) {
                view.focus_source_on_load();
            }
            view
        });
        let file = Self::subscribe_file(view, window, cx);
        self.select(Selection::Preview(Preview { file, pin_on_load }), cx);
    }

    fn preview_loaded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Selection::Preview(preview) = &self.tabs.selection else {
            return;
        };
        let view = preview.file.view.read(cx);
        if !view.editable() {
            return;
        }
        // Resolve aliases after loading, using the same path the save and disk watcher use.
        if let Some(path) = view.resolved_path()
            && let Some(existing) = self.tabs.find_path(path, cx)
            && !view.has_unsaved_document(cx)
        {
            let line = view.snapshot().line;
            let definition = view.definition_position();
            let focus = preview.pin_on_load;
            self.select_tab(existing.entity_id(), cx);
            if let Some(position) = definition {
                existing.update(cx, |view, cx| view.jump_to_definition(position, window, cx));
            } else if let Some(line) = line {
                existing.update(cx, |view, cx| {
                    view.jump_to_line(line, cx);
                    if focus {
                        view.focus_source(window, cx);
                    }
                });
            } else if focus && self.ide {
                existing.update(cx, |view, cx| view.focus_source(window, cx));
            }
        } else if preview.pin_on_load {
            self.pin_preview(cx);
        }
    }

    /// A double click on the preview tab pins it, when its file has a buffer (other file types share the preview).
    pub(super) fn pin_preview_tab(&mut self, cx: &mut Context<Self>) {
        let editable = match &self.tabs.selection {
            Selection::Preview(preview) => preview.file.view.read(cx).editable(),
            Selection::Tree | Selection::Document(_) => false,
        };
        if editable {
            self.pin_preview(cx);
        }
    }

    fn pin_preview(&mut self, cx: &mut Context<Self>) {
        let previous = std::mem::take(&mut self.tabs.selection);
        let Selection::Preview(preview) = previous else {
            self.tabs.selection = previous;
            return;
        };
        preview.file.view.update(cx, |view, cx| {
            view.mark_tabbed(self.servers.clone(), self.completions.clone(), cx)
        });
        recent::reopened(&mut self.tabs.recent, preview.file.view.read(cx).workspace_path());
        self.tabs.selection = Selection::Document(preview.file.view.entity_id());
        self.tabs.documents.push(preview.file);
        self.archive_oldest(cx);
        self.tabs.scroll.scroll_to_item(self.tabs.documents.len() - 1);
        cx.notify();
    }

    /// Past [`MAX_FILE_TABS`], close the oldest tabs that are not on screen and hold no unsaved edits ([`archived`]).
    fn archive_oldest(&mut self, cx: &mut Context<Self>) {
        loop {
            let selected = match &self.tabs.selection {
                Selection::Document(id) => self.tabs.documents.iter().position(|file| file.view.entity_id() == *id),
                Selection::Tree | Selection::Preview(_) => None,
            };
            let unsaved: Vec<bool> = self
                .tabs
                .documents
                .iter()
                .map(|file| {
                    let view = file.view.read(cx);
                    view.dirty() || view.has_unsaved_document(cx)
                })
                .collect();
            let Some(index) = archived(&unsaved, selected) else {
                return;
            };
            let file = self.tabs.documents.remove(index);
            recent::closed(&mut self.tabs.recent, file.view.read(cx).workspace_path().to_string());
            file.view.update(cx, |view, cx| view.retire(cx));
        }
    }

    /// Files the open-files limit closed, newest first: the file picker offers them under "Recently closed".
    pub fn recently_closed(&self) -> &[String] {
        &self.tabs.recent
    }

    pub(super) fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select(Selection::Tree, cx);
        self.focus_filter(window, cx);
    }

    pub(super) fn select_tab(&mut self, id: EntityId, cx: &mut Context<Self>) {
        if matches!(self.tabs.selection, Selection::Document(current) if current == id) {
            return;
        }
        if let Some(index) = self.tabs.documents.iter().position(|file| file.view.entity_id() == id) {
            self.select(Selection::Document(id), cx);
            self.tabs.scroll.scroll_to_item(index);
        }
    }

    fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if let Selection::Preview(preview) = &self.tabs.selection
            && preview.file.view.read(cx).has_unsaved_document(cx)
        {
            self.pin_preview(cx);
        }
        if let Some(view) = self.tabs.current() {
            view.update(cx, |view, cx| view.clear_discard_confirmation(cx));
        }
        if let Selection::Preview(preview) = std::mem::replace(&mut self.tabs.selection, selection) {
            preview.file.view.update(cx, |view, cx| view.retire(cx));
        }
        cx.notify();
    }

    pub(super) fn close_tab(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_current() {
            return;
        }
        let Some(index) = self.tabs.documents.iter().position(|file| file.view.entity_id() == id) else {
            return;
        };
        let view = &self.tabs.documents[index].view;
        if !view.update(cx, |view, cx| view.confirm_close_tab(cx)) {
            self.select_tab(id, cx);
            return;
        }
        let file = self.tabs.documents.remove(index);
        file.view.update(cx, |view, cx| view.retire(cx));
        if matches!(self.tabs.selection, Selection::Document(current) if current == id) {
            if let Some(next) = self.tabs.documents.get(index).or_else(|| self.tabs.documents.last()) {
                self.select_tab(next.view.entity_id(), cx);
            } else {
                self.browse(window, cx);
            }
        }
        cx.notify();
    }

    /// The preview tab, after the pinned ones: its name in italic ("a preview tab italic until edited"). A double click
    /// pins it; its close button goes back to the tree.
    fn preview_tab(&self, palette: Palette, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let preview = match &self.tabs.selection {
            Selection::Preview(preview) => preview,
            Selection::Tree | Selection::Document(_) => return None,
        };
        let path: SharedString = preview.file.view.read(cx).path().to_owned().into();
        let label = file_name(&path).to_owned();
        let close = format!("Close {label}");
        Some(
            h_flex()
                .id("file-preview-tab")
                .debug_selector(|| "file-preview-tab".into())
                .flex_none()
                .max_w(px(180.))
                .h(px(28.))
                .pl(px(8.))
                .pr(px(2.))
                .gap(px(6.))
                .rounded(px(crate::tokens::radius::CONTROL))
                .text_size(px(12.))
                .italic()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.foreground)
                .cursor_pointer()
                .hover(|style| style.bg(palette.hover))
                .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if event.click_count() >= 2 {
                        this.pin_preview_tab(cx);
                    }
                }))
                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                .child(
                    div()
                        .id("close-file-preview-tab")
                        .size(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::tokens::radius::INLINE))
                        .hover(|style| style.bg(palette.hover))
                        .tooltip(move |window, cx| Tooltip::new(close.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.browse(window, cx);
                        }))
                        .child(Icon::new(Lucide::X).size(px(12.)).text_color(palette.icon)),
                ),
        )
    }

    pub(super) fn render_tabs(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let tabs = h_flex()
            .id("file-tabs")
            .debug_selector(|| "file-tabs".into())
            .flex_none()
            .min_w(px(0.))
            .h(px(if self.ide { crate::tokens::HEAD } else { 34. }))
            .px(px(8.))
            .gap(px(4.))
            .overflow_x_scroll()
            .track_scroll(&self.tabs.scroll)
            .children(self.tabs.documents.iter().map(|file| {
                let id = file.view.entity_id();
                let view = file.view.read(cx);
                let path: SharedString = view.path().to_owned().into();
                let label = file_name(&path).to_owned();
                let close = format!("Close {label}");
                let selected = matches!(self.tabs.selection, Selection::Document(current) if current == id);
                h_flex()
                    .id(("file-tab", id.as_u64()))
                    .flex_none()
                    .max_w(px(180.))
                    .h(px(28.))
                    .pl(px(8.))
                    .pr(px(2.))
                    .gap(px(6.))
                    .rounded(px(crate::tokens::radius::CONTROL))
                    .text_size(px(12.))
                    .text_color(palette.muted)
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.hover))
                    .when(selected, |tab| {
                        tab.font_weight(FontWeight::SEMIBOLD).text_color(palette.foreground)
                    })
                    .tooltip(move |window, cx| Tooltip::new(path.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_tab(id, cx);
                        if let Some(file) = this.tabs.document(id) {
                            file.view.update(cx, |view, cx| view.focus_source(window, cx));
                        }
                    }))
                    .when(view.dirty(), |tab| {
                        tab.child(div().flex_none().size(px(6.)).rounded_full().bg(palette.primary))
                    })
                    .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                    .child(
                        div()
                            .id("close-file-tab")
                            .size(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(crate::tokens::radius::INLINE))
                            .hover(|style| style.bg(palette.hover))
                            .tooltip(move |window, cx| Tooltip::new(close.clone()).build(window, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(id, window, cx);
                            }))
                            .child(Icon::new(Lucide::X).size(px(12.)).text_color(palette.icon)),
                    )
            }))
            .children(self.preview_tab(palette, cx));
        if self.ide_source(cx).is_none() {
            return tabs.into_any_element();
        }
        h_flex()
            .w_full()
            .flex_none()
            .child(div().flex_1().min_w(px(0.)).child(tabs))
            .child(
                crate::icon_button("add-code-to-chat", Lucide::MessageSquare, palette)
                    .debug_selector(|| "add-code-to-chat".into())
                    .mr(px(6.))
                    .tooltip(|window, cx| {
                        crate::shortcut_label::tooltip(
                            "Add selected code to Chat",
                            crate::shortcut_label::ADD_IDE_SELECTION,
                        )
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(file) = this.ide_source(cx) {
                            file.update(cx, |file, cx| file.focus_source(window, cx));
                            window.dispatch_action(Box::new(crate::ui::actions::AddSelectionToChat), cx);
                        }
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn past_twenty_tabs_the_oldest_clean_one_closes_but_never_the_one_on_screen() {
        let mut unsaved = vec![false; MAX_FILE_TABS];
        assert_eq!(archived(&unsaved, Some(0)), None, "twenty stay open");
        unsaved.push(false);
        assert_eq!(archived(&unsaved, Some(MAX_FILE_TABS)), Some(0), "the oldest closes");
        assert_eq!(archived(&unsaved, Some(0)), Some(1), "not the one on screen");
        unsaved[0] = true;
        assert_eq!(
            archived(&unsaved, Some(MAX_FILE_TABS)),
            Some(1),
            "a tab with unsaved edits stays"
        );
        let mut all_unsaved = vec![true; MAX_FILE_TABS + 1];
        all_unsaved[MAX_FILE_TABS] = false;
        assert_eq!(
            archived(&all_unsaved, Some(MAX_FILE_TABS)),
            None,
            "nothing closes that would lose work"
        );
    }
}
