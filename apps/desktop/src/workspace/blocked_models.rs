//! The model panel's rows that can't be picked (`nexus_desktop_new_session::unavailable`): a model the organization
//! blocks, a model coming soon, and an agent the open session can't switch to. Each draws as the shared row
//! (`model_panel_parts::unavailable_row`), dim, with its reason on the next line. A blocked model's reason is the
//! organization's lock (`setup::org_lock`), with Request access.

use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_desktop_ui::model_panel_parts::{reason_line, unavailable_row};
use nexus_workbench::driver::label;
use nexus_workbench::event::SessionAgent;

use super::model_menu::{harness_mark, maker_mark, provider_model_maker};
use crate::palette::Palette;
use crate::setup::Fixer;
use crate::setup::org_lock::{Item, org_lock};
pub(super) use nexus_desktop_new_session::unavailable::{Unavailable, unavailable_models, unswitchable_agents};

/// An unavailable row. `harness` marks Gateway's models with the agent that lists them; `org` names the organization
/// in a request; `fixer` runs Request access, or the admin's link to the rule.
pub(super) fn render_unavailable(
    row: &Unavailable,
    harness: Option<SessionAgent>,
    org: &str,
    fixer: &Fixer,
    palette: Palette,
    cx: &App,
) -> AnyElement {
    let (id, maker, name, reason) = match row {
        Unavailable::Blocked(model) | Unavailable::Soon(model) => {
            let maker = match harness {
                Some(agent) => Some(harness_mark(agent).to_string()),
                None => provider_model_maker(Some(&model.id), Some(&model.maker)),
            };
            let reason = match row {
                Unavailable::Blocked(_) => org_lock(Item::Model, &model.id, &model.name, org)
                    .render(fixer, palette, cx)
                    .into_any_element(),
                _ => reason_line(model.unusable_reason(), palette),
            };
            (format!("blocked-model-{}", model.id), maker, model.name.clone(), reason)
        }
        Unavailable::Agent { agent, reason } => (
            format!("unswitchable-agent-{}", agent.as_str()),
            Some(harness_mark(*agent).to_string()),
            label(*agent).to_string(),
            reason_line(reason.clone(), palette),
        ),
    };
    let mark = maker.map(|maker| maker_mark(&maker, 13., palette).into_any_element());
    unavailable_row(SharedString::from(id), mark, name, reason, palette).into_any_element()
}
