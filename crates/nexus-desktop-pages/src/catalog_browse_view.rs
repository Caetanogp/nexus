//! Browse's drawing: the search and kind filter, then Explore's sections or one list, and each item as a row.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::catalog_browse::{BrowsePage, Card, Section, Shown, offered_kinds, trust_mark};
use super::{Load, PageId, palette, ui};
use crate::palette::Palette;

pub(crate) const LEAD: &str = "Setups, MCP servers, themes and bots that people and companies publish on Nexus. \
     Open one to see what adding it does before you add it.";

impl Render for BrowsePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let mut page = v_flex()
            .w_full()
            .gap(px(12.))
            .child(ui::lead(LEAD, palette))
            .child(ui::input_box(&self.search, palette))
            .child(self.kinds(palette, cx));
        page = match self.shown.clone() {
            Shown::Idle => page.child(
                v_flex()
                    .gap(px(8.))
                    .child(ui::note(
                        "Browsing reads the public catalog from Nexus. It sends nothing about you.",
                        palette,
                    ))
                    .child(
                        h_flex().child(
                            ui::button("browse-start", "Show the catalog", palette)
                                .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
                        ),
                    ),
            ),
            Shown::Explore(Load::Loading)
            | Shown::Results {
                cards: Load::Loading, ..
            } => page.child(ui::skeleton(4, palette)),
            Shown::Explore(Load::Failed(why))
            | Shown::Results {
                cards: Load::Failed(why),
                ..
            } => page.child(self.failed(why, palette, cx)),
            Shown::Explore(Load::Ready(sections)) => self.explore(page, &sections, palette, cx),
            Shown::Results {
                cards: Load::Ready(cards),
                next,
                more,
                more_failed,
            } => self.results(page, &cards, next.is_some(), more, more_failed, palette, cx),
        };
        page
    }
}

impl BrowsePage {
    fn kinds(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let mut row = h_flex().gap(px(6.)).flex_wrap();
        for (kind, label) in offered_kinds(&self.kinds_off) {
            row = row.child(
                ui::chip(
                    SharedString::from(format!("browse-kind-{}", kind.unwrap_or("all"))),
                    label,
                    self.kind == kind,
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.pick_kind(kind, cx))),
            );
        }
        row
    }

    fn failed(&self, why: SharedString, palette: Palette, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap(px(8.))
            .child(ui::error_line(why, palette))
            .child(h_flex().child(
                ui::button("browse-retry", "Try again", palette).on_click(cx.listener(|this, _, _, cx| this.load(cx))),
            ))
    }

    fn explore(&self, mut page: Div, sections: &[Section], palette: Palette, cx: &mut Context<Self>) -> Div {
        if sections.is_empty() {
            return page.child(self.nothing_yet(palette));
        }
        for section in sections {
            page = page
                .child(ui::section_head(section.title, palette))
                .child(self.list(&section.cards, palette, cx));
        }
        page
    }

    #[allow(clippy::too_many_arguments)]
    fn results(
        &self,
        page: Div,
        cards: &[Card],
        has_more: bool,
        more: bool,
        more_failed: Option<String>,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        if cards.is_empty() {
            let query = self.query(cx);
            let detail = if query.is_empty() {
                "Nothing of this kind is published yet.".to_string()
            } else {
                format!("Nothing matches “{query}”. Try fewer words, or another kind.")
            };
            return page.child(ui::empty("No items", detail, palette));
        }
        let mut page = page.child(self.list(cards, palette, cx));
        if has_more {
            let button = if more {
                ui::disabled_button("browse-more", "Loading…", palette)
            } else {
                ui::button("browse-more", "Show more", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.show_more(cx)))
            };
            page = page.child(h_flex().child(button));
        }
        if let Some(why) = more_failed {
            page = page.child(ui::error_line(why, palette));
        }
        page
    }

    fn nothing_yet(&self, palette: Palette) -> Div {
        let navigate = self.device.navigate.clone();
        ui::empty(
            "Nothing published yet",
            "Publish a skill from Skills, or bring your setup and publish it as one link.",
            palette,
        )
        .child(
            div().mt(px(6.)).child(
                ui::button("browse-bring-setup", "Bring your setup", palette)
                    .on_click(move |_, window, cx| navigate(PageId::ImportSetup, window, cx)),
            ),
        )
    }

    fn list(&self, cards: &[Card], palette: Palette, cx: &mut Context<Self>) -> Div {
        let mut card_frame = ui::card_frame(palette);
        for (index, card) in cards.iter().enumerate() {
            if index > 0 {
                card_frame = card_frame.child(ui::card_rule(palette));
            }
            card_frame = card_frame.child(ui::card_row().child(self.row(card, palette, cx)));
        }
        card_frame
    }

    fn row(&self, card: &Card, palette: Palette, cx: &mut Context<Self>) -> Div {
        let mut head = h_flex().gap(px(8.)).items_center().child(
            div()
                .text_size(px(14.))
                .text_color(palette.foreground)
                .child(card.title.clone()),
        );
        head = head.child(ui::pill(
            super::import_setup_install_view::kind_label(&card.kind),
            palette,
        ));
        if let Some(mark) = trust_mark(&card.trust) {
            head = head.child(ui::pill(mark, palette));
        }
        let mut lines = v_flex()
            .gap(px(2.))
            .flex_1()
            .min_w(px(0.))
            .child(head)
            .child(ui::footnote(card.byline(), palette));
        if !card.summary.is_empty() {
            lines = lines.child(ui::note(card.summary.clone(), palette));
        }
        if let Some(note) = &card.note {
            lines = lines.child(ui::footnote(format!("Staff pick: {note}"), palette));
        }
        let action = if self.account.is_some() {
            let item = card.clone();
            ui::button(
                SharedString::from(format!("browse-open-{}", card.key())),
                "View",
                palette,
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open(&item, window, cx)))
            .into_any_element()
        } else {
            ui::requires_sign_in(palette).into_any_element()
        };
        h_flex()
            .w_full()
            .gap(px(12.))
            .items_start()
            .child(lines)
            .child(div().flex_none().child(action))
    }
}
