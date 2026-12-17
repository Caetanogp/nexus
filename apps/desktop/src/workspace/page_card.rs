//! A page's card, under a chat answer that wrote it or in a Code session: its icon, title and quiet line, then Open,
//! Share and More as icons, each with a tooltip. Share has the page header's faces (`share_ui::share_face`): a lock while
//! only you can open the page, people once someone else can. It opens the Library's Share sheet for the page. More
//! lists the Library's other actions for it (`page_card_menu.rs`).

use crate::workspace::MenuTrigger;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::share_ui::{share_face, share_tip};
use super::{Workspace, glyph, status_glyph};
use crate::library::{Action, Lists, Row};
use crate::palette::Palette;

/// What More leaves out of the Library's menu: what the card already has (Open, Share), and what ends access (Stop
/// sharing, Delete), which stays in the Library.
pub(super) const MORE_SKIPS: [Action; 4] = [Action::Open, Action::Share, Action::Revoke, Action::Delete];

/// Share's tooltip on someone else's page.
pub(super) const NOT_YOURS: &str = "Only its owner can share this Artifact";

/// What the card's Share can do for its page, from the Library's lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CardShare {
    /// The lists have not read the page yet (none read since sign-in, or the page is new). Share reads them, then
    /// opens the sheet.
    Unknown,
    /// One of your pages: Share opens the sheet. True once someone else can open it.
    Mine(bool),
    /// Someone else's page: Share is off and its tooltip says why.
    NotYours,
}

impl CardShare {
    /// Page `page_id`'s state in `lists`, for a person who is an `admin` or not.
    pub(super) fn of(lists: Option<&Lists>, page_id: &str, admin: bool) -> CardShare {
        let Some(lists) = lists else {
            return CardShare::Unknown;
        };
        match lists.item_for(None, Some(page_id)) {
            None => CardShare::Unknown,
            Some(row) if row.actions(admin).contains(&Action::Share) => CardShare::Mine(lists.shared(row)),
            Some(_) => CardShare::NotYours,
        }
    }

    /// Share's icon and tooltip.
    pub(super) fn face(self) -> (Lucide, &'static str) {
        match self {
            CardShare::Mine(shared) => (share_face(shared).0, share_tip(shared)),
            CardShare::Unknown => (share_face(false).0, share_tip(false)),
            CardShare::NotYours => (share_face(false).0, NOT_YOURS),
        }
    }
}

/// What a page's card shows, besides its actions.
pub(super) struct PageCard {
    /// Names the card's elements: Open is this id, the rest are its children.
    pub id: ElementId,
    pub page_id: String,
    pub icon: Lucide,
    pub title: SharedString,
    pub note: SharedString,
    /// The page is on screen: Open stays filled.
    pub open: bool,
    /// The page is loading: Open shows the turning arc and takes no clicks.
    pub opening: bool,
}

impl Workspace {
    /// Whether the person is an owner or admin of the organization: the Library's actions depend on it.
    pub(super) fn org_admin(&self, cx: &App) -> bool {
        self.org_scope
            .account(cx)
            .is_some_and(|a| matches!(a.role.as_str(), "owner" | "admin"))
    }

    /// What the card for page `page_id` can do with Share.
    pub(super) fn card_share(&self, page_id: &str, cx: &App) -> CardShare {
        let lists = match &self.library.lists {
            Some(Ok(lists)) => Some(lists),
            _ => None,
        };
        CardShare::of(lists, page_id, self.org_admin(cx))
    }

    /// Page `page_id`'s item in the Library's lists, when it has one.
    pub(super) fn card_item(&self, page_id: &str) -> Option<Row> {
        let Some(Ok(lists)) = &self.library.lists else {
            return None;
        };
        lists.item_for(None, Some(page_id)).cloned()
    }

    /// A page's card: its icon, title and quiet line, then Open and Share. `on_hover` runs as the pointer enters and
    /// leaves the card; `on_open` is Open's click. Chat's answers and Code sessions (`code_pages.rs`) show it.
    pub(super) fn page_card(
        &self,
        card: PageCard,
        palette: Palette,
        on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
        on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let PageCard {
            id,
            page_id,
            icon,
            title,
            note,
            open,
            opening,
        } = card;
        let child = |name: &'static str| ElementId::NamedChild(std::sync::Arc::new(id.clone()), name.into());
        h_flex()
            .id(child("card"))
            // A pointer resting on the card: the person is likely to open it, so the web engine starts. A card that
            // scrolls under a still pointer hovers too: `warm_on_hover` waits for the pointer to rest.
            .on_hover(on_hover)
            .max_w(px(460.))
            .gap(px(12.))
            .mt(px(8.))
            .py(px(10.))
            .pl(px(14.))
            .pr(px(10.))
            .rounded(px(12.))
            .bg(palette.raised)
            .child(glyph(icon, palette.icon).size(px(18.)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.foreground)
                            .child(title),
                    )
                    .child(div().text_size(px(12.)).text_color(palette.muted).child(note)),
            )
            .child({
                let card = SharedString::from(format!("{id:?}"));
                let menu = self.render_card_menu(&card, palette, cx);
                h_flex()
                    .flex_none()
                    .relative()
                    .gap(px(4.))
                    .child(self.card_open_button(id.clone(), open, opening, palette, on_open))
                    .child(self.card_share_button(child("share"), &page_id, palette, cx))
                    .child(self.card_more(child("more"), card, page_id, palette, cx))
                    .children(menu)
            })
            .into_any_element()
    }

    /// Open as an icon: filled while the page is on screen, the turning arc while it loads.
    fn card_open_button(
        &self,
        id: ElementId,
        open: bool,
        opening: bool,
        palette: Palette,
        on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let tip = if opening {
            "Opening…"
        } else if open {
            "Showing in the Workbench"
        } else {
            "Open in Workbench"
        };
        let button = card_button(id, palette)
            .when(open || opening, |button| button.bg(palette.selected))
            .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx));
        if opening {
            let arc = self.side.side_chat_arc.clone();
            return button
                .map(|button| match arc {
                    Some(arc) => button.child(arc),
                    None => button.child(status_glyph("opening", Lucide::LoaderCircle, palette.icon, px(16.))),
                })
                .into_any_element();
        }
        button
            .child(glyph(Lucide::PanelRightOpen, palette.icon).size(px(16.)))
            .when(!open, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(palette.selected))
                    .active(|style| style.opacity(0.8))
                    .on_click(on_open)
            })
            .into_any_element()
    }

    /// Share as an icon, with the page header's faces. Off, with the reason, on someone else's page.
    fn card_share_button(&self, id: ElementId, page_id: &str, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let share = self.card_share(page_id, cx);
        let (icon, tip) = share.face();
        let button = card_button(id, palette).tooltip(move |window, cx| Tooltip::new(tip).build(window, cx));
        if share == CardShare::NotYours {
            return button
                .child(glyph(icon, palette.icon).size(px(16.)).opacity(0.4))
                .into_any_element();
        }
        let page_id = page_id.to_string();
        button
            .child(glyph(icon, palette.icon).size(px(16.)))
            .cursor_pointer()
            .hover(|style| style.bg(palette.selected))
            .active(|style| style.opacity(0.8))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.share_card_page(&page_id, window, cx);
            }))
            .into_any_element()
    }

    /// More as an icon, like Open and Share beside it, on `selected` while its menu (`page_card_menu.rs`) is open.
    fn card_more(
        &self,
        id: ElementId,
        card: SharedString,
        page_id: String,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.card_menu_open(&card);
        let is_open = card.clone();
        card_button(id, palette)
            .when(open, |button| button.bg(palette.selected))
            .child(glyph(Lucide::Ellipsis, palette.icon).size(px(16.)))
            .cursor_pointer()
            .hover(|style| style.bg(palette.selected))
            .active(|style| style.opacity(0.8))
            .when(!open, |button| {
                button.tooltip(|window, cx| Tooltip::new("More actions").build(window, cx))
            })
            .menu_trigger(
                open,
                cx,
                move |this| this.card_menu_open(&is_open),
                move |this, _, cx| this.toggle_card_menu(card.clone(), page_id.clone(), cx),
            )
            .into_any_element()
    }
}

/// A card's 28 px icon button on the `hover` fill, as Open was.
fn card_button(id: ElementId, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(palette.hover)
}

#[cfg(test)]
#[path = "page_card_tests.rs"]
mod tests;
