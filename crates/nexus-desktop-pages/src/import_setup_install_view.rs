//! "Add from a link"'s drawing: the item, what adding it brings, Add to Nexus, and what it did.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_importers::catalog::{Contents, Kind, Row};
use nexus_importers::plan::Existing;
use nexus_workbench::mcp_servers::CustomName;

use super::import_setup::{ImportSetupPage, Outcome};
use super::import_setup_install::{Adding, Install, Item, Kind as ItemKind};
use super::{Load, PageId, ui};
use crate::palette::Palette;

/// The Add action saves the filtered plan, even when the preview lists more entries.
#[derive(Debug, PartialEq, Eq)]
enum SetupAction<'a> {
    Add,
    Disabled(Option<&'a str>),
}

/// Count only catalog skips without a matching row. Each visible note covers one occurrence.
fn server_notes(skipped: &[(String, String)], rows: &[Row]) -> Vec<String> {
    let mut counts = std::collections::BTreeMap::new();
    for (key, reason) in skipped {
        if key == Kind::Mcp.label() {
            *counts.entry(reason.as_str()).or_insert(0usize) += 1;
        }
    }
    for row in rows {
        if row.kind == Kind::Mcp
            && !row.adds
            && let Some(note) = row.note.as_deref()
            && let Some(count) = counts.get_mut(note)
        {
            *count = count.saturating_sub(1);
        }
    }
    counts
        .into_iter()
        .filter_map(|(reason, count)| match count {
            0 => None,
            1 => Some(format!("Skipped 1 MCP server. {reason}")),
            n => Some(format!("Skipped {n} MCP servers. {reason}")),
        })
        .collect()
}

fn completion_notes(outcome: &Outcome, rows: &[Row]) -> Vec<String> {
    let mut notes = server_notes(&outcome.skipped, rows);
    notes.extend(
        outcome
            .skipped
            .iter()
            .filter(|(key, _)| key != Kind::Mcp.label())
            .map(|(key, reason)| format!("{key}: {reason}")),
    );
    notes.extend(outcome.problems.iter().cloned());
    notes
}

fn setup_action(contents: &Contents) -> SetupAction<'_> {
    if !contents.plan.is_empty() {
        SetupAction::Add
    } else if !contents.plan.skipped.is_empty() {
        let reason = contents.plan.skipped.iter().find(|(key, _)| key != Kind::Mcp.label());
        SetupAction::Disabled(reason.map(|(_, reason)| reason.as_str()))
    } else if contents.rows.is_empty()
        || contents
            .rows
            .iter()
            .any(|row| row.kind == Kind::Mcp && CustomName::parse(&row.name).is_err())
    {
        SetupAction::Disabled(Some("No entries are available to add."))
    } else {
        SetupAction::Disabled(Some("Everything in it is already in Nexus."))
    }
}

fn alternate_name_note(original: &str, proposed: &str) -> String {
    if CustomName::parse(original).is_err() {
        format!("The name {original} is unavailable. Add this server as {proposed}.")
    } else {
        format!("A server named {original} is already in Nexus. Add this one as {proposed}, or leave yours as it is.")
    }
}

impl ImportSetupPage {
    pub(crate) fn render_install(&self, install: &Install, palette: Palette, cx: &mut Context<Self>) -> Div {
        let block = v_flex().gap(px(8.)).child(heading(install, palette, cx));
        let block = block.when_some(install.previous.clone(), |block, notice| {
            block.child(ui::note(notice, palette))
        });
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
        let contents = install.contents(&existing).unwrap_or_default();
        for row in &contents.rows {
            card = card.child(ui::card_rule(palette)).child(content_row(row, palette));
        }
        if contents.rows.is_empty() && contents.plan.skipped.is_empty() {
            card = card
                .child(ui::card_rule(palette))
                .child(ui::card_row().child(ui::note("This setup has no usable entries.", palette)));
        } else if !contents.plan.is_empty() && !matches!(install.adding, Adding::Done(_)) {
            card = card.child(ui::card_rule(palette)).child(ui::card_row().child(effects(
                &contents.plan,
                &item.snapshot.version.to_string(),
                palette,
            )));
        }
        let block = block.child(card);
        match &install.adding {
            Adding::Done(outcome) => block.child(done(outcome, &contents.rows, palette, cx)),
            adding => {
                let ready = matches!(self.existing, Load::Ready(_));
                let mut block = block;
                for note in server_notes(&contents.plan.skipped, &contents.rows) {
                    block = block.child(ui::footnote(note, palette));
                }
                let action = setup_action(&contents);
                let review_id = install.review_id;
                let button = match (adding, ready && action == SetupAction::Add) {
                    (Adding::Busy, _) => ui::disabled_button("install-add", "Adding…", palette),
                    (_, false) => ui::disabled_button("install-add", "Add to Nexus", palette),
                    (_, true) => ui::primary_button("install-add", "Add to Nexus", palette)
                        .on_click(cx.listener(move |this, _, _, cx| this.add_install(review_id, cx))),
                };
                let mut line = h_flex().gap(px(8.)).items_center().child(button).child(
                    ui::ghost_button("install-view-web", "View on the web", palette)
                        .on_click(move |_, _, cx| crate::external_link::open(&web, cx)),
                );
                if ready
                    && !contents.rows.is_empty()
                    && let SetupAction::Disabled(Some(reason)) = action
                {
                    line = line.child(ui::footnote(reason.to_owned(), palette));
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
            lines = lines.child(ui::footnote(alternate_name_note(&offer.draft.name, name), palette));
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
            return block.child(done(outcome, &[], palette, cx));
        }
        let ready = matches!(self.existing, Load::Ready(_));
        let label = match &offer.add_as {
            Some(name) => format!("Add as {name}"),
            None => "Add to Nexus".to_string(),
        };
        let review_id = install.review_id;
        let button = match (&install.adding, ready) {
            (Adding::Busy, _) => ui::disabled_button("install-add", "Adding…", palette),
            (_, false) => ui::disabled_button("install-add", label, palette),
            (_, true) => ui::primary_button("install-add", label, palette)
                .on_click(cx.listener(move |this, _, _, cx| this.add_install(review_id, cx))),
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
/// "Add from a link", or "From Browse" with the way back when Browse opened the item.
fn heading(install: &Install, palette: Palette, cx: &mut Context<ImportSetupPage>) -> Div {
    if !install.from_browse {
        return h_flex().child(ui::section_head("Add from a link", palette));
    }
    h_flex()
        .gap(px(8.))
        .items_center()
        .justify_between()
        .child(ui::section_head("From Browse", palette))
        .child(
            ui::ghost_button("install-back-browse", "Back to Browse", palette)
                .on_click(cx.listener(|this, _, window, cx| (this.ctx.navigate)(PageId::Browse, window, cx))),
        )
}

fn head(item: &Item, palette: Palette) -> Div {
    let mut lines = v_flex().gap(px(2.)).w_full().child(
        h_flex()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(14.))
                    .text_color(palette.foreground)
                    .child(item.snapshot.title.clone()),
            )
            .child(ui::pill(
                kind_label(match item.snapshot.kind {
                    ItemKind::Setup => "setup",
                    ItemKind::Theme => "theme",
                    ItemKind::Bot => "bot",
                    ItemKind::Mcp => "mcp",
                }),
                palette,
            ))
            .when_some(super::catalog_browse::trust_mark(&item.snapshot.trust), |line, mark| {
                line.child(ui::pill(mark, palette))
            }),
    );
    let by = if item.by.is_empty() {
        format!("Version {}", item.snapshot.version)
    } else {
        format!("By {} · version {}", item.by, item.snapshot.version)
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
        Load::Ready(item) => item.snapshot.version.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn kind_label(kind: &str) -> &'static str {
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

fn done(outcome: &Outcome, rows: &[Row], palette: Palette, cx: &mut Context<ImportSetupPage>) -> Div {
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
    for problem in completion_notes(outcome, rows) {
        block = block.child(ui::footnote(problem, palette));
    }
    block
}

#[cfg(test)]
mod tests {
    use super::{SetupAction, alternate_name_note, setup_action};
    use nexus_importers::{
        catalog,
        plan::{Existing, MAX_INSTRUCTIONS},
    };
    use serde_json::json;

    #[test]
    fn distinguishes_unavailable_names_from_existing_servers() {
        assert_eq!(
            alternate_name_note("Nexus", "custom-mcp-1"),
            "The name Nexus is unavailable. Add this server as custom-mcp-1."
        );
        assert!(alternate_name_note("docs", "docs-2").contains("already in Nexus"));
    }

    #[test]
    fn explains_why_a_setup_has_no_eligible_entries() {
        let existing = Existing {
            mcp_servers: vec!["docs".into(), "Nexus".into()],
            ..Default::default()
        };
        let setup = |name| {
            catalog::setup(
                &json!({"mcpServers":[{"name":name,"command":"example"}]}),
                "example",
                &existing,
            )
        };
        assert_eq!(
            setup_action(&setup("docs")),
            SetupAction::Disabled(Some("Everything in it is already in Nexus."))
        );
        assert_eq!(
            setup_action(&setup("Nexus")),
            SetupAction::Disabled(Some("No entries are available to add."))
        );
        assert_eq!(setup_action(&setup("other")), SetupAction::Add);
    }

    #[test]
    fn skipped_instructions_disable_add_only_when_nothing_else_can_install() {
        let mut manifest = json!({"rules":[{"name":"Style","content":"a".repeat(MAX_INSTRUCTIONS)}]});
        let contents = catalog::setup(&manifest, "example", &Existing::default());
        assert!(contents.rows[0].adds);
        assert_eq!(
            setup_action(&contents),
            SetupAction::Disabled(Some(&contents.plan.skipped[0].1))
        );
        manifest["mcpServers"] = json!([{"name":"docs","command":"example"}]);
        let mixed = catalog::setup(&manifest, "example", &Existing::default());
        assert_eq!(setup_action(&mixed), SetupAction::Add);
    }

    #[test]
    fn visible_skips_explain_only_matching_occurrences() {
        let mut contents = catalog::setup(
            &json!({"mcpServers":[{"name":"nexus","command":"demo"}]}),
            "maya/kit",
            &Existing::default(),
        );
        let reason = crate::import_setup::server_exclusion("nexus").expect("reserved");
        contents.rows[0].adds = false;
        contents.rows[0].note = Some(reason.clone());
        crate::import_setup::filter_servers(&mut contents.plan, |_| catalog::Kind::Mcp.label().into());
        assert_eq!(setup_action(&contents), SetupAction::Disabled(None));
        let error = format!("MCP server: {reason}");
        let mut outcome = super::Outcome {
            skipped: contents.plan.skipped.clone(),
            problems: vec![error.clone(), "Save failed".into()],
            ..Default::default()
        };
        assert!(super::server_notes(&contents.plan.skipped, &contents.rows).is_empty());
        assert_eq!(super::completion_notes(&outcome, &contents.rows), outcome.problems);
        outcome.skipped.push(outcome.skipped[0].clone());
        outcome.skipped.push(("instructions".into(), reason.clone()));
        let single = format!("Skipped 1 MCP server. {reason}");
        let other = format!("instructions: {reason}");
        assert_eq!(
            super::completion_notes(&outcome, &contents.rows),
            [&single[..], &other, &error, "Save failed"]
        );
        contents
            .rows
            .extend([contents.rows[0].clone(), contents.rows[0].clone()]);
        assert_eq!(
            super::completion_notes(&outcome, &contents.rows),
            [&other[..], &error, "Save failed"]
        );
        contents.rows.truncate(2);
        contents.rows[0].adds = true;
        contents.rows[1].kind = super::Kind::Skill;
        assert_eq!(
            super::completion_notes(&outcome, &contents.rows)[0],
            format!("Skipped 2 MCP servers. {reason}")
        );
        assert_eq!(outcome.skipped.len(), 3);
    }

    #[test]
    fn malformed_servers_have_safe_notes_before_add_even_without_rows() {
        let mut manifest = json!({"mcpServers":[
            {"name":"","command":"private"}, {"name":"private"}, {"name":"another-private"}
        ]});
        for mixed in [false, true] {
            if mixed {
                manifest["skills"] = json!([{"name":"docs","content":"Read this."}]);
            }
            let contents = catalog::setup(&manifest, "maya/kit", &Existing::default());
            assert_eq!(contents.plan.skipped.len(), 3);
            assert_eq!(contents.rows.len(), usize::from(mixed));
            let expected = [
                "Skipped 2 MCP servers. Each server needs a command or URL.",
                "Skipped 1 MCP server. Each server needs a valid name.",
            ];
            assert_eq!(super::server_notes(&contents.plan.skipped, &contents.rows), expected);
            let outcome = super::Outcome {
                skipped: contents.plan.skipped.clone(),
                ..Default::default()
            };
            assert_eq!(super::completion_notes(&outcome, &contents.rows), expected);
            assert_eq!(
                setup_action(&contents),
                if mixed {
                    SetupAction::Add
                } else {
                    SetupAction::Disabled(None)
                }
            );
        }
    }
}
