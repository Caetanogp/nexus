//! The Linear trigger's fields: Event chips, then the Team select for an issue event. A comment event carries no team,
//! so the select hides for it. "Every team" saves no team.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_desktop_models::bot_linear::{LinearEvent, team_label};
use nexus_desktop_models::bots::Load;

use super::{SheetSelect, TriggerSheet};
use crate::bot_new::select::{Choice, Selects};
use crate::palette::Palette;
use crate::ui;

/// The Team select's first row, and its label while no team is picked.
const EVERY_TEAM: &str = "Every team";
/// In place of the Team select when the Linear connector sees no team.
const NO_TEAMS: &str = "No teams are visible to Nexus's Linear connector.";

impl TriggerSheet {
    pub(super) fn render_linear(&self, palette: Palette, cx: &mut Context<Self>) -> Div {
        let chips = LinearEvent::ALL.map(|event| {
            let id = self.id(&format!("linear-{}", event.label()));
            let selector = id.clone();
            ui::chip(id, event.label(), event == self.linear_event, palette)
                .debug_selector(move || selector.to_string())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.linear_event = event;
                    cx.notify();
                }))
        });
        v_flex()
            .gap(px(10.))
            .child(ui::field(
                "Event",
                h_flex().flex_wrap().gap(px(6.)).children(chips),
                palette,
            ))
            .when(self.linear_event.has_team(), |body| {
                body.child(ui::field("Team", self.render_team(palette, cx), palette))
            })
    }

    /// The Team select: "Every team", then each team Nexus's Linear connector sees, with its key. While they are read,
    /// or when the read failed or found none, a line says so in its place.
    fn render_team(&self, palette: Palette, cx: &mut Context<Self>) -> AnyElement {
        let teams = match self.bots.read(cx).linear_teams() {
            Load::Idle | Load::Loading => {
                return ui::footnote("Reading the Linear teams…", palette).into_any_element();
            }
            Load::Failed(line) => return ui::error_line(line.clone(), palette).into_any_element(),
            Load::Ready(teams) if teams.is_empty() => return ui::footnote(NO_TEAMS, palette).into_any_element(),
            Load::Ready(teams) => teams.clone(),
        };
        let label = match (self.team.is_empty(), self.team_name.is_empty()) {
            (true, _) => EVERY_TEAM.to_string(),
            (false, true) => team_label(&self.team, &teams),
            (false, false) => self.team_name.clone(),
        };
        let mut choices = vec![Choice {
            label: EVERY_TEAM.into(),
            hint: None,
            picked: self.team.is_empty(),
            pick: Box::new(|this: &mut Self, _| {
                this.team.clear();
                this.team_name.clear();
            }),
        }];
        choices.extend(teams.into_iter().map(|team| Choice {
            label: team.name.clone().into(),
            hint: (!team.key.is_empty()).then(|| team.key.clone().into()),
            picked: team.id == self.team,
            pick: Box::new(move |this: &mut Self, _| {
                this.team = team.id.clone();
                this.team_name = team.name.clone();
            }),
        }));
        self.render_select(SheetSelect::Team, label, choices, false, palette, cx)
            .into_any_element()
    }
}
