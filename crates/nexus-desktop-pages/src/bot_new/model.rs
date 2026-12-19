//! The New bot dialog's model chip, in its footer beside Cancel and Create bot, and the session's model panel over it
//! (boards N1 and N2). The panel lists every agent's models, the agent beside each: a pick sets the bot's coding agent
//! and its model. Reasoning and Speed are the new bot's. Nothing is sent until Create bot.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::BotEffort;
use nexus_desktop_agents::agent_maker;
use nexus_desktop_code_view::dock_parts::fast_hint;
use nexus_desktop_composer::marks::{ModelChipLook, maker_mark, model_chip};
use nexus_desktop_new_session::form::LaunchRow;
use nexus_desktop_new_session::host::ModelPanelHost;
use nexus_desktop_new_session::menus::model_panel_width;
use nexus_desktop_new_session::model_detail::{DetailLook, DetailPick, render_model_detail};
use nexus_desktop_new_session::model_panel::{PanelParts, enter_hint, panel_keys, render_model_panel};
use nexus_desktop_new_session::model_row::{ModelRowLook, render_model_row};
use nexus_desktop_new_session::panel_state::{PanelEffect, PanelEvent};
use nexus_desktop_ui::menu::MenuTrigger as _;
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{Effort, SessionAgent, Via};

use super::{AGENTS, DIALOG_PRIORITY, NewBotForm};
use crate::bots::model_panel::{step_rows, with_note};
use crate::bots::model_words::{self, bot_agent};
use crate::palette::Palette;

/// The panel's state: open, its search and the highlighted row.
#[derive(Default)]
pub(super) struct ModelMenu {
    pub(super) open: bool,
    cursor: usize,
    search: Option<Entity<InputState>>,
    _search: Option<Subscription>,
}

/// What the new bot will run: its agent, model, level and speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Picked {
    pub agent: SessionAgent,
    pub effort: Option<Effort>,
    pub fast: bool,
}

/// The agent's key as Gateway names it, for `agent`. None for an agent a bot cannot run.
pub(super) fn agent_key(agent: SessionAgent) -> Option<&'static str> {
    AGENTS
        .iter()
        .map(|(key, _)| *key)
        .find(|key| bot_agent(key) == Some(agent))
}

fn agent_label(agent: SessionAgent) -> Option<&'static str> {
    AGENTS
        .iter()
        .find(|(key, _)| bot_agent(key) == Some(agent))
        .map(|(_, label)| *label)
}

impl NewBotForm {
    fn catalog(&self, agent: SessionAgent, cx: &App) -> Vec<Model> {
        (self.setup.catalog)(agent, cx)
    }

    /// Who pays the new bot's runs, as the fast rules read it: the person's plan, or the company's budget.
    fn via(&self) -> Via {
        if self.company { Via::Nexus } else { Via::Subscription }
    }

    fn is_picked(&self, row: &LaunchRow) -> bool {
        row.agent == self.picked.agent && model_words::picked(row, self.model.as_deref())
    }

    /// Every agent's models whose name or id holds the search, the agents in the form's order.
    fn panel_rows(&self, cx: &App) -> Vec<(LaunchRow, String)> {
        let query = self
            .models
            .search
            .as_ref()
            .map(|search| search.read(cx).value().to_string())
            .unwrap_or_default();
        AGENTS
            .iter()
            .filter_map(|(key, _)| bot_agent(key))
            .flat_map(|agent| model_words::rows(agent, &self.catalog(agent, cx), &query))
            .collect()
    }

    fn toggle_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.models.open {
            self.dismiss_model_panel(window, cx);
            return;
        }
        self.open = None;
        self.models.open = true;
        let search = self
            .models
            .search
            .get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder("Search models")))
            .clone();
        search.update(cx, |search, cx| search.set_value("", window, cx));
        search.focus_handle(cx).focus(window, cx);
        self.models._search =
            Some(
                cx.subscribe_in(&search, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.panel_event(PanelEvent::Searched, window, cx);
                    }
                }),
            );
        self.panel_event(PanelEvent::Opened, window, cx);
    }

    /// A key in the open panel, through the panel's state machine (`panel_state.rs`): Up and Down move what the pane
    /// shows, Enter uses it and closes, Escape goes back to the new bot's model, then closes.
    fn panel_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let event = match key {
            "up" | "down" => PanelEvent::Step { down: key == "down" },
            "enter" => PanelEvent::Enter,
            "escape" => PanelEvent::Escape,
            _ => return false,
        };
        self.panel_event(event, window, cx);
        true
    }

    /// The footer's chip, with the panel over it while open.
    pub(super) fn render_model_chip(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let agent = self.picked.agent;
        let catalog = self.catalog(agent, cx);
        let model = self.model.as_deref();
        let levels = model_words::efforts(agent, &catalog, model);
        let has_fast = nexus_desktop_models::effort::has_fast(agent, self.via(), &catalog, model);
        let effort_words = model_words::effort_words(&levels, self.picked.effort, Some(self.picked.fast && has_fast));
        let name: SharedString = model_words::model_name(agent, &catalog, model).into();
        let open = self.models.open;
        // The model and effort are words on the chip, so it has no tooltip, as the session's.
        let chip = model_chip(
            "new-bot-model-chip",
            ModelChipLook {
                maker: agent_maker(agent),
                model: name,
                effort: effort_words.map(SharedString::from),
                shield: None,
                waiting: false,
                open,
            },
            palette,
        )
        .debug_selector(|| "new-bot-model-chip".into())
        .menu_trigger(
            open,
            cx,
            |this: &Self| this.models.open,
            |this, window, cx| this.toggle_models(window, cx),
        );
        let panel = crate::motion::presence("new-bot-model-panel", open, cx).map(|phase| {
            let panel = self.render_panel(palette, window, cx);
            over_dialog(phase.menu("new-bot-model-panel-pop", 4., panel))
        });
        div().relative().min_w_0().child(chip).children(panel)
    }

    fn render_panel(&mut self, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.panel_rows(cx);
        self.models.cursor = self.models.cursor.min(rows.len().saturating_sub(1));
        let items: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(ix, (row, name))| {
                let look = ModelRowLook {
                    name: name.clone(),
                    runs_by: agent_label(row.agent).map(String::from),
                    mark: Some(maker_mark(agent_maker(row.agent), 13., palette)),
                    favorite: false,
                    picked: self.is_picked(row),
                };
                div()
                    .w_full()
                    .pb(px(1.))
                    .child(render_model_row(self, ix, look, palette, cx))
                    .into_any_element()
            })
            .collect();
        let list = div()
            .id("new-bot-model-list")
            .size_full()
            .overflow_y_scroll()
            .children(items);
        let detail = rows
            .get(self.models.cursor)
            .map(|(row, name)| self.render_detail(row.clone(), name.clone(), palette, cx));
        let search = self
            .models
            .search
            .as_ref()
            .map(|search| Input::new(search).appearance(false).into_any_element())
            .unwrap_or_else(|| div().into_any_element());
        let parts = PanelParts {
            width: model_panel_width(f32::from(window.viewport_size().width)),
            frosted: false,
            search,
            list: list.into_any_element(),
            keys: panel_keys(enter_hint(None, false), false, palette),
            detail: detail.map(IntoElement::into_any_element),
        };
        div()
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if this.panel_key(&event.keystroke.key, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(render_model_panel(parts, palette, cx))
            .into_any_element()
    }

    /// The right pane: the model, its Reasoning and, on a model with one, its Speed. No permission modes: a bot's
    /// trust is set in its Overview.
    fn render_detail(&self, row: LaunchRow, name: String, palette: Palette, cx: &mut Context<Self>) -> Div {
        let catalog = self.catalog(row.agent, cx);
        let model = row.model.as_deref();
        let picked = self.is_picked(&row);
        let has_fast = nexus_desktop_models::effort::has_fast(row.agent, self.via(), &catalog, model);
        let using = (!picked).then(|| {
            let agent = self.picked.agent;
            model_words::model_name(agent, &self.catalog(agent, cx), self.model.as_deref())
        });
        let look = DetailLook {
            mark: maker_mark(agent_maker(row.agent), 16., palette),
            name,
            pin: None,
            configured: None,
            providers: Vec::new(),
            plan: None,
            who_pays: None,
            efforts: model_words::efforts(row.agent, &catalog, model),
            effort: picked.then_some(self.picked.effort).flatten(),
            speed: has_fast.then(|| {
                let fast = picked && self.picked.fast;
                (fast, fast_hint(row.agent, None))
            }),
            modes: Vec::new(),
            mode_words: ("", ""),
            in_session: true,
            in_use: picked,
            using,
        };
        with_note(
            render_model_detail(row, look, palette, cx),
            "Picks the coding agent too. You can change the model later from the bot's chat.",
            palette,
        )
    }

    /// Move the new bot to `row`: its agent and model, at the agent's default level and speed.
    fn take_row(&mut self, row: LaunchRow) {
        if self.is_picked(&row) {
            return;
        }
        self.picked = Picked {
            agent: row.agent,
            effort: None,
            fast: false,
        };
        self.model = row.model;
    }

    /// The level and speed the form sends, where the picked model takes them.
    pub(super) fn picked_effort(&self, cx: &App) -> (Option<BotEffort>, Option<bool>) {
        let catalog = self.catalog(self.picked.agent, cx);
        let model = self.model.as_deref();
        let has_fast = nexus_desktop_models::effort::has_fast(self.picked.agent, self.via(), &catalog, model);
        (
            self.picked.effort.and_then(model_words::bot_effort),
            (has_fast && self.picked.fast).then_some(true),
        )
    }
}

/// The panel over the dialog, its bottom 8px over the chip's top. It draws on the dialog's layer
/// ([`DIALOG_PRIORITY`]): on the usual menu layer it would sit under the dialog and take no clicks.
fn over_dialog(panel: AnyElement) -> impl IntoElement {
    div().absolute().top_0().left_0().child(
        deferred(
            anchored()
                .anchor(Anchor::BottomLeft)
                .offset(point(px(0.), px(-8.)))
                .snap_to_window_with_margin(px(12.))
                .child(panel),
        )
        .with_priority(DIALOG_PRIORITY),
    )
}

impl ModelPanelHost for NewBotForm {
    fn dismiss_model_panel(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.models.open {
            self.models.open = false;
            cx.notify();
        }
    }

    fn picker_cursor(&self, _: &App) -> usize {
        self.models.cursor
    }

    /// The panel's state machine (`panel_state.rs`): using a row moves the new bot there (`take_row`).
    fn panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.panel_rows(cx);
        let in_use = rows.iter().position(|(row, _)| self.is_picked(row));
        let (cursor, effect) = step_rows(self.models.cursor, event, rows.len(), in_use);
        self.models.cursor = cursor;
        let used = match effect {
            Some(PanelEffect::Use(ix) | PanelEffect::UseAndClose(ix)) => rows.get(ix),
            _ => None,
        };
        if let Some((row, _)) = used {
            self.take_row(row.clone());
        }
        if matches!(effect, Some(PanelEffect::UseAndClose(_) | PanelEffect::Close)) {
            self.dismiss_model_panel(window, cx);
        }
        cx.notify();
    }

    /// Reasoning and Speed belong to a model: on another row, the pick moves the new bot there first.
    fn pick_detail(&mut self, row: LaunchRow, pick: DetailPick, cx: &mut Context<Self>) {
        self.take_row(row);
        match pick {
            DetailPick::Effort { effort, .. } => self.picked.effort = effort,
            DetailPick::Fast(on) => self.picked.fast = on,
            _ => return,
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
