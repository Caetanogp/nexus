//! Bring your setup's drawing: the project folder, each tool's rows with a checkbox, Import, and what it did.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_importers::{Found, Item, Scope, Source};

use super::import_setup::{ImportSetupPage, LEAD, Outcome, Published, Publishing};
use super::{Load, PageId, palette, ui};
use crate::palette::Palette;

impl Render for ImportSetupPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        if !self.retain_current_review() {
            return ui::empty(
                "Sign-in changed",
                "Sign in and reopen Bring your setup. Open the install link again to review it if needed.",
                palette,
            );
        }
        self.make_value_fields(window, cx);
        let mut page = v_flex().w_full().gap(px(12.));
        if let Some(install) = &self.install {
            // Apart from the scan below it: the link is its own task.
            page = page.child(self.render_install(install, palette, cx).pb(px(16.)));
        }
        page = page
            .child(ui::lead(LEAD, palette))
            .child(self.render_project(palette, cx));
        if let Some(outcome) = &self.outcome {
            page = page.child(self.render_outcome(outcome, palette, cx));
        }
        match (&self.found, &self.existing) {
            (Load::Failed(error), _) | (_, Load::Failed(error)) => {
                // In a row, so the button keeps its own width instead of the page's.
                return page.child(ui::error_line(error.clone(), palette)).child(
                    h_flex().child(
                        ui::button("import-setup-retry", "Try again", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
                );
            }
            (Load::Ready(found), Load::Ready(existing)) => {
                if found.is_empty() {
                    return page.child(ui::note(
                        "No Claude Code, Cursor or Codex setup was found on this computer.",
                        palette,
                    ));
                }
                for source in Source::ALL {
                    let rows: Vec<&Found> = found.iter().filter(|row| row.source == source).collect();
                    if rows.is_empty() {
                        continue;
                    }
                    let mut card = ui::card_frame(palette);
                    for (index, row) in rows.into_iter().enumerate() {
                        if index > 0 {
                            card = card.child(ui::card_rule(palette));
                        }
                        card = card.child(self.render_row(row, existing.already(row), palette, cx));
                    }
                    page = page
                        .child(
                            h_flex()
                                .gap(px(8.))
                                .items_baseline()
                                .child(ui::section_head(source.label(), palette))
                                .child(ui::footnote(nexus_importers::summary(found, source), palette)),
                        )
                        .child(card);
                }
            }
            _ => return page.child(ui::skeleton(4, palette)),
        }
        page.child(self.render_footer(palette, cx))
    }
}

impl ImportSetupPage {
    fn render_project(&self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = match &self.project {
            Some(folder) => nexus_desktop_services::paths::shown(folder),
            None => "Also look in a project's .claude, .cursor, CLAUDE.md and AGENTS.md.".into(),
        };
        ui::setting(
            "Project folder",
            detail,
            ui::button("import-setup-project", "Choose folder…", palette)
                .on_click(cx.listener(|this, _, window, cx| this.choose_project(window, cx))),
            palette,
        )
    }

    fn render_row(&self, row: &Found, already: Option<&'static str>, palette: Palette, cx: &mut Context<Self>) -> Div {
        let picked = self.picked.contains(&row.key);
        let key = row.key.clone();
        let mut lines = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(palette.foreground)
                            .child(row.name.clone()),
                    )
                    .child(ui::pill(row.item.kind_label(), palette))
                    .when(row.scope == Scope::Project, |line| {
                        line.child(ui::scope_tag(Lucide::Folder, "Project", palette))
                    }),
            )
            .child(ui::footnote(origin_line(row), palette));
        for note in already.into_iter().map(str::to_string).chain(row.notes.iter().cloned()) {
            lines = lines.child(ui::footnote(note, palette));
        }
        ui::card_row().gap(px(12.)).items_start().child(
            h_flex()
                .id(SharedString::from(format!("import-setup-row-{key}")))
                .gap(px(12.))
                .items_start()
                .w_full()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(&key, cx)))
                .child(checkbox(picked, palette))
                .child(lines),
        )
    }

    fn render_footer(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let plan = self.plan();
        let count = plan.as_ref().map_or(0, |plan| {
            plan.skills.len() + plan.mcp_servers.len() + usize::from(plan.instructions.is_some())
        });
        let label = match (self.busy, count) {
            (true, _) => "Importing…".to_string(),
            (false, 0) => "Import".to_string(),
            (false, n) => format!("Import {n}"),
        };
        let button = if self.busy || count == 0 {
            ui::disabled_button("import-setup-run", label, palette)
        } else {
            ui::primary_button("import-setup-run", label, palette)
                .on_click(cx.listener(|this, _, _, cx| this.import(cx)))
        };
        h_flex()
            .gap(px(8.))
            .child(button)
            .child(
                ui::ghost_button("import-setup-rescan", "Scan again", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .when_some(self.problem.clone(), |row, problem| {
                row.child(ui::error_line(problem, palette))
            })
    }

    fn render_outcome(&self, outcome: &Outcome, palette: Palette, cx: &mut Context<Self>) -> Div {
        let mut card = ui::card_frame(palette);
        let mut first = true;
        let mut rule = |card: Div| {
            if std::mem::take(&mut first) {
                card
            } else {
                card.child(ui::card_rule(palette))
            }
        };
        for skill in &outcome.skills {
            let skill_ = skill.clone();
            let action: AnyElement = match (self.publishing, self.published.get(&skill.id)) {
                (Publishing::Available, None | Some(Published::Failed(_))) if !skill.id.is_empty() => ui::button(
                    SharedString::from(format!("import-setup-publish-{}", skill.id)),
                    "Publish to your profile",
                    palette,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.publish(&skill_, cx)))
                .into_any_element(),
                (_, Some(Published::Busy)) => ui::note("Publishing…", palette).into_any_element(),
                (_, Some(Published::Done(Some(link)))) => {
                    let link = link.clone();
                    ui::web_link(
                        SharedString::from(format!("import-setup-link-{}", skill.id)),
                        "On your profile",
                        palette,
                    )
                    .on_click(move |_, _, cx| crate::external_link::open(&link, cx))
                    .into_any_element()
                }
                (_, Some(Published::Done(None))) => {
                    ui::note("Published. Pick a handle to get its link.", palette).into_any_element()
                }
                _ => div().into_any_element(),
            };
            let failed = match self.published.get(&skill.id) {
                Some(Published::Failed(why)) => Some(why.clone()),
                _ => None,
            };
            card = rule(card).child(
                ui::card_row().child(
                    v_flex()
                        .w_full()
                        .gap(px(4.))
                        .child(ui::setting(skill.name.clone(), "Imported as a skill", action, palette))
                        .when_some(failed, |lines, why| lines.child(ui::error_line(why, palette))),
                ),
            );
        }
        if outcome.instructions {
            card = rule(card).child(ui::card_row().child(ui::setting_lines(
                "Instructions",
                "Added to your instructions. New agent sessions read them.",
                palette,
            )));
        }
        if !outcome.servers.is_empty() {
            card = rule(card).child(
                ui::card_row().child(ui::setting(
                    outcome.servers.join(", "),
                    "Added to your MCP servers. Fill in any value they need there.",
                    ui::button("import-setup-open-mcp", "Open MCP servers", palette)
                        .on_click(cx.listener(|this, _, window, cx| (this.ctx.navigate)(PageId::Mcp, window, cx))),
                    palette,
                )),
            );
        }
        let mut block = v_flex()
            .gap(px(8.))
            .child(ui::section_head("Imported", palette))
            .child(card);
        if self.publishing == Publishing::Available {
            block = block.child(self.render_bundle(outcome, palette, cx));
        }
        for (key, reason) in &outcome.skipped {
            block = block.child(ui::footnote(format!("{key}: {reason}"), palette));
        }
        for problem in &outcome.problems {
            block = block.child(ui::footnote(problem.clone(), palette));
        }
        block
    }
}

impl ImportSetupPage {
    /// The next step after an import: "Publish as a setup", one link for everything it brought.
    fn render_bundle(&self, outcome: &Outcome, palette: Palette, cx: &mut Context<Self>) -> Div {
        let Some((_, left)) = super::import_setup::setup_body(outcome) else {
            return div();
        };
        let action: AnyElement = match &self.bundle {
            None | Some(Published::Failed(_)) => {
                ui::primary_button("import-setup-publish-setup", "Publish as a setup", palette)
                    .on_click(cx.listener(|this, _, _, cx| this.publish_setup(cx)))
                    .into_any_element()
            }
            Some(Published::Busy) => ui::note("Publishing…", palette).into_any_element(),
            Some(Published::Done(Some(link))) => {
                let link = link.clone();
                ui::web_link("import-setup-setup-link", "On your profile", palette)
                    .on_click(move |_, _, cx| crate::external_link::open(&link, cx))
                    .into_any_element()
            }
            Some(Published::Done(None)) => {
                ui::note("Published. Pick a handle to get its link.", palette).into_any_element()
            }
        };
        let mut lines = v_flex().w_full().gap(px(4.)).child(ui::setting(
            "Share it as one setup",
            "Your skills and MCP servers as one link anyone can add, in Nexus, Claude Code, Codex or Cursor. Values and instructions stay private.",
            action,
            palette,
        ));
        if let Some(Published::Failed(why)) = &self.bundle {
            lines = lines.child(ui::error_line(why.clone(), palette));
        }
        for why in left {
            lines = lines.child(ui::footnote(format!("Left out of the setup: {why}"), palette));
        }
        ui::card_frame(palette).child(ui::card_row().child(lines))
    }
}

/// "Claude Code subagent · ~/.claude/agents/x.md": where the row comes from.
fn origin_line(row: &Found) -> String {
    match &row.item {
        Item::Skill(draft) => format!("{} · {}", row.origin, draft.description),
        _ => row.origin.clone(),
    }
}

/// A 16 px box: filled with a check when picked.
fn checkbox(picked: bool, palette: Palette) -> Div {
    let frame = div()
        .flex_none()
        .mt(px(1.))
        .size(px(16.))
        .rounded(px(4.))
        .border_1()
        .flex()
        .items_center()
        .justify_center();
    if picked {
        frame
            .border_color(palette.primary)
            .bg(palette.primary)
            .child(ui::icon(Lucide::Check, palette.primary_foreground).size(px(12.)))
    } else {
        frame.border_color(palette.border)
    }
}
