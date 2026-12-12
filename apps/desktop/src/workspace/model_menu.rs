//! Model picker state, model list helpers, and model and agent marks.

use gpui_kit::prelude::*;
use gpui_kit::*;

use super::Workspace;
use super::overlay::OverlaySlot;
use nexus_workbench::event::SessionAgent;

use super::new_code::agent_maker;
use crate::model::{AUTO, maker_name, provider_of};
use crate::palette::Palette;

impl Workspace {
    /// Empty the search and show the list from the top.
    pub(super) fn reset_model_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.composer.state(cx).picker.search.clone();
        let mut query = self
            .composer
            .edit(cx, |composer, _| std::mem::take(&mut composer.picker.query));
        super::picker_navigation::clear_search(&mut query, &search, window, cx);
        self.composer.edit(cx, |composer, _| {
            composer.picker.query = query;
            composer.picker.cursor = 0;
            composer.picker.cursor_on_open = false;
            composer.picker.visible_rows.clear();
            composer.picker.to_top();
        });
        self.reveal_model_cursor(cx);
    }

    /// Scroll the list to the item that shows the cursor's row.
    pub(super) fn reveal_model_cursor(&self, cx: &App) {
        let launch = self.launch_list(cx);
        let picker = &self.composer.state(cx).picker;
        picker.sync(launch.items_len());
        let Some(item) = launch.item_of_cursor(picker.cursor) else {
            return;
        };
        picker.list.scroll_to_reveal_item(item);
    }

    /// Keep the active identity through asynchronous catalog changes and Favorites edits. The open model menu calls it
    /// as it draws, before it reads the rows (`render_launch_model_menu`), and the menu's keys before they move.
    pub(super) fn sync_model_rows(&self, cx: &mut App) {
        let keys: Vec<String> = if self.overlay.launch_menu() == Some(super::new_code::LaunchMenu::Model)
            || self.dock_menu_is(super::code_dock::Menu::Model)
        {
            self.launch_rows(cx)
                .iter()
                .map(|row| {
                    format!(
                        "code:{}:{}",
                        row.agent.as_str(),
                        row.model.as_deref().unwrap_or("<default>")
                    )
                })
                .chain(self.launch_panel(cx).calm.then(|| "all-models".to_string()))
                .chain(self.missing_panel_rows(cx).into_iter().map(|row| row.key()))
                .collect()
        } else {
            self.composer
                .edit(cx, |composer, _| composer.picker.visible_rows.clear());
            return;
        };
        if keys == self.composer.state(cx).picker.visible_rows {
            return;
        }
        let picked = self.composer.state(cx).picker.cursor_on_open.then(|| {
            let (agent, model) = self.picked_pair();
            let model = self.listed_pick(agent, model.as_deref());
            format!("code:{}:{}", agent.as_str(), model.as_deref().unwrap_or("<default>"))
        });
        self.composer.edit(cx, |composer, _| {
            let picker = &mut composer.picker;
            picker.cursor = super::picker_navigation::reconcile(picker.cursor, &picker.visible_rows, &keys);
            if let Some(picked) = picked.filter(|_| !keys.is_empty()) {
                picker.cursor = keys.iter().position(|key| key == &picked).unwrap_or(0);
                picker.cursor_on_open = false;
            }
            picker.visible_rows = keys;
        });
        self.reveal_model_cursor(cx);
    }
}

/// The models a picker lists beside its "Default" row: the agent's own, without its default entry and without the
/// model that entry runs, which the "Default" row already names ("Opus 5.5"). Claude Code reports Opus both
/// as its default and as itself; listing both shows "Opus 5.5" twice.
pub(super) fn listed_models(
    models: &[nexus_workbench::agent_models::Model],
) -> Vec<nexus_workbench::agent_models::Model> {
    // "anthropic/claude-opus-5-5" and "claude-opus-5-5-20261101" are the same model; "claude-opus-5-5[1m]" isn't.
    let raw = |id: &str| crate::code::model_label(id.rsplit('/').next().unwrap_or(id));
    let runs = models
        .iter()
        .find(|model| crate::code::is_default_entry(model))
        .and_then(|model| model.resolved_id.as_deref())
        .map(raw);
    models
        .iter()
        .filter(|model| !crate::code::is_default_entry(model))
        .filter(|model| {
            runs.as_ref().is_none_or(|runs| {
                ![Some(model.id.as_str()), model.resolved_id.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|id| raw(id) == *runs)
            })
        })
        .cloned()
        .collect()
}

/// A 16px fade into the menu's fill at the foot of a scrolling list, so a row the edge cuts reads as "more below"
/// rather than as clipped.
pub(super) fn bottom_fade(color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(16.))
        .bg(linear_gradient(
            180.,
            linear_color_stop(color.opacity(0.), 0.),
            linear_color_stop(color, 1.),
        ))
}

/// Every model in a harness takes the agent's mark.
pub(super) fn harness_mark(agent: SessionAgent) -> &'static str {
    agent_maker(agent)
}

/// The mark for a raw provider model, or None when its maker is unknown.
pub(super) fn provider_model_maker(model: Option<&str>, catalog_maker: Option<&str>) -> Option<String> {
    use crate::assets::has_mark;

    let model = match model {
        None | Some(AUTO | super::code_picker::AUTO) => return Some("nexus".into()),
        Some(model) => model,
    };
    let catalog_maker = catalog_maker.filter(|maker| !maker.trim().is_empty());
    catalog_maker
        .filter(|maker| has_mark(maker))
        .or_else(|| maker_of(model))
        .map(str::to_owned)
        .or_else(|| provider_of(model).filter(|maker| has_mark(maker)))
        .or_else(|| {
            let (route, _) = model.rsplit_once('/')?;
            let (_, maker) = route.rsplit_once('/')?;
            let maker = maker.to_ascii_lowercase();
            has_mark(&maker).then_some(maker)
        })
        .or_else(|| catalog_maker.map(str::to_owned))
}

/// Which maker's mark a model ID carries.
fn maker_of(model: &str) -> Option<&'static str> {
    let model = model.to_ascii_lowercase();
    if model.starts_with("xai/") {
        return Some("xai");
    }
    let model = model.rsplit('/').next().unwrap_or(&model);
    if model.starts_with("claude") || ["opus", "sonnet", "haiku"].iter().any(|name| model.starts_with(name)) {
        Some("anthropic")
    } else if model.starts_with("gpt") || model.contains("codex") || model.starts_with("o3") || model.starts_with("o4")
    {
        Some("openai")
    } else if model.starts_with("gemini") {
        Some("google")
    } else if model.starts_with("grok") {
        Some("xai")
    } else {
        None
    }
}

pub(super) use nexus_desktop_composer::marks::maker_mark;

#[cfg(test)]
#[path = "model_menu_tests.rs"]
mod tests;
