//! How the trigger form draws: a bordered box in the list, its kind's head, its kind's fields, "Ask it to", the line
//! to fix, then Cancel and the button. It fades in as it opens.

use gpui_kit::component::input::InputState;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::bot_slack::channel_label;
use nexus_desktop_models::bots::Load;
use nexus_desktop_models::bots_triggers::{AddKind, GithubEvent};

use super::add_menu::kind_icon;
use super::{SheetSelect, TriggerSheet};
use crate::bot_new::field_frame;
use crate::bot_new::select::{Choice, Selects};
use crate::palette::Palette;
use crate::{palette, tokens, ui};

/// The Repositories select's first row, and its label while no repository is picked.
const EVERY_REPO: &str = "Every repository it works in";
/// The Channel select's label while no channel is picked.
const PICK_CHANNEL: &str = "Pick a channel";
/// In place of the Channel select when the Slack connector sees no channel.
const NO_CHANNELS: &str = "No channels are visible to Nexus's Slack connector.";
/// The Slack trigger's "On" chips.
const ANY_MESSAGE: &str = "Any message";
const ONLY_MENTIONS: &str = "Only @-mentions of it";

impl TriggerSheet {
    pub(super) fn id(&self, part: &str) -> SharedString {
        format!("{}-{part}", self.prefix).into()
    }

    fn render_body(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let input = |input: &Entity<InputState>| field_frame(ui::input_box(input, palette), palette);
        match self.kind {
            AddKind::Schedule => v_flex().child(self.schedule.clone()),
            AddKind::Github => v_flex()
                .gap(px(10.))
                .child(ui::field(
                    "Event",
                    h_flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(GithubEvent::ALL.into_iter().map(|event| {
                            ui::chip(
                                self.id(&format!("event-{}", event.label())),
                                event.label(),
                                event == self.event,
                                palette,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.event = event;
                                cx.notify();
                            }))
                        })),
                    palette,
                ))
                .when(self.event.has_branch(), |body| {
                    body.child(ui::field("Branch", input(&self.branch), palette))
                })
                .child(ui::field("Repositories", self.render_repos(palette, cx), palette)),
            AddKind::Slack => v_flex()
                .gap(px(10.))
                .child(ui::field("Channel", self.render_channel(palette, cx), palette))
                .child(ui::field(
                    "On",
                    h_flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children([(ANY_MESSAGE, false), (ONLY_MENTIONS, true)].map(|(label, mentions)| {
                            let id = self.id(&format!("on-{label}"));
                            let selector = id.clone();
                            ui::chip(id, label, self.mentions == mentions, palette)
                                .debug_selector(move || selector.to_string())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mentions = mentions;
                                    cx.notify();
                                }))
                        })),
                    palette,
                )),
            AddKind::Linear => self.render_linear(palette, cx),
        }
    }

    /// The Slack trigger's Channel: a select of the channels Nexus's Slack connector sees, each `#name`, a private one
    /// marked. While they are read, or when the read failed or found none, a line says so in its place.
    fn render_channel(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let channels = match self.bots.read(cx).slack_channels() {
            Load::Idle | Load::Loading => {
                return ui::footnote("Reading the Slack channels…", palette).into_any_element();
            }
            Load::Failed(line) => return ui::error_line(line.clone(), palette).into_any_element(),
            Load::Ready(channels) if channels.is_empty() => {
                return ui::footnote(NO_CHANNELS, palette).into_any_element();
            }
            Load::Ready(channels) => channels.clone(),
        };
        let label = if self.channel.is_empty() {
            PICK_CHANNEL.to_string()
        } else if self.channel_name.is_empty() {
            channel_label(&self.channel, &channels)
        } else {
            format!("#{}", self.channel_name)
        };
        let choices = channels
            .into_iter()
            .map(|channel| Choice {
                label: format!("#{}", channel.name).into(),
                hint: (channel.is_private == Some(true)).then(|| "Private".into()),
                picked: channel.id == self.channel,
                pick: Box::new(move |this: &mut Self, _| {
                    this.channel = channel.id.clone();
                    this.channel_name = channel.name.clone();
                }),
            })
            .collect();
        self.render_select(SheetSelect::Channel, label, choices, false, palette, cx)
            .into_any_element()
    }

    /// The GitHub trigger's Repositories: "Every repository it works in", then each repository its owner offers, with
    /// its project's name. Picks stay open, as Works in's do.
    fn render_repos(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let every = self.offer.every.len();
        let mut choices = vec![Choice {
            label: EVERY_REPO.into(),
            hint: (every > 0).then(|| every.to_string().into()),
            picked: self.repos.is_empty(),
            pick: Box::new(|this: &mut Self, _| this.repos.clear()),
        }];
        for choice in &self.offer.repos {
            let name = choice.repo.clone();
            choices.push(Choice {
                label: choice.repo.clone().into(),
                hint: Some(choice.project.clone().into()),
                picked: self.repos.contains(&choice.repo),
                pick: Box::new(move |this: &mut Self, _| this.toggle_repo(&name)),
            });
        }
        let label = if self.repos.is_empty() {
            EVERY_REPO.to_string()
        } else {
            self.repos.join(", ")
        };
        self.render_select(SheetSelect::Repos, label, choices, true, palette, cx)
    }
}

impl Render for TriggerSheet {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = palette(cx);
        let kind = self.kind;
        let save = if self.editing { "Save" } else { "Add trigger" };
        let button_id = self.id("sheet-add");
        let button = if self.busy {
            ui::disabled_button(button_id.clone(), "Saving…", palette)
        } else {
            ui::primary_button(button_id.clone(), save, palette).on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
        };
        let sheet_id = self.id("sheet");
        let selector = sheet_id.clone();
        let sheet = v_flex()
            .id(sheet_id)
            .debug_selector(move || selector.to_string())
            .p(px(12.))
            .gap(px(12.))
            .rounded(px(tokens::ROW_RADIUS))
            .border_1()
            .border_color(palette.border)
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(ui::icon(kind_icon(kind), palette.icon))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(palette.strong)
                            .child(kind.label()),
                    ),
            )
            .child(self.render_body(palette, cx))
            .child(ui::field(
                "Ask it to",
                field_frame(ui::input_box(&self.prompt, palette), palette),
                palette,
            ))
            .when_some(self.error, |sheet, line| sheet.child(ui::error_line(line, palette)))
            .child(
                h_flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        ui::button(self.id("sheet-cancel"), "Cancel", palette)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(button.debug_selector(move || button_id.to_string())),
            );
        crate::motion::fade_in(sheet, self.id("sheet-in"))
    }
}
