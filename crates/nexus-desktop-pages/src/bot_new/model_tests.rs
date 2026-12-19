//! The New bot dialog's model chip opens the session's model panel, which lists every agent's models: a pick sets the
//! bot's agent and model, and the level the person picks goes with them.

use std::rc::Rc;

use gpui_kit::{AppContext, Entity, TestAppContext, VisualTestContext, px, size};
use nexus_client::bots::BotEffort;
use nexus_desktop_models::bots::Bots;
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{Effort, SessionAgent};

use super::super::{NewBotForm, NewBotSetup};

fn model(id: &str, name: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        efforts: vec![Effort::Low, Effort::High],
        synthetic_default: false,
        resolved_id: None,
        fast: false,
    }
}

/// The dialog in a window: Claude Code lists Opus 5.5, Codex lists GPT-6.
fn open(cx: &mut TestAppContext) -> (Entity<NewBotForm>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(crate::Theme(crate::palette::Palette::solid_for(false)));
    });
    let bots = cx.new(|_| Bots::default());
    let setup = NewBotSetup {
        org_name: "Acme".into(),
        admin: false,
        projects: Vec::new(),
        timezone: "UTC".into(),
        catalog: Rc::new(|agent, _| match agent {
            SessionAgent::Claude => vec![model("claude-opus-5-5", "Opus 5.5")],
            SessionAgent::Codex => vec![model("gpt-6", "GPT-6")],
            _ => Vec::new(),
        }),
        first_name: None,
        pay: None,
    };
    let (form, cx) = cx.add_window_view(|window, cx| NewBotForm::new(bots, setup, window, cx));
    cx.simulate_resize(size(px(1400.), px(900.)));
    draw(cx);
    (form, cx)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn click(cx: &mut VisualTestContext, selector: &'static str) {
    let bounds = cx.debug_bounds(selector).unwrap_or_else(|| panic!("{selector} shows"));
    cx.simulate_click(bounds.center(), Default::default());
    draw(cx);
}

/// The panel lists both agents' models; a Codex row makes a Codex bot on that model.
#[gpui_kit::test]
fn a_row_of_another_agent_picks_the_agent_and_its_model(cx: &mut TestAppContext) {
    let (form, cx) = open(cx);
    form.read_with(cx, |form, cx| {
        let draft = form.draft(cx);
        assert_eq!(
            (draft.agent.as_str(), draft.model),
            ("claude", None),
            "Claude Code at its default"
        );
    });
    click(cx, "new-bot-model-chip");
    assert!(
        cx.debug_bounds("launch-model-menu").is_some(),
        "the session's panel opens"
    );
    assert!(cx.debug_bounds("launch-row-1").is_some(), "Codex's model is listed too");
    click(cx, "launch-row-1");
    form.read_with(cx, |form, cx| {
        let draft = form.draft(cx);
        assert_eq!((draft.agent.as_str(), draft.model.as_deref()), ("codex", Some("gpt-6")));
        // The panel's state machine (`panel_state.rs`): a click uses the model and keeps the panel open on it.
        assert!(form.panel_open(), "a click keeps the panel open");
    });
}

/// A level picked in the detail goes with the bot; on another row it moves the bot to that row first.
#[gpui_kit::test]
fn a_level_picked_in_the_detail_is_sent(cx: &mut TestAppContext) {
    let (form, cx) = open(cx);
    click(cx, "new-bot-model-chip");
    form.update(cx, |form, cx| {
        let rows = form.panel_rows(cx);
        let (codex, _) = rows[1].clone();
        let pick = nexus_desktop_new_session::model_detail::DetailPick::Effort {
            effort: Some(Effort::High),
            in_session: true,
        };
        nexus_desktop_new_session::host::ModelPanelHost::pick_detail(form, codex, pick, cx);
        let draft = form.draft(cx);
        assert_eq!(draft.agent, "codex");
        assert_eq!(draft.effort, Some(BotEffort::High));
        assert_eq!(draft.fast, None, "no fast mode on a model without one");
    });
}
