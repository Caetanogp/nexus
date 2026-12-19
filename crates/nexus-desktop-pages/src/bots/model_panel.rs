//! The bot's model chip in the strip under its message box, and the session's model panel over it (boards C1 to C3).
//! The panel lists every agent's models, as New bot's does: a row of another agent moves the bot to that agent and
//! its model in one PATCH, and the chip's mark follows. Reasoning and Speed are the bot's. A pick saves at once
//! (`Bots::pick_model`); a refused one puts the chip back and says why in the box's note line. A run at work keeps its
//! model: the chat marks where the next runs change.

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::Bot;
use nexus_desktop_agents::agent_maker;
use nexus_desktop_code_view::dock_parts::fast_hint;
use nexus_desktop_composer::marks::{ModelChipLook, maker_mark, model_chip};
use nexus_desktop_models::bots::WriteState;
use nexus_desktop_models::bots::model_pick::ModelChange;
use nexus_desktop_new_session::form::LaunchRow;
use nexus_desktop_new_session::host::ModelPanelHost;
use nexus_desktop_new_session::menus::model_panel_width;
use nexus_desktop_new_session::model_detail::{DetailLook, DetailPick, render_model_detail};
use nexus_desktop_new_session::model_panel::{PanelParts, enter_hint, panel_keys, render_model_panel};
use nexus_desktop_new_session::model_row::{ModelRowLook, render_model_row};
use nexus_desktop_new_session::panel_state::{self, PanelEffect, PanelEvent, PanelView, Place};
use nexus_desktop_ui::menu::{MenuTrigger as _, menu_layer};
use nexus_desktop_ui::tooltip::Tip as _;
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::SessionAgent;

use super::BotPage;
use super::model_words::{self, bot_agent};
use crate::palette::Palette;

/// The panel's state: open, its search and the highlighted row.
#[derive(Default)]
pub(super) struct ModelPanel {
    pub(super) open: bool,
    pub(super) cursor: usize,
    search: Option<Entity<InputState>>,
    _search: Option<Subscription>,
}

/// The bot's agent and its catalog, as the window lists them. None for an agent this build does not run.
struct Shown {
    agent: SessionAgent,
    catalog: Vec<Model>,
}

impl BotPage {
    fn shown(&self, bot: &Bot, cx: &App) -> Option<Shown> {
        let agent = bot_agent(&bot.agent)?;
        let catalog = self.catalog(agent, cx);
        Some(Shown { agent, catalog })
    }

    /// The chat's lines after run `run` where the next runs change model, oldest first (design board C3).
    pub(super) fn model_marks_after(&self, run: &str, cx: &App) -> Vec<String> {
        let bots = self.bots.read(cx);
        let Some(shown) = bots.bot(&self.id).and_then(|bot| self.shown(bot, cx)) else {
            return Vec::new();
        };
        bots.model_marks(&self.id)
            .iter()
            .filter(|mark| mark.after == run)
            .map(|mark| model_words::mark_words(shown.agent, &shown.catalog, mark))
            .collect()
    }

    /// `agent`'s models, as the session panel lists them.
    fn catalog(&self, agent: SessionAgent, cx: &App) -> Vec<Model> {
        self.composer_links
            .as_ref()
            .map(|links| (links.catalog)(agent, cx))
            .unwrap_or_default()
    }

    /// Every agent's models whose name or id holds the search, as New bot lists them: a row of another agent moves
    /// the bot to that agent.
    fn panel_rows(&self, cx: &App) -> Vec<(LaunchRow, String)> {
        let query = self
            .models
            .search
            .as_ref()
            .map(|search| search.read(cx).value().to_string())
            .unwrap_or_default();
        model_words::bot_agents()
            .flat_map(|agent| model_words::rows(agent, &self.catalog(agent, cx), &query))
            .collect()
    }

    /// The change a pick of `row` makes: its model, and its agent where that is not the bot's.
    fn model_change(bot: &Bot, row: &LaunchRow) -> ModelChange {
        let agent = (bot_agent(&bot.agent) != Some(row.agent))
            .then(|| model_words::agent_key(row.agent).map(String::from))
            .flatten();
        ModelChange::Model {
            agent,
            model: row.model.clone(),
        }
    }

    fn toggle_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.models.open {
            self.dismiss_model_panel(window, cx);
            return;
        }
        self.models.open = true;
        let search = self
            .models
            .search
            .get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx).placeholder("Search models")));
        let search = search.clone();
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
    /// shows, Enter uses it and closes, Escape goes back to the bot's model, then closes.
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

    /// The chip, with the panel over it while open.
    pub(super) fn render_model_chip(
        &mut self,
        bot: &Bot,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shown = self.shown(bot, cx)?;
        let model = bot.model.as_deref();
        let levels = model_words::efforts(shown.agent, &shown.catalog, model);
        let has_fast =
            nexus_desktop_models::effort::has_fast(shown.agent, model_words::bot_via(bot), &shown.catalog, model);
        let effort = model_words::session_effort(bot.effort);
        let effort_words = model_words::effort_words(&levels, effort, bot.fast.filter(|_| has_fast));
        let name: SharedString = model_words::model_name(shown.agent, &shown.catalog, model).into();
        let waiting = *self.bots.read(cx).picking(&self.id) == WriteState::Sending;
        let open = self.models.open;
        let tip: SharedString = match &effort_words {
            Some(words) => format!("{name} · Effort {words}").into(),
            None => name.clone(),
        };
        let chip = model_chip(
            "bot-model-chip",
            ModelChipLook {
                maker: agent_maker(shown.agent),
                model: name,
                effort: effort_words.map(SharedString::from),
                shield: None,
                waiting,
                open,
            },
            palette,
        )
        .debug_selector(|| "bot-model-chip".into())
        // The model and effort are words on the chip: only the dim of a pick still saving gets a tooltip, as the
        // session's chip.
        .when(waiting && !open, |chip| chip.tip_status(tip))
        .menu_trigger(
            open,
            cx,
            |this: &Self| this.models.open,
            |this, window, cx| this.toggle_models(window, cx),
        );
        let panel = crate::motion::presence("bot-model-panel", open, cx).map(|phase| {
            let panel = self.render_panel(bot, palette, window, cx);
            menu_layer(phase.menu("bot-model-panel-pop", 4., panel), Anchor::BottomLeft)
        });
        Some(
            div()
                .relative()
                .min_w_0()
                .flex_shrink(1.)
                .child(chip)
                .children(panel)
                .into_any_element(),
        )
    }

    fn render_panel(&mut self, bot: &Bot, palette: Palette, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.panel_rows(cx);
        self.models.cursor = self.models.cursor.min(rows.len().saturating_sub(1));
        let items: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(ix, (row, name))| {
                let look = ModelRowLook {
                    name: name.clone(),
                    // As the session's panel: the agent beside each of its models.
                    runs_by: Some(nexus_workbench::driver::label(row.agent).to_string()),
                    mark: Some(maker_mark(agent_maker(row.agent), 13., palette)),
                    favorite: false,
                    picked: is_picked(bot, row),
                };
                div()
                    .w_full()
                    .pb(px(1.))
                    .child(render_model_row(self, ix, look, palette, cx))
                    .into_any_element()
            })
            .collect();
        let list = div()
            .id("bot-model-list")
            .size_full()
            .overflow_y_scroll()
            .children(items);
        let detail = rows
            .get(self.models.cursor)
            .map(|(row, name)| self.render_detail(bot, row.clone(), name.clone(), palette, cx));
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

    /// The right pane: the model, its Reasoning and, on a model with one, its Speed. A bot has no permission modes
    /// here: those are the bot's own setting.
    fn render_detail(&self, bot: &Bot, row: LaunchRow, name: String, palette: Palette, cx: &mut Context<Self>) -> Div {
        let catalog = self.catalog(row.agent, cx);
        let model = row.model.as_deref();
        let picked = is_picked(bot, &row);
        let has_fast = nexus_desktop_models::effort::has_fast(row.agent, model_words::bot_via(bot), &catalog, model);
        let using = (!picked)
            .then(|| self.shown(bot, cx))
            .flatten()
            .map(|shown| model_words::model_name(shown.agent, &shown.catalog, bot.model.as_deref()));
        let look = DetailLook {
            mark: maker_mark(agent_maker(row.agent), 16., palette),
            name,
            pin: None,
            configured: None,
            providers: Vec::new(),
            plan: None,
            who_pays: None,
            efforts: model_words::efforts(row.agent, &catalog, model),
            // Another row's level starts at Default: a pick there moves the bot to that model.
            effort: picked.then(|| model_words::session_effort(bot.effort)).flatten(),
            speed: has_fast.then(|| {
                let fast = picked && bot.fast.unwrap_or(false);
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
            "This bot's model. A run at work keeps its model; the next run uses the new one.",
            palette,
        )
    }

    fn pick(&mut self, change: ModelChange, cx: &mut Context<Self>) {
        let id = self.id.clone();
        self.bots.update(cx, |bots, cx| bots.pick_model(&id, change, cx));
    }
}

/// The detail pane with a quiet line at its foot that says what a pick changes (boards C2 and N2).
pub(crate) fn with_note(pane: Div, note: &'static str, palette: Palette) -> Div {
    pane.min_h_full().child(
        div()
            .mt_auto()
            .text_size(px(12.))
            .text_color(palette.muted)
            .debug_selector(|| "model-detail-note".into())
            .child(note),
    )
}

impl ModelPanelHost for BotPage {
    fn dismiss_model_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.models.open {
            return;
        }
        self.models.open = false;
        if let Some(composer) = &self.composer {
            composer.input.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn picker_cursor(&self, _: &App) -> usize {
        self.models.cursor
    }

    /// The panel's state machine (`panel_state.rs`): using a row moves the bot there (`pick`).
    fn panel_event(&mut self, event: PanelEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.panel_rows(cx);
        let bot = self.bots.read(cx).bot(&self.id).cloned();
        let in_use = bot
            .as_ref()
            .and_then(|bot| rows.iter().position(|(row, _)| is_picked(bot, row)));
        let (cursor, effect) = step_rows(self.models.cursor, event, rows.len(), in_use);
        self.models.cursor = cursor;
        let used = match effect {
            Some(PanelEffect::Use(ix) | PanelEffect::UseAndClose(ix)) => rows.get(ix),
            _ => None,
        };
        if let (Some(bot), Some((row, _))) = (bot, used) {
            self.pick(BotPage::model_change(&bot, row), cx);
        }
        if matches!(effect, Some(PanelEffect::UseAndClose(_) | PanelEffect::Close)) {
            self.dismiss_model_panel(window, cx);
        }
        cx.notify();
    }

    /// Reasoning and Speed belong to a model: on a row that is not the bot's, the pick moves the bot there too, in
    /// the same PATCH, so one answer keeps or undoes both.
    fn pick_detail(&mut self, row: LaunchRow, pick: DetailPick, cx: &mut Context<Self>) {
        let bot = self.bots.read(cx).bot(&self.id).cloned();
        let change = match pick {
            DetailPick::Effort { effort, .. } => ModelChange::Effort(effort.and_then(model_words::bot_effort)),
            DetailPick::Fast(on) => ModelChange::Fast(on),
            _ => return,
        };
        let change = match bot.filter(|bot| !is_picked(bot, &row)) {
            Some(bot) => ModelChange::Both(Box::new(BotPage::model_change(&bot, &row)), Box::new(change)),
            None => change,
        };
        self.pick(change, cx);
        cx.notify();
    }
}

/// One step of the panel's state machine (`panel_state.rs`) on a bot panel's list: `count` model rows, the one at
/// `in_use` being what the bot or the new bot runs. Shared with New bot's panel.
pub(crate) fn step_rows(
    cursor: usize,
    event: PanelEvent,
    count: usize,
    in_use: Option<usize>,
) -> (usize, Option<PanelEffect>) {
    let places = vec![Place::Model; count];
    panel_state::step(
        cursor,
        event,
        PanelView {
            places: &places,
            in_use,
        },
    )
}

/// Whether `row` is what `bot` runs: its agent and its model.
fn is_picked(bot: &Bot, row: &LaunchRow) -> bool {
    bot_agent(&bot.agent) == Some(row.agent) && model_words::picked(row, bot.model.as_deref())
}
