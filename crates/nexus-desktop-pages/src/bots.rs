//! A bot's page (canvas 01 "Sidebar and identity", 03 "A bot's chat", 04 "Overview"): its title row and its two tabs,
//! Chat and Overview. The sidebar's bot rows open it (`workspace/sidebar.rs`); Nexus itself keeps the Assistant's page.
//! It reads the window's [`Bots`] model and asks nothing of Gateway beyond what the model reads.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bot_sessions::{CardRole, RunCard};
use nexus_client::bots::{Bot, BotOwnerKind, BotRunStatus};
use nexus_desktop_models::bots::chat::live;
use nexus_desktop_models::bots::{Bots, BotsEvent, Load, WriteState};
use nexus_desktop_models::bots_rows::Status;
use nexus_desktop_ui::facet::{Look, facet};

use super::{palette, ui};
use crate::palette::Palette;

/// The title row's height, as the other pages' heads.
const HEAD: f32 = 44.;

/// The page's two tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Chat,
    Overview,
}

/// One bot's page.
pub struct BotPage {
    bots: Entity<Bots>,
    id: String,
    /// The organization's name, for a company bot's tag ("Acme bot").
    org_name: SharedString,
    tab: Tab,
    /// The message box, made on the first draw (an input needs the window).
    composer: Option<Entity<InputState>>,
    /// A message is on its way: the box empties once it lands.
    sent: bool,
    /// It landed: the next draw empties the box.
    clear: bool,
    _watch: Subscription,
    _composer: Option<Subscription>,
}

impl BotPage {
    pub fn new(bots: Entity<Bots>, id: String, org_name: SharedString, cx: &mut Context<Self>) -> Self {
        let watch = cx.subscribe(&bots, |this: &mut Self, bots, event: &BotsEvent, cx| match event {
            BotsEvent::Chat(id) if *id == this.id => {
                if this.sent && *bots.read(cx).sending(id) != WriteState::Sending {
                    this.sent = false;
                    this.landed(cx);
                }
                cx.notify();
            }
            BotsEvent::Runs(id) | BotsEvent::Updated(id) if *id == this.id => cx.notify(),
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
            sent: false,
            clear: false,
            _watch: watch,
            _composer: None,
        }
    }

    /// The message box's text.
    pub fn draft(&self, cx: &App) -> String {
        self.composer
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// Send what the box holds. A message that does not check out shows its line under the box.
    pub fn send(&mut self, cx: &mut Context<Self>) {
        let text = self.draft(cx);
        let id = self.id.clone();
        let sent = self.bots.update(cx, |bots, cx| bots.send(&id, &text, cx));
        self.sent = sent.is_ok() && *self.bots.read(cx).sending(&id) == WriteState::Sending;
        cx.notify();
    }

    /// The message landed or failed: a landed one leaves the box empty. Emptying needs the window, so it waits for
    /// the next draw.
    fn landed(&mut self, cx: &mut Context<Self>) {
        if *self.bots.read(cx).sending(&self.id) == WriteState::Idle {
            self.clear = true;
        }
        cx.notify();
    }

    fn composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = &self.composer {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Message the bot"));
        let events = cx.subscribe(&input, |this: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.send(cx),
            InputEvent::Change => {
                // A failed line goes once the person edits the message.
                let id = this.id.clone();
                this.bots.update(cx, |bots, cx| bots.clear_sending(&id, cx));
            }
            _ => {}
        });
        self.composer = Some(input.clone());
        self._composer = Some(events);
        input
    }

    /// The bot shown.
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            cx.notify();
        }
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
                    .child(tab("bot-tab-overview", "Overview", Tab::Overview, cx)),
            )
            .child(div().flex_1())
            .child(toggle)
    }

    /// The bot's mark, name and job: an empty chat, and the Overview until it has its own page.
    fn render_intro(&self, bot: &Bot, detail: Option<&'static str>, palette: Palette) -> Div {
        let look = Look::of(bot.avatar.as_deref(), &bot.id);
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
            .child(ui::empty(bot.name.clone(), bot.job.clone(), palette).py(px(8.)))
            .children(detail.map(|line| ui::note(line, palette)))
    }

    fn render_chat(&mut self, bot: &Bot, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = palette(cx);
        let bots = self.bots.read(cx);
        let chat = bots.chat(&self.id).clone();
        let sending = bots.sending(&self.id).clone();
        let input = self.composer(window, cx);
        if std::mem::take(&mut self.clear) {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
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
                )
                .into_any_element(),
            Load::Ready(chat) => v_flex()
                .id("bot-chat-cards")
                .size_full()
                .overflow_y_scroll()
                .px(px(24.))
                .py(px(16.))
                .gap(px(18.))
                // Oldest at the top, as a conversation reads.
                .children(chat.cards.iter().rev().map(|card| render_card(bot, card, palette)))
                .into_any_element(),
        };
        let ready = chat.ready().is_some();
        let busy = sending == WriteState::Sending;
        let send = if ready && !busy {
            ui::button("bot-chat-send", "Send", palette).on_click(cx.listener(|this, _, _, cx| this.send(cx)))
        } else {
            ui::disabled_button("bot-chat-send", "Send", palette)
        };
        v_flex()
            .flex_1()
            .min_h(px(0.))
            .child(div().flex_1().min_h(px(0.)).child(body))
            .child(
                v_flex()
                    .flex_none()
                    .px(px(24.))
                    .pb(px(16.))
                    .pt(px(8.))
                    .gap(px(6.))
                    .children(match &sending {
                        WriteState::Failed(line) => Some(ui::error_line(line.clone(), palette)),
                        _ => None,
                    })
                    .child(
                        h_flex()
                            .debug_selector(|| "bot-chat-box".into())
                            .gap(px(8.))
                            .child(ui::input_box(&input, palette))
                            .child(send),
                    ),
            )
    }
}

/// A run's state as its card says it.
fn run_word(status: BotRunStatus) -> &'static str {
    match status {
        BotRunStatus::Queued => "Queued",
        BotRunStatus::Running => "Working…",
        BotRunStatus::Done => "Done",
        BotRunStatus::Failed => "Failed",
        BotRunStatus::NeedsDecision => "Needs your decision",
        BotRunStatus::Cancelled => "Cancelled",
        BotRunStatus::Expired => "Expired",
        BotRunStatus::Unknown => "Unknown state",
    }
}

/// One run: the message that woke it, then the bot's answer line.
fn render_card(bot: &Bot, card: &RunCard, palette: Palette) -> Div {
    let run = &card.run;
    let workers = card
        .sessions
        .iter()
        .filter(|session| session.role == CardRole::Worker)
        .count();
    let mut facts: Vec<String> = vec![run_word(run.status).into()];
    if run.attempt > 1 {
        facts.push(format!("attempt {}", run.attempt));
    }
    match workers {
        0 => {}
        1 => facts.push("1 worker".into()),
        n => facts.push(format!("{n} workers")),
    }
    if run.trigger_id.is_some() && card.message.is_none() {
        facts.push("from a trigger".into());
    }
    let answer = run.outcome_line.clone().or_else(|| match run.status {
        BotRunStatus::Queued => Some("It starts soon.".into()),
        BotRunStatus::Running => Some("It is working on it.".into()),
        _ => None,
    });
    v_flex()
        .gap(px(10.))
        .children(card.message.clone().map(|text| {
            h_flex().justify_end().child(
                div()
                    .max_w(relative(0.75))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(12.))
                    .bg(palette.hover)
                    .text_size(px(13.5))
                    .text_color(palette.strong)
                    .child(text),
            )
        }))
        .child(
            h_flex()
                .items_start()
                .gap(px(10.))
                .child(div().pt(px(2.)).child(facet(
                    SharedString::from(format!("bot-card-mark-{}", run.id)),
                    Look::of(bot.avatar.as_deref(), &bot.id),
                    16.,
                    palette.foreground,
                    run.status == BotRunStatus::Running,
                )))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.))
                        .gap(px(4.))
                        .child(
                            h_flex()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(palette.faint)
                                        .child(facts.join(" · ")),
                                )
                                .when(run.read_only, |row| {
                                    row.child(ui::scope_tag(Lucide::Lock, "Read-only", palette))
                                }),
                        )
                        .children(answer.map(|line| {
                            div()
                                .text_size(px(13.5))
                                .text_color(if live(run.status) {
                                    palette.muted
                                } else {
                                    palette.foreground
                                })
                                .child(line)
                        })),
                ),
        )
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
            Tab::Overview => self
                .render_intro(&bot, Some("Its runs, triggers and limits come here next."), palette)
                .into_any_element(),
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
