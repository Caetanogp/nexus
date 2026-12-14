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
                        "Desktop adds setups and MCP servers. Themes and bots install from their page.",
                        open,
                        palette,
                    ))),
            );
        }
        let existing = match &self.existing {
            Load::Ready(existing) => existing.clone(),
            _ => Existing::default(),
        };
        if item.is_mcp() {
            return self.render_mcp(install, card, block, web, &existing, palette, cx);
        }
        if let Some(contents) = install.contents(&existing) {
            for row in &contents.rows {
                card = card.child(ui::card_rule(palette)).child(content_row(row, palette));
            }
            if contents.rows.is_empty() {
                card = card
                    .child(ui::card_rule(palette))
                    .child(ui::card_row().child(ui::note("This setup is empty.", palette)));
            } else if !matches!(install.adding, Adding::Done(_)) {
                card = card.child(ui::card_rule(palette)).child(ui::card_row().child(effects(
                    &contents.plan,
                    &item.version.to_string(),
                    palette,
                )));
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

impl ImportSetupPage {
    /// An MCP item: the server, a field per value it needs, and Add to Nexus (or "Add as <name>-2" on a name clash).
    #[allow(clippy::too_many_arguments)]
    fn render_mcp(
        &self,
        install: &Install,
        mut card: Div,
        block: Div,
        web: String,
        existing: &Existing,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(offer) = install.mcp(existing) else {
            return block
                .child(card)
                .child(ui::error_line("This MCP server has nothing Nexus can run.", palette));
        };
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
                            .text_color(palette.foreground)
                            .child(offer.draft.name.clone()),
                    )
                    .child(ui::pill(
                        if offer.draft.url.is_some() { "Remote" } else { "Local" },
                        palette,
                    )),
            )
            .child(ui::footnote(offer.detail.clone(), palette).font_family(ui::MONO));
        for note in &offer.notes {
            lines = lines.child(ui::footnote(note.clone(), palette));
        }
        let finished = matches!(install.adding, Adding::Done(_));
        if let Some(name) = offer.add_as.as_ref().filter(|_| !finished) {
            lines = lines.child(ui::footnote(
                format!(
                    "A server named {} is already in Nexus. Add this one as {name}, or leave yours as it is.",
                    offer.draft.name
                ),
                palette,
            ));
        }
        lines = lines.child(ui::footnote(copy_note(&item_version(install)), palette));
        card = card.child(ui::card_rule(palette)).child(ui::card_row().child(lines));
        if !install.values.is_empty() && !finished {
            let what = if offer.draft.url.is_some() {
                "Headers"
            } else {
                "Environment variables"
            };
            let mut fields = v_flex().w_full().gap(px(6.)).child(ui::label(what, palette));
            for (secret, input) in &install.values {
                fields = fields.child(
                    h_flex()
                        .gap(px(6.))
                        .items_center()
                        .child(
                            div()
                                .w(px(200.))
                                .flex_none()
                                .text_size(px(13.))
                                .font_family(ui::MONO)
                                .text_color(palette.foreground)
                                .child(secret.clone()),
                        )
                        .child(div().flex_1().min_w(px(0.)).child(ui::input_box(input, palette))),
                );
            }
            fields = fields.child(ui::footnote(
                "Values go to your keychain, never to Nexus. Leave one empty to fill it in later in Settings › MCP servers.",
                palette,
            ));
            card = card.child(ui::card_rule(palette)).child(ui::card_row().child(fields));
        }
        let block = block.child(card);
        if let Adding::Done(outcome) = &install.adding {
            return block.child(done(outcome, palette, cx));
        }
        let ready = matches!(self.existing, Load::Ready(_));
        let label = match &offer.add_as {
            Some(name) => format!("Add as {name}"),
            None => "Add to Nexus".to_string(),
        };
        let button = match (&install.adding, ready) {
            (Adding::Busy, _) => ui::disabled_button("install-add", "Adding…", palette),
            (_, false) => ui::disabled_button("install-add", label, palette),
            (_, true) => ui::primary_button("install-add", label, palette)
                .on_click(cx.listener(|this, _, _, cx| this.add_install(cx))),
        };
        let mut block = block.child(
            h_flex().gap(px(8.)).items_center().child(button).child(
                ui::ghost_button("install-view-web", "View on the web", palette)
                    .on_click(move |_, _, cx| crate::external_link::open(&web, cx)),
            ),
        );
        if let Adding::Failed(why) = &install.adding {
            block = block.child(ui::error_line(why.clone(), palette));
        }
        block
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

/// What adding the setup does: what it adds, each command it runs, each value it asks for, and that it is a copy.
fn effects(plan: &nexus_importers::Plan, version: &str, palette: Palette) -> Div {
    let effects = nexus_importers::catalog::effects(plan);
    let mut lines = v_flex()
        .w_full()
        .gap(px(4.))
        .child(ui::label("What adding it does", palette));
    if !effects.adds.is_empty() {
        lines = lines.child(ui::footnote(format!("Adds {}.", effects.adds), palette));
    }
    for line in &effects.runs {
        lines = lines.child(
            h_flex()
                .gap(px(6.))
                .child(ui::footnote("Runs", palette))
                .child(ui::footnote(line.clone(), palette).font_family(ui::MONO)),
        );
    }
    if !effects.asks.is_empty() {
        lines = lines.child(ui::footnote(
            format!(
                "Asks you for {}. Values go to your keychain, never to Nexus or the publisher.",
                effects.asks.join(", ")
            ),
            palette,
        ));
    }
    lines.child(ui::footnote(copy_note(version), palette))
}

/// An install is a copy at the version shown: the publisher's later changes never land on their own.
fn copy_note(version: &str) -> String {
    format!("Adds a copy of version {version}. Later versions are offered, never applied on their own.")
}

fn item_version(install: &Install) -> String {
    match &install.item {
        Load::Ready(item) => item.version.to_string(),
        _ => String::new(),
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "setup" => "Setup",
        "theme" => "Theme",
        "bot" => "Bot",
        "mcp" => "MCP server",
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
