//! A sent message's files, as cards (`file_card.rs`) at the column's right (Nexus page "Desktop: sent attachments open
//! in the Workbench, with a ⋯ menu").
//!
//! A click opens the file in the Workbench's Files tool when the view gives an opener, else in this computer's app for
//! it. While the pointer is over a card, or its menu is open, a ⋯ at the card's end fades in on the motion a message's
//! actions use (`motion::fade_to`). It opens the same menu as a right-click: Open in Workbench, Open in default app,
//! Show in folder and Copy path. The two system actions are off when the file is not on this computer (a server's
//! session, or deleted since); the menu checks when it opens, never while the card draws.

use std::path::Path;
use std::rc::Rc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClipboardItem, Div, ElementId, Entity, SharedString, Window, div, px};

use crate::file_card::{FileCard, file_card};
use nexus_desktop_models::attached_files::SentFile;
use nexus_desktop_ui::i18n::tr;
use nexus_desktop_ui::motion;
use nexus_desktop_ui::palette::Palette;

/// Opens a sent file, by its path on the session's computer, in the Workbench.
pub type OpenFile = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The ⋯ button's side.
const MORE: f32 = 24.;

/// The cards for `files`. `on_open` opens a file in the Workbench; without it a click opens the file's app.
pub fn sent_files(id: &str, files: &[SentFile], palette: Palette, on_open: Option<OpenFile>) -> Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap(px(6.))
        .children(files.iter().enumerate().map(|(index, file)| SentFileCard {
            id: ElementId::NamedInteger(format!("{id}-file").into(), index as u64),
            file: file.clone(),
            palette,
            actions: Actions {
                path: file.path.clone(),
                on_open: on_open.clone(),
            },
        }))
}

/// Whether a card's ⋯ shows: the pointer is over the card, or its menu is open. A sent Artifact chip's ⋯ follows the
/// same rule (`artifact_chip_menu.rs`).
#[derive(Default, Clone, Copy)]
pub struct Shown {
    pub hovered: bool,
    pub menu: bool,
}

impl Shown {
    pub fn visible(self) -> bool {
        self.hovered || self.menu
    }
}

/// What a card and its menu do with one file.
#[derive(Clone)]
struct Actions {
    path: String,
    on_open: Option<OpenFile>,
}

impl Actions {
    /// A click on the card: the Workbench when there is one, else the file's app.
    fn open(&self, window: &mut Window, cx: &mut App) {
        match &self.on_open {
            Some(open) => open(self.path.clone(), window, cx),
            None => open_here(Path::new(&self.path), false, cx),
        }
    }

    /// The card's menu, for both the ⋯ and a right-click. It is built when it opens.
    fn menu(&self, mut menu: PopupMenu) -> PopupMenu {
        let here = Path::new(&self.path).is_file();
        if let Some(open) = self.on_open.clone() {
            let path = self.path.clone();
            menu = menu.item(
                PopupMenuItem::new(tr("Open in Workbench"))
                    .on_click(move |_, window, cx| open(path.clone(), window, cx)),
            );
        }
        let (app, folder, copy) = (self.path.clone(), self.path.clone(), self.path.clone());
        menu.item(
            PopupMenuItem::new(tr("Open in default app"))
                .disabled(!here)
                .on_click(move |_, _, cx| open_here(Path::new(&app), false, cx)),
        )
        .item(
            PopupMenuItem::new(tr("Show in folder"))
                .disabled(!here)
                .on_click(move |_, _, cx| open_here(Path::new(&folder), true, cx)),
        )
        .separator()
        .item(
            PopupMenuItem::new(tr("Copy path"))
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
        )
    }
}

/// Open a sent file in this computer's app for it, or show it in its folder. A file that is not here does nothing.
fn open_here(path: &Path, reveal: bool, cx: &mut App) {
    if !path.is_file() {
        log::info!("an attached file is not on this computer: {}", path.display());
        return;
    }
    if reveal {
        cx.reveal_path(path);
    } else {
        cx.open_with_system(path);
    }
}

/// One sent file's card, with its ⋯.
#[derive(IntoElement)]
struct SentFileCard {
    id: ElementId,
    file: SentFile,
    palette: Palette,
    actions: Actions,
}

impl RenderOnce for SentFileCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            file,
            palette,
            actions,
        } = self;
        // Keyed by the path: each sent file has its own, and the card keeps its state while the transcript scrolls.
        let key = SharedString::from(format!("sent-file:{}", file.path));
        let shown = window.use_keyed_state(key.clone(), cx, |_, _| Shown::default());
        let visible = shown.read(cx).visible();
        let kind = file.kind();
        let name: SharedString = file.name.into();
        let more = more_button(&key, actions.clone(), shown.clone(), visible);
        let (click, context) = (actions.clone(), actions);
        file_card(
            FileCard {
                id,
                name: name.clone(),
                label: kind.label.into(),
                detail: tr(kind.word),
                thumbnail: None,
                progress: None,
            },
            Some(more),
            palette,
        )
        .cursor_pointer()
        .hover(|style| style.bg(palette.hover))
        .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
        .on_hover(move |hovered, _, cx| set_shown(&shown, cx, |shown| shown.hovered = *hovered))
        .on_click(move |_, window, cx| click.open(window, cx))
        .context_menu(move |menu, _, _| context.menu(menu))
    }
}

pub fn set_shown(shown: &Entity<Shown>, cx: &mut App, change: impl FnOnce(&mut Shown)) {
    shown.update(cx, |shown, cx| {
        let before = shown.visible();
        change(shown);
        if shown.visible() != before {
            cx.notify();
        }
    });
}

/// The ⋯ at a card's end. It opens on mouse down (a `Popover` trigger), and its click stays off the card's.
fn more_button(key: &SharedString, actions: Actions, shown: Entity<Shown>, visible: bool) -> AnyElement {
    let label = tr("More actions");
    let button = Button::new(SharedString::from(format!("{key}:more")))
        .debug_selector(|| "sent-file-more".into())
        .icon(Lucide::Ellipsis)
        .ghost()
        .w(px(MORE))
        .h(px(MORE))
        .rounded(px(nexus_desktop_ui::tokens::radius::CONTROL))
        .accessibility_label(label.clone())
        .tooltip(label)
        .dropdown_menu_with_anchor(gpui_kit::Anchor::TopRight, move |menu, _, _| actions.menu(menu))
        .on_open_change(move |open, _, cx| set_shown(&shown, cx, |shown| shown.menu = *open));
    motion::fade_to(
        div()
            .id(SharedString::from(format!("{key}:more-slot")))
            .flex_none()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(button),
        SharedString::from(format!("{key}:more-fade")),
        if visible { 1. } else { 0. },
    )
    .into_any_element()
}

#[cfg(test)]
#[path = "sent_files_tests.rs"]
mod tests;
