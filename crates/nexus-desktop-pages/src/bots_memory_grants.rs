//! The bot page Overview's "Project memory", read-only: each project whose shared notes the bot may read or write,
//! with its access. Shown only with `NEXUS_UI_PROJECT_MEMORY` on (the page itself needs the bots UI), and not at all
//! where Gateway keeps no grants. A project's row opens its page on General, where an admin changes the grant; a
//! project not in the person's list shows by its id, with no link. The model is `models/bots_memory_grants.rs`.

use std::rc::Rc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::project_memory::BotGrant;
use nexus_desktop_models::bots::Load;
use nexus_desktop_models::project_memory_grants::access_line;

use super::BotPage;
use super::overview::{COLUMN, KEY_WIDTH};
use crate::palette::Palette;
use crate::ui;

/// Opens Gateway project `id`'s page on its General tab. The window gives it ([`BotPage::set_open_project`]).
pub type OpenProject = Rc<dyn Fn(&str, &mut Window, &mut App)>;

impl BotPage {
    /// The window's way to open a project's page, for the Project memory rows.
    pub fn set_open_project(&mut self, open: OpenProject) {
        self.open_project = Some(open);
    }

    /// Read the bot's grants on project memory again, when the section shows.
    pub(super) fn load_memory_grants(&mut self, cx: &mut Context<Self>) {
        if !self.memory_grants_on {
            return;
        }
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.load_memory_grants(&id, cx));
    }

    /// Project memory, or nothing: the flag off, or a Gateway without grants.
    pub(super) fn render_memory_grants(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.memory_grants_on {
            return None;
        }
        let body: Vec<AnyElement> = match self.bots.read(cx).memory_grants(&self.id).clone() {
            Load::Ready(None) => return None,
            Load::Idle | Load::Loading => vec![
                ui::note("Reading…", palette)
                    .debug_selector(|| "bot-memory-grants-loading".into())
                    .into_any_element(),
            ],
            Load::Failed(line) => vec![ui::error_line(line, palette).into_any_element()],
            Load::Ready(Some(grants)) if grants.is_empty() => vec![
                ui::note("No project shares its memory with this bot.", palette)
                    .debug_selector(|| "bot-memory-grants-empty".into())
                    .into_any_element(),
            ],
            Load::Ready(Some(grants)) => grants
                .iter()
                .enumerate()
                .map(|(ix, grant)| self.render_memory_grant(ix, grant, palette))
                .collect(),
        };
        Some(
            h_flex()
                .debug_selector(|| "bot-memory-grants".into())
                .w_full()
                .max_w(px(COLUMN))
                .items_start()
                .gap(px(12.))
                .child(
                    div()
                        .w(px(KEY_WIDTH))
                        .flex_none()
                        .pt(px(2.))
                        .text_size(px(13.))
                        .text_color(palette.muted)
                        .child("Project memory"),
                )
                .child(v_flex().flex_1().min_w_0().gap(px(6.)).children(body))
                .into_any_element(),
        )
    }

    /// One project's row: its name (else its id) and the access the bot has there. A listed project opens.
    fn render_memory_grant(&self, ix: usize, grant: &BotGrant, palette: Palette) -> AnyElement {
        let listed = self.projects.iter().find(|project| project.id == grant.project_id);
        let name = listed.map_or_else(|| grant.project_id.clone(), |project| project.name.clone());
        let row = h_flex()
            .id(("bot-memory-grant", ix))
            .debug_selector(move || format!("bot-memory-grant-{ix}"))
            .gap(px(12.))
            .text_size(px(13.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.foreground)
                    .child(name),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(palette.faint)
                    .child(access_line(grant)),
            );
        match (listed, self.open_project.clone()) {
            (Some(_), Some(open)) => {
                let project = grant.project_id.clone();
                row.cursor_pointer()
                    .hover(|style| style.text_color(palette.strong))
                    .on_click(move |_, window, cx| open(&project, window, cx))
                    .into_any_element()
            }
            _ => row.into_any_element(),
        }
    }
}

#[cfg(test)]
#[path = "bots/memory_grants_tests.rs"]
mod tests;
