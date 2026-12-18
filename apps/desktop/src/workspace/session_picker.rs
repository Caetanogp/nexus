//! The model picker in an open Gateway chat (a session made before every session had one New session screen, with no project). There is one picker:
//! `new_code.rs`'s model panel. Here it lists Gateway's catalog (`/v1/models`) as the Nexus agent's models, so the open
//! chat picks from the same panel, chip and keys as any other session. A new session never comes here: with or without
//! a project it lists the agents' models, and the picked model and its source decide the agent and who pays.
//!
//! TODO: move the open Gateway chat's transcript into `code_view.rs`, then delete this file.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::SessionAgent;

use super::code_picker::{Catalog, Model, Source};
use super::model_menu::{maker_mark, provider_model_maker};
use super::new_code::{LaunchMenu, LaunchRow};
use super::overlay::OverlaySlot;
use super::{View, Workspace};
use crate::model::{AUTO, ModelChoice, maker_name};
use crate::motion;
use crate::palette::Palette;

/// A Gateway model the person can pick now: listed, allowed and supported.
pub(super) fn pickable<'a>(models: &'a [ModelChoice], id: &str) -> Option<&'a ModelChoice> {
    models
        .iter()
        .find(|model| model.id == id && model.usable && !model.off && model.id != AUTO)
}

impl Workspace {
    /// A new session with no project, on the New session screen: only its context row differs.
    pub(super) fn new_plain(&self) -> bool {
        matches!(self.view, View::NewCode) && self.code_form.plain
    }

    /// The picker serves an open Gateway chat.
    pub(super) fn chat_picker(&self) -> bool {
        matches!(self.view, View::Chat)
    }

    /// Gateway's catalog as the Nexus agent's models. Auto is the Default row, so it is not listed twice.
    pub(super) fn gateway_models(&self) -> Vec<nexus_workbench::agent_models::Model> {
        self.models
            .iter()
            .filter(|model| pickable(&self.models, &model.id).is_some())
            .map(|model| nexus_workbench::agent_models::Model {
                id: model.id.clone(),
                name: model.name.clone(),
                efforts: Vec::new(),
                synthetic_default: false,
                resolved_id: None,
                fast: false,
            })
            .collect()
    }

    /// The open chat's one catalog: the Nexus agent on Gateway's models.
    pub(super) fn chat_picker_catalog(&self) -> Vec<Catalog<SessionAgent>> {
        vec![Catalog {
            agent: SessionAgent::Nexus,
            source: Source::Gateway,
            name: "Nexus".into(),
            installed: true,
            default_name: Some("Auto".into()),
            models: self
                .gateway_models()
                .into_iter()
                .map(|model| Model {
                    id: model.id,
                    name: model.name,
                })
                .collect(),
        }]
    }

    /// The pick the picker marks and opens on: the open session's, else the form's.
    pub(super) fn picked_pair(&self) -> (SessionAgent, Option<String>) {
        self.session_pick()
            .unwrap_or_else(|| (self.code_form.agent, self.code_form.model.clone()))
    }

    /// Pick a Gateway row for the open chat: the model of its next message.
    pub(super) fn pick_chat_row(&mut self, row: LaunchRow, window: &mut Window, cx: &mut Context<Self>) {
        self.use_chat_row(row, true, window, cx);
    }

    /// Make a Gateway row the open chat's model, then close the panel when `close` says so: a click keeps it open
    /// (`panel_state.rs`).
    pub(super) fn use_chat_row(&mut self, row: LaunchRow, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let model = row.model.as_deref().and_then(|id| pickable(&self.models, id)).cloned();
        if row.agent != SessionAgent::Nexus || (row.model.is_some() && model.is_none()) {
            return;
        }
        if close {
            self.overlay.close_launch_menu();
            self.pick_model(model, window, cx);
        } else {
            self.model = model;
            self.capture_gateway_choices(cx);
            cx.notify();
        }
    }

    /// The open chat's model chip shows the model's maker and opens the model panel.
    pub(super) fn render_chat_model_chip(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let open = self.overlay.launch_menu() == Some(LaunchMenu::Model);
        let label: SharedString = self
            .model
            .as_ref()
            .map_or_else(|| "Auto".into(), |choice| choice.name.clone().into());
        let choice = self.model.as_ref();
        let maker = provider_model_maker(
            choice.map(|choice| choice.id.as_str()),
            choice.map(|choice| choice.maker.as_str()),
        );
        let chip = super::code_dock::chip("chat-model-chip", maker.as_deref(), label, open, palette)
            .min_w_0()
            .flex_shrink(1.)
            .on_click(cx.listener(|this, _, window, cx| this.toggle_launch_menu(LaunchMenu::Model, window, cx)));
        div()
            .relative()
            .min_w_0()
            .flex_shrink(1.)
            .child(chip)
            .when_some(motion::presence("launch-model-menu", open, cx), |frame, phase| {
                let menu = phase.menu("launch-model-menu", 4., self.render_launch_model_menu(palette, cx));
                frame.child(super::new_code::menu_by_chip(menu, false))
            })
            .into_any_element()
    }

    /// The panel's right pane for a Gateway row: the model, its maker, what it costs and where it runs. Effort and
    /// permissions belong to an agent on a computer, so a Gateway row has neither.
    pub(super) fn render_gateway_detail(&self, row: LaunchRow, palette: Palette, cx: &mut Context<Self>) -> Div {
        let choice = row
            .model
            .as_deref()
            .and_then(|id| self.models.iter().find(|model| model.id == id));
        let maker = provider_model_maker(row.model.as_deref(), choice.map(|choice| choice.maker.as_str()));
        let name: SharedString = choice.map_or_else(|| "Auto".into(), |choice| choice.name.clone().into());
        let fact = |label: &'static str, value: String| {
            h_flex()
                .gap(px(8.))
                .text_size(px(12.5))
                .child(div().w(px(76.)).flex_none().text_color(palette.faint).child(label))
                .child(div().min_w(px(0.)).text_color(palette.muted).child(value))
        };
        let org = self
            .org_scope
            .account(cx)
            .map(|account| account.org_name.clone())
            .filter(|org| !org.is_empty())
            .unwrap_or_else(|| "your organization".into());
        let mut facts = v_flex().gap(px(6.));
        facts = facts.child(fact(
            "Maker",
            choice.map_or_else(
                || "Nexus picks per message".into(),
                |choice| maker_name(maker.as_deref().unwrap_or(&choice.maker)),
            ),
        ));
        if let Some(price) = choice.and_then(|choice| choice.output_usd) {
            facts = facts.child(fact("Output", format!("${price:.2} per million tokens")));
        }
        if let Some(cap) = self.free_start_cap(cx)
            && choice.is_some_and(|choice| choice.free_start_pays(cap))
        {
            facts = facts.child(fact("Pays", "Your free start".into()));
        } else {
            facts = facts.child(fact("Pays", format!("{org}'s credits")));
        }
        facts = facts.child(fact("Runs on", "Cloud · the Nexus agent".into()));
        if let Some(hint) = choice.and_then(|choice| choice.hint.clone()) {
            facts = facts.child(div().text_size(px(12.)).text_color(palette.faint).child(hint));
        }
        v_flex()
            .p(px(14.))
            .gap(px(14.))
            .child(
                h_flex()
                    .gap(px(10.))
                    .when_some(maker, |head, maker| {
                        head.child(
                            div()
                                .flex_none()
                                .size(px(30.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(8.))
                                .bg(palette.raised)
                                .child(maker_mark(&maker, 16., palette)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(name),
                    )
                    .child(self.pin_button(row, palette, cx)),
            )
            .child(facts)
    }
}
