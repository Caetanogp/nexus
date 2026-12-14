//! "Add from a link"'s drawing: the item, what adding it brings, Add to Nexus, and what it did.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_importers::catalog::Row;
use nexus_importers::plan::Existing;

use super::import_setup::{ImportSetupPage, Outcome};
use super::import_setup_install::{Adding, Install, Item};
use super::{Load, PageId, ui};
use crate::palette::Palette;

impl ImportSetupPage {
    pub(crate) fn render_install(&self, install: &Install, palette: Palette, cx: &mut Context<Self>) -> Div {
        let block = v_flex().gap(px(8.)).child(ui::section_head("Add from a link", palette));
        let link = match &install.link {
            Ok(link) => link,
            Err(why) => return block.child(ui::error_line(why.clone(), palette)),
        };
        let item = match &install.item {
            Load::Loading => return block.child(ui::skeleton(2, palette)),
            Load::Failed(why) => return block.child(ui::error_line(why.clone(), palette)),
            Load::Ready(item) => item,
        };
        let web = link.web_url(&self.ctx.gateway.site_url());
        let mut card = ui::card_frame(palette).child(ui::card_row().child(head(item, palette)));
        if !item.installs_here() {
            let open = ui::button("install-open-web", "Open on the web", palette)
                .on_click(move |_, _, cx| crate::external_link::open(&web, cx));
            return block.child(
                card.child(ui::card_rule(palette))
                    .child(ui::card_row().child(ui::setting(
                        "Add it on the web",
                        "Desktop adds setups. Themes and bots install from their page.",
                        open,
                        palette,
                    ))),
            );
        }
        let existing = match &self.existing {
            Load::Ready(existing) => existing.clone(),
            _ => Existing::default(),
        };
        if let Some(contents) = install.contents(&existing) {
            for row in &contents.rows {
                card = card.child(ui::card_rule(palette)).child(content_row(row, palette));
            }
            if contents.rows.is_empty() {
                card = card
                    .child(ui::card_rule(palette))
                    .child(ui::card_row().child(ui::note("This setup is empty.", palette)));
            }
        }
        let block = block.child(card);
        match &install.adding {
            Adding::Done(outcome) => block.child(done(outcome, palette, cx)),
            adding => {
                let ready = matches!(self.existing, Load::Ready(_));
                let adds = install
                    .contents(&existing)
                    .is_some_and(|contents| contents.rows.iter().any(|row| row.adds));
                let button = match (adding, ready && adds) {
                    (Adding::Busy, _) => ui::disabled_button("install-add", "Adding…", palette),
                    (_, false) => ui::disabled_button("install-add", "Add to Nexus", palette),
                    (_, true) => ui::primary_button("install-add", "Add to Nexus", palette)
                        .on_click(cx.listener(|this, _, _, cx| this.add_install(cx))),
                };
                let mut line = h_flex().gap(px(8.)).items_center().child(button).child(
                    ui::ghost_button("install-view-web", "View on the web", palette)
                        .on_click(move |_, _, cx| crate::external_link::open(&web, cx)),
                );
                if ready && !adds {
                    line = line.child(ui::footnote("Everything in it is already in Nexus.", palette));
                }
                let mut block = block.child(line);
                if let Adding::Failed(why) = adding {
                    block = block.child(ui::error_line(why.clone(), palette));
                }
                block
            }
        }
    }
}

/// Title, kind and version, who published it, and its summary.
fn head(item: &Item, palette: Palette) -> Div {
    let mut lines = v_flex().gap(px(2.)).w_full().child(
        h_flex()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(palette.foreground)
                    .child(item.title.clone()),
            )
            .child(ui::pill(kind_label(&item.kind), palette))
            .when(item.trust == "verified", |line| {
                line.child(ui::pill("Verified", palette))
            }),
    );
    let by = if item.by.is_empty() {
        format!("Version {}", item.version)
    } else {
        format!("By {} · version {}", item.by, item.version)
    };
    lines = lines.child(ui::footnote(by, palette));
    if !item.summary.trim().is_empty() {
        lines = lines.child(ui::note(item.summary.clone(), palette));
    }
    lines
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "setup" => "Setup",
        "theme" => "Theme",
        "bot" => "Bot",
        _ => "Item",
    }
}

fn content_row(row: &Row, palette: Palette) -> Div {
    let mut lines = v_flex()
        .w_full()
        .min_w_0()
        .gap(px(2.))
        .child(
            h_flex()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(if row.adds { palette.foreground } else { palette.muted })
                        .child(row.name.clone()),
                )
                .child(ui::pill(row.kind.label(), palette)),
        )
        .when(!row.detail.is_empty(), |lines| {
            lines.child(ui::footnote(row.detail.clone(), palette))
        });
    if let Some(note) = &row.note {
        lines = lines.child(ui::footnote(note.clone(), palette));
    }
    ui::card_row().child(lines)
}

fn done(outcome: &Outcome, palette: Palette, cx: &mut Context<ImportSetupPage>) -> Div {
    let mut parts = Vec::new();
    if !outcome.skills.is_empty() {
        let n = outcome.skills.len();
        parts.push(format!("{n} skill{}", if n == 1 { "" } else { "s" }));
    }
    if !outcome.servers.is_empty() {
        let n = outcome.servers.len();
        parts.push(format!("{n} MCP server{}", if n == 1 { "" } else { "s" }));
    }
    if outcome.instructions {
        parts.push("your instructions".into());
    }
    let said = if parts.is_empty() {
        "Added. Nothing new to save.".to_string()
    } else {
        format!("Added to Nexus: {}.", parts.join(", "))
    };
    let mut block =
        v_flex()
            .gap(px(4.))
            .child(h_flex().gap(px(8.)).items_center().child(ui::note(said, palette)).when(
                !outcome.servers.is_empty(),
                |line| {
                    line.child(
                        ui::ghost_button("install-open-mcp", "Open MCP servers", palette)
                            .on_click(cx.listener(|this, _, window, cx| (this.ctx.navigate)(PageId::Mcp, window, cx))),
                    )
                },
            ));
    for problem in &outcome.problems {
        block = block.child(ui::footnote(problem.clone(), palette));
    }
    block
}
