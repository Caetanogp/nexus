//! The Library's native overflow and context menus share one action list.

use super::*;
use crate::artifact_refs::{ArtifactRef, Target};
use crate::i18n::tr;
use crate::library::Action;
use crate::workspace::artifact_chip_menu::{ArtifactActions, ChipMenu, chip_actions};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use std::rc::Rc;

#[path = "library_dialog.rs"]
pub(in crate::workspace) mod dialog;
pub(super) use dialog::LibraryDialog;

impl Workspace {
    pub(super) fn library_menu(&self, menu: PopupMenu, row: &Row, cx: &Context<Self>) -> PopupMenu {
        self.item_menu(menu, row, &[], cx)
    }

    /// The item's actions, less `skip`; its other shares keep all of theirs. A page card's More is its own menu
    /// (`page_card_menu.rs`).
    fn item_menu(&self, mut menu: PopupMenu, row: &Row, skip: &[Action], cx: &Context<Self>) -> PopupMenu {
        let admin = self
            .org_scope
            .account(cx)
            .is_some_and(|a| matches!(a.role.as_str(), "owner" | "admin"));
        if row.revoked {
            menu = menu.label("Revoked link");
        }
        for action in row.actions(admin).into_iter().filter(|action| !skip.contains(action)) {
            if matches!(action, Action::Share | Action::Revoke | Action::Delete) {
                menu = menu.separator();
            }
            let row = row.clone();
            let workspace = cx.entity().downgrade();
            let marker = self.gateway.marker();
            let gateway_url = self.gateway.url().to_string();
            menu = menu.item(PopupMenuItem::new(action.label()).on_click(move |_, window, cx| {
                cx.stop_propagation();
                // Let the menu dismiss and restore its trigger before a dialog takes focus.
                let workspace = workspace.clone();
                let row = row.clone();
                let marker = marker.clone();
                let gateway_url = gateway_url.clone();
                window.defer(cx, move |window, cx| {
                    let _ = workspace.update(cx, |this, cx| {
                        if this.gateway.marker() == marker && this.gateway.url() == gateway_url {
                            this.library_action(action, &row, window, cx);
                        }
                    });
                });
            }));
        }
        // Grouping changes the list's shape, not which individual share links can be managed.
        // The original share rows have no nested groups; each section uses the same guarded actions.
        let others: Vec<_> = row.shares.iter().filter(|share| share.key != row.key).collect();
        if !others.is_empty() {
            menu = menu.separator().label(format!("Other shares ({})", others.len()));
            for share in others {
                menu = menu
                    .separator()
                    .label(format!("{} · {}", share.audience, share.version));
                menu = self.library_menu(menu, share, cx);
            }
        }
        menu
    }

    pub(super) fn library_more(&self, row: &Row, cx: &Context<Self>) -> AnyElement {
        let row = row.clone();
        let workspace = cx.entity().downgrade();
        let title = if row.shares.is_empty() {
            format!("More actions for {}", row.title)
        } else {
            let count = row.shares.iter().filter(|share| share.artifact_id().is_some()).count();
            format!("More actions for {} ({count} shares)", row.title)
        };
        div()
            .id(SharedString::from(format!("library-actions-{}", row.key)))
            .w(px(44.))
            .flex_none()
            .flex()
            .justify_end()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                Button::new(SharedString::from(format!("library-more-{}", row.key)))
                    .icon(Lucide::Ellipsis)
                    .ghost()
                    .w(px(32.))
                    .h(px(32.))
                    .accessibility_label(title.clone())
                    .tooltip(title)
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                        let Some(workspace) = workspace.upgrade() else {
                            return menu;
                        };
                        workspace.update(cx, |this, cx| this.library_menu(menu, &row, cx))
                    }),
            )
            .into_any_element()
    }

    /// The end of the open page's title menu in the Artifacts header: the Library's menu for its item, without Open (it
    /// is open) and Share (the header's own button). While the Library has no row for it, only Open in browser.
    pub(in crate::workspace) fn page_menu(&self, menu: PopupMenu, cx: &Context<Self>) -> PopupMenu {
        if let Some(row) = self.page_item() {
            return self.item_menu(menu, row, &[Action::Open, Action::Share], cx);
        }
        let Some(link) = self.page_link().map(str::to_string) else {
            return menu;
        };
        menu.item(
            PopupMenuItem::new(Action::Browser.label()).on_click(move |_, _, cx| crate::external_link::open(&link, cx)),
        )
    }

    /// A page card's Share: the Library's Share sheet for page `page_id`, over the conversation. A page the lists have
    /// not read yet (none read since sign-in, or the page is new) reads them first; the sheet opens when they arrive
    /// (`share_pending_card`).
    pub(in crate::workspace) fn share_card_page(&mut self, page_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.card_item(page_id) {
            Some(row) => {
                self.library.card_share_pending = None;
                self.library_action(Action::Share, &row, window, cx);
                self.library.dialog_from_card = self.library.dialog.is_some();
            }
            None => {
                self.library.card_share_pending = Some(page_id.to_string());
                self.reload_library(cx);
            }
        }
    }

    /// The lists arrived: open the Share sheet a card asked for, or say why it cannot open.
    pub(in crate::workspace) fn share_pending_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page_id) = self.library.card_share_pending.take() else {
            return;
        };
        match self.card_share(&page_id, cx) {
            super::super::page_card::CardShare::Mine(_) => self.share_card_page(&page_id, window, cx),
            super::super::page_card::CardShare::NotYours => {
                self.notice = Some(super::super::page_card::NOT_YOURS.into());
                cx.notify();
            }
            super::super::page_card::CardShare::Unknown => {
                self.notice = Some("This Artifact is not in your Library yet. Try Share again in a moment.".into());
                cx.notify();
            }
        }
    }

    pub(in crate::workspace) fn library_action(
        &mut self,
        action: Action,
        row: &Row,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let Some(Ok(lists)) = &self.library.lists else {
            return;
        };
        let Some(row) = lists.find(&row.key).cloned() else {
            return;
        };
        let admin = self
            .org_scope
            .account(cx)
            .is_some_and(|a| matches!(a.role.as_str(), "owner" | "admin"));
        if !row.actions(admin).contains(&action) {
            return;
        }
        let row = &row;
        self.library.note = None;
        self.library.dialog_from_card = false;
        match action {
            Action::Open => self.open_row(row, cx),
            Action::Browser | Action::Access => {
                let value = match &row.open {
                    Open::Browser(url) => url.clone(),
                    _ => self.org_path(&row.path, cx),
                };
                if let Some(url) = library::reader_url(&self.gateway.site_url(), &value) {
                    crate::external_link::open(&url, cx);
                }
            }
            Action::Copy => {
                if let Some(url) = row
                    .link
                    .as_deref()
                    .and_then(|link| library::reader_url(&self.gateway.site_url(), link))
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                    self.notice = Some("Link copied. Access stays unchanged.".into());
                } else {
                    self.library.note = Some("This item has no usable share link. Choose Share to create one.".into());
                }
            }
            Action::Export => self.export_library_row(row, cx),
            Action::Reference => self.open_add_to_session(row, window, cx),
            Action::Share | Action::Versions | Action::Revoke | Action::Delete => {
                let workspace = cx.entity().downgrade();
                let fixer = self.fixer(cx);
                let sheet = cx.new(|cx| {
                    LibraryDialog::new(
                        account_gateway.clone(),
                        row.clone(),
                        action,
                        self.org_scope.account(cx).map(|a| a.org_name.clone()),
                        workspace,
                        fixer,
                        window,
                        cx,
                    )
                });
                let focus = sheet.read(cx).focus.clone();
                window.focus(&focus, cx);
                self.library.dialog = Some(sheet);
                // The open page's ⋯ opens it on any screen; the Library's own rows only on the Library.
                self.library.dialog_beside_page = !matches!(self.view, View::Library);
            }
        }
        cx.notify();
    }

    fn export_library_row(&mut self, row: &Row, cx: &mut Context<Self>) {
        let Some(account_gateway) = self.account_gateway() else {
            return;
        };
        let Some(id) = row.artifact_id() else { return };
        let request = account_gateway.text(nexus_client::library::artifact_markdown(id));
        let name = super::super::chat_menu::markdown_filename(&row.title);
        cx.spawn(async move |this, cx| {
            let markdown = match request.await {
                Ok(markdown) => markdown,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.library.note = Some(format!("Could not download Markdown: {error}").into());
                        cx.notify();
                    });
                    return;
                }
            };
            let folder = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
            let picked = cx.update(|cx| cx.prompt_for_new_path(&folder, Some(&name)));
            if let Ok(Ok(Some(file))) = picked.await
                && let Err(error) = std::fs::write(&file, markdown)
            {
                let _ = this.update(cx, |this, cx| {
                    this.library.note = Some(format!("Could not save {}: {error}", file.display()).into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(in crate::workspace) fn render_library_dialog(&self, cx: &App) -> Option<AnyElement> {
        // A row's action on the Artifacts tab's Library page (`artifact_list.rs`) shows its dialog beside it too.
        let beside = self.library.dialog_beside_page
            && (self.page.is_some()
                || self.library.dialog_from_card
                || self.side.showing(crate::workspace::side_pane::Tool::Artifacts));
        if !matches!(self.view, View::Library) && !beside {
            return None;
        }
        let sheet = self.library.dialog.as_ref()?;
        (!sheet.read(cx).closed
            && self
                .account_gateway()
                .is_some_and(|gateway| sheet.read(cx).matches(&gateway)))
        .then(|| sheet.clone().into_any_element())
    }
}

/// A sent message's Artifact chips (`artifact_chip_menu.rs`): their ⋯ menu lists the Library's actions, so it lives
/// with them.
impl Workspace {
    /// A sent message's chips: Open, and the ⋯ menu.
    pub(in crate::workspace) fn artifact_actions(&self, cx: &Context<Self>) -> ArtifactActions {
        let (build, warm) = (cx.weak_entity(), cx.weak_entity());
        ArtifactActions {
            open: self.artifact_opener(cx),
            menu: Some(ChipMenu {
                build: Rc::new(move |menu, reference, _, cx| match build.upgrade() {
                    Some(workspace) => workspace.update(cx, |this, cx| this.artifact_chip_menu(menu, reference, cx)),
                    None => menu,
                }),
                warm: Rc::new(move |cx| {
                    if let Some(workspace) = warm.upgrade() {
                        workspace.update(cx, |this, cx| this.warm_chip_menu(cx));
                    }
                }),
            }),
        }
    }

    /// Read the Library once, when it has not been read and is not being read.
    fn warm_chip_menu(&mut self, cx: &mut Context<Self>) {
        if self.library.lists.is_none() && !self.library.card_menu_reading && self.account_gateway().is_some() {
            self.library.card_menu_reading = true;
            self.reload_library(cx);
        }
    }

    /// The Library's row for a referenced artifact, when the lists have it.
    fn chip_row(&self, reference: &ArtifactRef) -> Option<Row> {
        let Some(Ok(lists)) = &self.library.lists else {
            return None;
        };
        match &reference.target {
            Target::Page(id) => lists.item_for(None, Some(id)),
            Target::Share(id) | Target::Chat(id) => lists.find(id),
        }
        .cloned()
    }

    /// A chip's menu: Open in Workbench, then the Library's rows for it, or what its own link allows.
    fn artifact_chip_menu(&mut self, menu: PopupMenu, reference: &ArtifactRef, cx: &mut Context<Self>) -> PopupMenu {
        let workspace = cx.weak_entity();
        let open = reference.clone();
        let mut menu = menu.item(PopupMenuItem::new(tr("Open in Workbench")).on_click(move |_, _, cx| {
            let reference = open.clone();
            if let Some(workspace) = workspace.upgrade() {
                workspace.update(cx, |this, cx| this.open_artifact_ref(&reference, cx));
            }
        }));
        let Some(row) = self.chip_row(reference) else {
            return self.link_rows(menu, reference);
        };
        let admin = self.org_admin(cx);
        let mut group = Action::Open.group();
        for action in chip_actions(&row, admin) {
            if action.group() != group {
                menu = menu.separator();
                group = action.group();
            }
            menu = menu.item(PopupMenuItem::new(action.label()).on_click(self.chip_action(action, &row, cx)));
        }
        menu
    }

    /// Before the Library has the artifact: Open in browser and Copy link from the reference's own link, and a line
    /// that says the other rows come with the Library.
    fn link_rows(&self, mut menu: PopupMenu, reference: &ArtifactRef) -> PopupMenu {
        let link = reference
            .link
            .as_deref()
            .and_then(|link| library::reader_url(&self.gateway.site_url(), link));
        if let Some(link) = link {
            let copy = link.clone();
            menu = menu
                .item(
                    PopupMenuItem::new(Action::Browser.label())
                        .on_click(move |_, _, cx| crate::external_link::open(&link, cx)),
                )
                .separator()
                .item(
                    PopupMenuItem::new(Action::Copy.label())
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                );
        }
        let line = match (self.library.card_menu_reading, &self.library.lists) {
            (true, _) => "Reading your Library…",
            (false, Some(Err(_))) => "Couldn't read your Library.",
            (false, _) => "Not in your Library yet.",
        };
        menu.separator().label(line)
    }

    /// A Library row's click: the action on the row, after the menu has closed and given focus back, and only while
    /// the same account is signed in. A dialog it opens shows over the conversation, as a page card's does.
    fn chip_action(
        &self,
        action: Action,
        row: &Row,
        cx: &Context<Self>,
    ) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
        let workspace = cx.weak_entity();
        let row = row.clone();
        let marker = self.gateway.marker();
        let gateway_url = self.gateway.url().to_string();
        move |_, window, cx| {
            cx.stop_propagation();
            let (workspace, row, marker, gateway_url) =
                (workspace.clone(), row.clone(), marker.clone(), gateway_url.clone());
            window.defer(cx, move |window, cx| {
                if let Some(workspace) = workspace.upgrade() {
                    workspace.update(cx, |this, cx| {
                        if this.gateway.marker() == marker && this.gateway.url() == gateway_url {
                            this.library_action(action, &row, window, cx);
                            this.library.dialog_from_card = this.library.dialog.is_some();
                        }
                    });
                }
            });
        }
    }
}

#[cfg(test)]
#[path = "library_action_tests.rs"]
mod tests;
