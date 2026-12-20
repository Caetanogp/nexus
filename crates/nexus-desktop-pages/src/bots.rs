//! A bot's page (canvas 01 "Sidebar and identity", 03 "A bot's chat", 04 "Overview", and the "Bot History tab"
//! design): its title row and its three tabs, Chat, Overview and History. The sidebar's bot rows open it (`workspace/sidebar.rs`); Nexus itself keeps the Assistant's page.
//! It reads the window's [`Bots`] model and asks nothing of Gateway beyond what the model reads.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotOwnerKind};
use nexus_desktop_core::chat_width::GUTTERS;
use nexus_desktop_models::bots::{Bots, BotsEvent, Load, WriteState};
use nexus_desktop_models::bots_rows::Status;
use nexus_desktop_ui::facet::{Look, facet};
use nexus_desktop_ui::floating_dock::{DockHeight, floating_dock};
use nexus_desktop_ui::frost::top_fade;
use nexus_desktop_ui::glass::jump_circle;

#[path = "bots_history.rs"]
mod history;
#[path = "bots_memory_grants.rs"]
mod memory_grants;
#[path = "bots_overview.rs"]
mod overview;
pub use memory_grants::OpenProject;

use super::{palette, ui};
use crate::palette::Palette;

mod closed_line;
mod composer;
#[cfg(test)]
mod fixture;
pub(crate) mod model_panel;
pub(crate) mod model_words;
pub(crate) mod pay_strip;
mod plan_claim;
mod queue;
mod run_blocks;
mod stash;
mod strip;
mod transcript;
pub(crate) mod who_pays;
use composer::BotComposer;
pub use composer::{BotMic, Catalog, ComposerLinks};
pub use pay_strip::{OpenPage, PayLinks};
pub use stash::{StashLinks, StashedText};
use transcript::BotChat;
pub use who_pays::{BotLogin, BudgetWords, OnCloud, PayFacts, PlanWords};

/// The title row's height, as the other pages' heads.
const HEAD: f32 = 44.;

/// The page's three tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Chat,
    Overview,
    History,
}

/// One bot's page.
pub struct BotPage {
    bots: Entity<Bots>,
    id: String,
    /// The organization's name, for a company bot's tag ("Acme bot").
    org_name: SharedString,
    tab: Tab,
    /// The message box, made on the first draw.
    composer: Option<BotComposer>,
    /// The box's height at the last frame: the chat leaves that much room under its end.
    dock_height: DockHeight,
    /// The chat's runs, drawn with the session's transcript.
    transcript: BotChat,
    /// The waiting message under the pointer, which shows whole.
    queue_hovered: Option<String>,
    plan_asks: plan_claim::Asks,
    /// The usage gauge in the strip and who pays (`pay_strip.rs`).
    pay: pay_strip::PayState,
    /// The model chip's panel (`model_panel.rs`).
    models: model_panel::ModelPanel,
    /// The stash's menu is open (`stash.rs`).
    stash_open: bool,
    /// The window's dictation, for the message box (`composer.rs`).
    composer_links: Option<composer::ComposerLinks>,
    /// Overview's When it runs, made on its first draw (`bots_overview.rs`).
    schedules: Option<Entity<overview::BotSchedules>>,
    /// History's runs (`bots_history.rs`), while that tab shows: its going stops page 1's reads.
    history: Option<Entity<history::BotHistory>>,
    /// The organization's projects, as the window read them: a GitHub trigger lists the repositories of those the bot
    /// works in.
    projects: Vec<crate::bot_new::ProjectChoice>,
    /// Overview's Project memory shows: `NEXUS_UI_PROJECT_MEMORY`, read when the page opens (`bots_memory_grants.rs`).
    memory_grants_on: bool,
    /// Opens a project's page from a Project memory row; None until the window gives it.
    open_project: Option<OpenProject>,
    _watch: Subscription,
}

impl BotPage {
    pub fn new(bots: Entity<Bots>, id: String, org_name: SharedString, cx: &mut Context<Self>) -> Self {
        let watch = cx.subscribe(&bots, |this: &mut Self, _, event: &BotsEvent, cx| match event {
            BotsEvent::Chat(id) if *id == this.id => {
                this.follow_send(cx);
                // What each run did: the newest runs and the live ones, read while the page shows.
                let id = id.clone();
                this.bots.update(cx, |bots, cx| bots.follow_runs(&id, cx));
                this.ask_for_plan_runs(cx);
                cx.notify();
            }
            BotsEvent::TakenBack { id, text } if *id == this.id => {
                if let Some(text) = text {
                    this.edit_again(text.clone());
                }
                cx.notify();
            }
            BotsEvent::Runs(id) | BotsEvent::Updated(id) | BotsEvent::MemoryGrants(id) if *id == this.id => cx.notify(),
            BotsEvent::Listed | BotsEvent::Reset => cx.notify(),
            _ => {}
        });
        bots.update(cx, |bots, cx| {
            bots.load_runs(&id, cx);
            bots.open_chat(&id, cx);
        });
        Self {
            bots,
            id,
            org_name,
            tab: Tab::default(),
            composer: None,
            dock_height: DockHeight::default(),
            transcript: BotChat::default(),
            queue_hovered: None,
            plan_asks: plan_claim::Asks::default(),
            pay: pay_strip::PayState::default(),
            models: model_panel::ModelPanel::default(),
            stash_open: false,
            composer_links: None,
            schedules: None,
            history: None,
            projects: Vec::new(),
            memory_grants_on: crate::services::config::project_memory_enabled(),
            open_project: None,
            _watch: watch,
        }
    }

    /// The bot shown.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The organization's projects (the window's, as New bot gets them), for the Overview's GitHub triggers and the
    /// names of its Project memory rows. The window gives them on each change of its list; the same list changes
    /// nothing.
    pub fn set_projects(&mut self, projects: Vec<crate::bot_new::ProjectChoice>, cx: &mut Context<Self>) {
        if self.projects == projects {
            return;
        }
        if let Some(schedules) = &self.schedules {
            let projects = projects.clone();
            schedules.update(cx, |schedules, cx| schedules.set_projects(projects, cx));
        }
        self.projects = projects;
        cx.notify();
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        if tab == Tab::Overview {
            self.load_memory_grants(cx);
        }
        self.history = (tab == Tab::History).then(|| {
            let (bots, id) = (self.bots.clone(), self.id.clone());
            let open = self.pay.links.as_ref().map(|links| links.open_session.clone());
            cx.new(|cx| history::BotHistory::new(bots, id, open, cx))
        });
        cx.notify();
    }

    fn render_head(
        &self,
        bot: &Bot,
        status: Status,
        toggling: &WriteState,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let paused = matches!(status, Status::Paused(_));
        let look = Look::of(bot.avatar.as_deref(), &bot.id);
        let tab = |id: &'static str, label: &'static str, which: Tab, cx: &mut Context<Self>| {
            ui::tab(id, label, self.tab == which, palette)
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(which, cx)))
        };
        let busy = *toggling == WriteState::Sending;
        let toggle = if paused {
            ui::button("bot-resume", "Resume", palette)
        } else {
            ui::button("bot-pause", "Pause", palette)
        }
        .when(busy, |button| button.opacity(0.5))
        .when(!busy, |button| {
            button.on_click(cx.listener(move |this, _, _, cx| {
                let id = this.id.clone();
                this.bots.update(cx, |bots, cx| bots.set_paused(&id, !paused, cx));
            }))
        });
        h_flex()
            .h(px(HEAD))
            .flex_none()
            .px(px(16.))
            .gap(px(8.))
            .child(facet(
                SharedString::from(format!("bot-head-mark-{}", bot.id)),
                look,
                20.,
                palette.foreground,
                status == Status::Running,
            ))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.strong)
                    .child(bot.name.clone()),
            )
            .when(bot.owner_kind == BotOwnerKind::Company, |row| {
                row.child(ui::scope_tag(
                    Lucide::Building2,
                    format!("{} bot", self.org_name),
                    palette,
                ))
            })
            .when(paused, |row| row.child(ui::scope_tag(Lucide::Pause, "Paused", palette)))
            .child(
                ui::tabs(palette)
                    .ml(px(10.))
                    .child(tab("bot-tab-chat", "Chat", Tab::Chat, cx))
                    .child(tab("bot-tab-overview", "Overview", Tab::Overview, cx))
                    .child(tab("bot-tab-history", "History", Tab::History, cx)),
            )
            .child(div().flex_1())
            .child(toggle)
    }

    /// The bot's mark, name and job: an empty chat, and the Overview until it has its own page.
    fn render_intro(&self, bot: &Bot, detail: Option<&'static str>, palette: Palette, selectable_job: bool) -> Div {
        let look = Look::of(bot.avatar.as_deref(), &bot.id);
        let summary = if selectable_job {
            v_flex()
                .items_center()
                .py(px(8.))
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.strong)
                        .child(bot.name.clone()),
                )
                .child(
                    div()
                        .max_w(px(420.))
                        .text_center()
                        .text_size(px(13.))
                        .text_color(palette.faint)
                        .child(ui::selectable_note("bot-overview-job", bot.job.clone(), palette)),
                )
        } else {
            ui::empty(bot.name.clone(), bot.job.clone(), palette).py(px(8.))
        };
        v_flex()
            .items_center()
            .pt(px(72.))
            .gap(px(8.))
            .child(facet(
                SharedString::from(format!("bot-body-mark-{}", bot.id)),
                look,
                64.,
                palette.foreground,
                false,
            ))
            .child(summary)
            .children(detail.map(|line| ui::note(line, palette)))
    }

    fn render_chat(&mut self, bot: &Bot, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = palette(cx);
        self.sync_composer(bot, window, cx);
        // The session page's column and composer widths (Settings › Appearance).
        let widths = crate::chat_width::of(window.window_handle().window_id());
        let column = |width: f32| {
            v_flex()
                .w_full()
                .max_w(px(width + GUTTERS))
                .mx_auto()
                .px(px(GUTTERS / 2.))
        };
        let chat = self.bots.read(cx).chat(&self.id).clone();
        let body = match &chat {
            Load::Idle | Load::Loading => ui::empty("Chat", "Opening the chat…", palette).into_any_element(),
            Load::Failed(line) => v_flex()
                .items_center()
                .gap(px(10.))
                .child(ui::empty("The chat did not open", line.clone(), palette))
                .child(
                    ui::button("bot-chat-retry", "Try again", palette).on_click(cx.listener(|this, _, _, cx| {
                        let id = this.id.clone();
                        this.bots.update(cx, |bots, cx| bots.open_chat(&id, cx));
                    })),
                )
                .into_any_element(),
            Load::Ready(chat) if chat.cards.is_empty() => self
                .render_intro(
                    bot,
                    Some("Message it, or wait for a trigger. Each message starts a run."),
                    palette,
                    false,
                )
                .into_any_element(),
            // The session's transcript: oldest run at the top, as a conversation reads.
            Load::Ready(_) => {
                self.sync_transcript(palette, cx);
                let jump = h_flex()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(self.dock_height.room() + px(12.))
                    .justify_center()
                    .child(
                        jump_circle("bot-jump-latest", palette).on_click(cx.listener(|this, _, _, cx| {
                            this.transcript.list().to_end();
                            cx.notify();
                        })),
                    );
                div()
                    .id("bot-chat-log")
                    .relative()
                    .size_full()
                    .child(
                        list(
                            self.transcript.list().list.clone(),
                            cx.processor(|this: &mut Self, ix: usize, window, cx| this.transcript_row(ix, window, cx)),
                        )
                        .size_full(),
                    )
                    .child(top_fade(palette))
                    .when(!self.transcript.list().at_end(), |log| log.child(jump))
                    .into_any_element()
            }
        };
        let dock = column(widths.composer)
            .debug_selector(|| "bot-chat-dock".into())
            .pt(px(8.))
            .pb(px(28.))
            .child(self.render_queue(palette, cx))
            .child(self.render_composer(palette, window, cx))
            .child(self.render_strip(bot, palette, window, cx));
        let dock = floating_dock(dock, self.dock_height.clone(), palette, cx, |_, cx| cx.notify());
        v_flex()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .child(div().flex_1().min_h(px(0.)).child(body))
            .child(dock)
    }
}

impl Render for BotPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let bots = self.bots.read(cx);
        let Some(bot) = bots.bot(&self.id).cloned() else {
            // The list is not read yet, or the bot went (deleted, or another organization).
            let line = match bots.list().ready() {
                Some(_) => "This bot is gone. It was deleted, or it belongs to another organization.",
                None => "Loading the bot…",
            };
            return v_flex()
                .size_full()
                .child(ui::empty("Bot", line, palette))
                .into_any_element();
        };
        let status = bots.status(&self.id).unwrap_or(Status::Idle);
        let toggling = bots.toggling(&self.id).clone();
        let saving = bots.saving(&self.id).clone();
        let problems = [&toggling, &saving].into_iter().filter_map(|state| match state {
            WriteState::Failed(line) => Some(ui::error_line(line.clone(), palette).px(px(24.))),
            _ => None,
        });
        let problems: Vec<_> = problems.collect();
        let body = match self.tab {
            Tab::Chat => self.render_chat(&bot, window, cx).into_any_element(),
            Tab::Overview => self.render_overview(&bot, window, cx),
            Tab::History => match &self.history {
                Some(history) => history.clone().into_any_element(),
                None => div().into_any_element(),
            },
        };
        v_flex()
            .id("bot-page")
            .debug_selector(|| "bot-page".into())
            .size_full()
            .child(self.render_head(&bot, status, &toggling, palette, cx))
            .children(problems)
            .child(body)
            .into_any_element()
    }
}
