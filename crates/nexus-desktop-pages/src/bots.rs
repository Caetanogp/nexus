//! A bot's page (canvas 01 "Sidebar and identity", 03 "A bot's chat", 04 "Overview"): its title row and its two tabs,
//! Chat and Overview. The sidebar's bot rows open it (`workspace/sidebar.rs`); Nexus itself keeps the Assistant's page.
//! It reads the window's [`Bots`] model and asks nothing of Gateway beyond what the model reads.

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_client::bots::{Bot, BotOwnerKind};
use nexus_desktop_models::bots::{Bots, BotsEvent, WriteState};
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
    _watch: Subscription,
}

impl BotPage {
    pub fn new(bots: Entity<Bots>, id: String, org_name: SharedString, cx: &mut Context<Self>) -> Self {
        let watch = cx.subscribe(&bots, |this: &mut Self, _, event: &BotsEvent, cx| match event {
            BotsEvent::Runs(id) | BotsEvent::Updated(id) if *id == this.id => cx.notify(),
            BotsEvent::Listed | BotsEvent::Reset => cx.notify(),
            _ => {}
        });
        bots.update(cx, |bots, cx| bots.load_runs(&id, cx));
        Self {
            bots,
            id,
            org_name,
            tab: Tab::default(),
            _watch: watch,
        }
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

    fn render_body(&self, bot: &Bot, problems: &[&WriteState], palette: Palette) -> Div {
        let look = Look::of(bot.avatar.as_deref(), &bot.id);
        v_flex()
            .flex_1()
            .items_center()
            .pt(px(96.))
            .gap(px(8.))
            .child(facet(
                SharedString::from(format!("bot-body-mark-{}", bot.id)),
                look,
                64.,
                palette.foreground,
                false,
            ))
            .child(ui::empty(bot.name.clone(), bot.job.clone(), palette).py(px(8.)))
            .children(problems.iter().filter_map(|state| match state {
                WriteState::Failed(line) => Some(ui::error_line(line.clone(), palette)),
                _ => None,
            }))
    }
}

impl Render for BotPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        v_flex()
            .id("bot-page")
            .debug_selector(|| "bot-page".into())
            .size_full()
            .child(self.render_head(&bot, status, &toggling, palette, cx))
            .child(self.render_body(&bot, &[&toggling, &saving], palette))
            .into_any_element()
    }
}
