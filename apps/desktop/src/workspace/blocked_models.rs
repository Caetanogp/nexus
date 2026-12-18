//! The model panel's rows that can't be picked (`nexus_desktop_new_session::unavailable`): a model the organization
//! blocks, a model coming soon, and an agent the open session can't switch to. Each draws dim, with its reason on the
//! next line. A blocked model's reason is the organization's lock (`setup::org_lock`), with Request access.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use nexus_workbench::driver::label;
use nexus_workbench::event::SessionAgent;

use super::model_menu::{harness_mark, maker_mark, provider_model_maker};
use crate::palette::Palette;
use crate::setup::Fixer;
use crate::setup::org_lock::{Item, org_lock};
pub(super) use nexus_desktop_new_session::unavailable::{Unavailable, unavailable_models, unswitchable_agents};

/// How dim a row that can't be picked is, beside the rows that can.
const DIM: f32 = 0.6;

/// An unavailable row: its mark and name, dim, and its reason on the next line. `harness` marks Gateway's models with
/// the agent that lists them; `org` names the organization in a request; `fixer` runs Request access, or the admin's
/// link to the rule.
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
                _ => reason_line(model.hint.clone().unwrap_or_else(|| "Coming soon".into()), palette),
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
    v_flex()
        .id(SharedString::from(id))
        .flex_none()
        .px(px(8.))
        .py(px(4.))
        .gap(px(2.))
        .text_size(px(13.))
        .child(
            h_flex()
                .gap(px(8.))
                .text_color(palette.muted)
                .when_some(maker, |row, maker| {
                    row.child(div().flex_none().opacity(DIM).child(maker_mark(&maker, 13., palette)))
                })
                .child(div().flex_1().min_w(px(0.)).truncate().child(name)),
        )
        .child(div().pl(px(21.)).child(reason))
        .into_any_element()
}

/// The reason under a row that can't be picked, quiet.
fn reason_line(text: String, palette: Palette) -> AnyElement {
    div()
        .text_size(px(12.))
        .text_color(palette.faint)
        .child(text)
        .into_any_element()
}
