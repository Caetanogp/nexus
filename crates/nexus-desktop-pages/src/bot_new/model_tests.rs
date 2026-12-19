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
        assert!(form.panel_open(), "a click keeps the panel open on the row's settings");
        assert_eq!(form.models.cursor, 1, "the pane shows the row in use");
    });
}

/// The panel's state machine on the form: hovering lightens a row and moves nothing, Down previews a row without
/// using it, Escape goes back to the form's model, and Enter uses the shown row and closes.
#[gpui_kit::test]
fn hover_moves_nothing_and_enter_uses_the_shown_row(cx: &mut TestAppContext) {
    let (form, cx) = open(cx);
    click(cx, "new-bot-model-chip");
    // Opus 5.5 in use, so Escape has a model to go back to.
    click(cx, "launch-row-0");
    let codex = cx.debug_bounds("launch-row-1").expect("Codex's row").center();
    cx.simulate_mouse_move(codex, None, gpui_kit::Modifiers::none());
    draw(cx);
    form.read_with(cx, |form, _| assert_eq!(form.models.cursor, 0, "hover keeps the pane"));
    cx.simulate_keystrokes("down");
    draw(cx);
    form.read_with(cx, |form, cx| {
        assert_eq!(form.models.cursor, 1, "Down previews Codex");
        assert_eq!(form.draft(cx).agent, "claude", "and uses nothing");
    });
    assert!(cx.debug_bounds("launch-detail-use").is_some(), "the pane offers Use");
    cx.simulate_keystrokes("escape");
    draw(cx);
    form.read_with(cx, |form, _| {
        assert_eq!(form.models.cursor, 0, "Escape goes back to the model in use");
        assert!(form.panel_open(), "and keeps the panel open");
    });
    cx.simulate_keystrokes("down enter");
    draw(cx);
    form.read_with(cx, |form, cx| {
        assert_eq!(form.draft(cx).agent, "codex", "Enter uses the shown row");
        assert!(!form.panel_open(), "and closes");
    });
}

/// The window's Escape (`close_panel`) runs the machine too: back to the form's model first, then closed.
#[gpui_kit::test]
fn the_windows_escape_goes_back_to_the_model_in_use_first(cx: &mut TestAppContext) {
    let (form, cx) = open(cx);
    click(cx, "new-bot-model-chip");
    click(cx, "launch-row-0");
    cx.simulate_keystrokes("down");
    form.update(cx, |form, cx| assert!(form.close_panel(cx)));
    cx.run_until_parked();
    form.read_with(cx, |form, _| {
        assert_eq!(form.models.cursor, 0, "back to the model in use");
        assert!(form.panel_open(), "still open");
    });
    form.update(cx, |form, cx| assert!(form.close_panel(cx)));
    cx.run_until_parked();
    form.read_with(cx, |form, _| assert!(!form.panel_open(), "the second Escape closes"));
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
