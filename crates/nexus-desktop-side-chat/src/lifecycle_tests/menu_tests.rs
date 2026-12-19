//! The side chat's "/" menu and commands, as the session composer's (`menus.rs`).
use super::super::composer::Section;
use super::super::{SideChat, SideEvent};
use super::{Rpc, summary};
use gpui_kit::{
    Entity, Focusable, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput,
    TestAppContext, VisualTestContext,
};
use nexus_desktop_models::slash::Action;
use nexus_workbench::event::{AgentCapabilities, Effort, Pending, SessionAgent};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

/// A Claude Code side chat whose agent reported `/review` and compaction.
fn chat<'a>(cx: &'a mut TestAppContext, rpc: &Rpc) -> (Entity<SideChat>, &'a mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let mut side = summary("menu-side", "parent");
    side.agent = SessionAgent::Claude;
    side.capabilities = Some(Box::new(AgentCapabilities {
        commands: Some(vec!["review".into(), "rename".into()]),
        compact: true,
        ..Default::default()
    }));
    cx.add_window_view(|window, cx| SideChat::new(side, "Parent".into(), rpc.runs("machine"), window, cx))
}

fn send(chat: &Entity<SideChat>, cx: &mut VisualTestContext, text: &str) {
    chat.update_in(cx, |chat, window, cx| {
        chat.input.update(cx, |input, cx| input.set_value(text, window, cx));
        chat.send(false, window, cx);
    });
    cx.run_until_parked();
}

fn text(chat: &Entity<SideChat>, cx: &mut VisualTestContext) -> String {
    chat.read_with(cx, |chat, cx| chat.input.read(cx).value().to_string())
}

#[gpui_kit::test]
fn only_nexus_side_chats_accept_gateway_models(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    let model = crate::model::ModelChoice {
        id: "gateway/model".into(),
        name: "Gateway model".into(),
        maker: "Gateway".into(),
        hint: None,
        usable: true,
        off: false,
        output_usd: None,
    };
    chat.update_in(cx, |chat, _, _| {
        for agent in [SessionAgent::Claude, SessionAgent::Acp, SessionAgent::Nexus] {
            chat.summary.agent = agent;
            chat.gateway_models(std::slice::from_ref(&model));
            assert_eq!(
                chat.models.first().map(|entry| entry.id.as_str()),
                (agent == SessionAgent::Nexus).then_some(model.id.as_str())
            );
        }
    });
}

#[gpui_kit::test]
fn a_nexus_side_chat_keeps_gateways_models_it_cant_pick_listed_with_the_reason(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    let model = |id: &str, usable: bool, off: bool| crate::model::ModelChoice {
        id: id.into(),
        name: id.into(),
        maker: "openai".into(),
        hint: (!usable && !off).then(|| "Coming soon".into()),
        usable,
        off,
        output_usd: None,
    };
    let models = [
        model("a/usable", true, false),
        model("a/blocked", false, true),
        model("a/soon", false, false),
        model(crate::model::AUTO, false, false),
    ];
    chat.update_in(cx, |chat, window, cx| {
        chat.summary.agent = SessionAgent::Nexus;
        chat.gateway_models(&models);
        let picked: Vec<_> = chat.models.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(picked, ["a/usable"]);
        let unusable: Vec<_> = chat
            .unusable
            .iter()
            .map(|entry| (entry.id.as_str(), entry.unusable_reason()))
            .collect();
        assert_eq!(
            unusable,
            [
                ("a/blocked", "Your organization turned this model off.".to_string()),
                ("a/soon", "Coming soon".to_string()),
            ]
        );
        chat.settings(Section::Model, window, cx);
    });
    // The menu draws its rows, the dim ones and Reasoning with no field for a model's identifier.
    cx.run_until_parked();
    chat.read_with(cx, |chat, _| assert_eq!(chat.settings, Some(Section::Model)));
}

#[gpui_kit::test]
fn the_menu_lists_the_side_chats_commands_then_its_agents(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    let names: Vec<String> = chat.read_with(cx, |chat, _| {
        chat.slash_list().into_iter().map(|command| command.name).collect()
    });
    for name in [
        "model",
        "effort",
        "permissions",
        "compact",
        "restart",
        "terminal",
        "review",
    ] {
        assert!(names.iter().any(|listed| listed == name), "{name} in {names:?}");
    }
    // No unique name and no side chat of its own; the agent's /rename stays replaced.
    for name in ["name", "rename", "btw", "side"] {
        assert!(!names.iter().any(|listed| listed == name), "{name} in {names:?}");
    }
}

#[gpui_kit::test]
fn enter_completes_the_highlighted_command_and_esc_closes_the_menu(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    chat.update_in(cx, |chat, window, cx| {
        chat.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.set_value("/mod", window, cx);
        });
        assert!(chat.slash_rows(window, cx).is_some(), "the menu opens on /mod");
        assert!(chat.menu_pick(true, window, cx));
    });
    assert_eq!(text(&chat, cx), "/model ");
    chat.update_in(cx, |chat, window, cx| {
        chat.input.update(cx, |input, cx| input.set_value("/re", window, cx));
        assert!(chat.menu_dismiss(window, cx));
        assert!(chat.slash_rows(window, cx).is_none(), "closed for this text");
        assert!(!chat.menu_pick(true, window, cx), "Enter sends again");
    });
    assert_eq!(rpc.count("wb_send_files"), 0);
}

#[gpui_kit::test]
fn a_nexus_command_opens_the_side_chats_own_menu_and_sends_nothing(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    send(&chat, cx, "/model");
    assert_eq!(rpc.count("wb_send_files"), 0);
    assert_eq!(text(&chat, cx), "");
    chat.read_with(cx, |chat, _| assert_eq!(chat.settings, Some(Section::Model)));
    send(&chat, cx, "/model gpt");
    chat.read_with(cx, |chat, _| {
        assert_eq!(
            chat.note.as_deref(),
            Some("/model opens a Nexus control and accepts no arguments.")
        );
    });
    assert_eq!(text(&chat, cx), "/model gpt", "a refused command stays in the composer");
}

#[gpui_kit::test]
fn a_side_model_pick_sends_default_when_the_new_model_omits_the_level(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    chat.update_in(cx, |chat, window, cx| {
        chat.summary.model = Some("wide".into());
        chat.summary.effort = Some(Effort::High);
        chat.summary.pending = Some(Pending {
            model: Some(Some("narrow".into())),
            effort: Some(Some(Effort::Xhigh)),
            permission_mode: None,
            fast: None,
        });
        chat.settings(Section::Model, window, cx);
    });
    rpc.take("wb_agent_models")
        .answer
        .send(Ok(json!([{"agent":"claude","models":[
            {"id":"wide","name":"Wide","efforts":["high","xhigh"]},
            {"id":"narrow","name":"Narrow","efforts":["high"]}
        ]}])))
        .unwrap();
    cx.run_until_parked();
    chat.update_in(cx, |chat, window, cx| {
        assert_eq!(chat.efforts(), [(Effort::High, "High")]);
        chat.pick_model(Some("narrow"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        rpc.take("wb_thread_update").args,
        json!({"threadId":"menu-side","model":"narrow","effort":""})
    );
}

/// The model menu open on `wide`, with `wide` and `narrow` listed.
fn open_model_menu(chat: &Entity<SideChat>, rpc: &Rpc, cx: &mut VisualTestContext) {
    chat.update_in(cx, |chat, window, cx| {
        chat.summary.model = Some("wide".into());
        chat.settings(Section::Model, window, cx);
    });
    rpc.take("wb_agent_models")
        .answer
        .send(Ok(json!([{"agent":"claude","models":[
            {"id":"wide","name":"Wide","efforts":["high"]},
            {"id":"narrow","name":"Narrow","efforts":["high"]}
        ]}])))
        .unwrap();
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, selector: &'static str, count: usize) {
    let at = cx.debug_bounds(selector).expect("the row is drawn").center();
    cx.simulate_event(MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: count,
        ..Default::default()
    });
    cx.simulate_event(MouseUpEvent {
        position: at,
        button: MouseButton::Left,
        click_count: count,
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_click_on_a_side_model_uses_it_and_keeps_the_menu_open_for_reasoning(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    open_model_menu(&chat, &rpc, cx);
    chat.read_with(cx, |chat, _| {
        assert_eq!(chat.model_cursor, 1, "the menu opens on the model in use")
    });
    click(cx, "side-model-narrow", 1);
    assert_eq!(rpc.take("wb_thread_update").args["model"], "narrow");
    chat.read_with(cx, |chat, _| {
        assert_eq!(chat.settings, Some(Section::Model), "the menu stays open");
        assert_eq!(chat.model_cursor, 2);
    });
    // A double click uses the model and closes.
    click(cx, "side-model-default", 2);
    assert_eq!(rpc.take("wb_thread_update").args["model"], "");
    chat.read_with(cx, |chat, _| assert_eq!(chat.settings, None));
}

#[gpui_kit::test]
fn esc_on_the_side_model_in_use_closes_the_menu(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    open_model_menu(&chat, &rpc, cx);
    cx.update(|window, cx| {
        let result = window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("escape").unwrap(),
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        );
        assert!(!result.propagate, "Esc stops at the side chat");
        assert!(chat.read(cx).input.focus_handle(cx).is_focused(window));
    });
    chat.read_with(cx, |chat, _| assert_eq!(chat.settings, None));
    assert_eq!(rpc.count("wb_thread_update"), 0, "Esc keeps the model in use");
}

#[gpui_kit::test]
fn a_side_model_pick_uses_usual_levels_before_the_catalog_loads(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    chat.update_in(cx, |chat, window, cx| {
        chat.summary.effort = Some(Effort::Xhigh);
        chat.pick_model(Some("narrow"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        rpc.take("wb_thread_update").args,
        json!({"threadId":"menu-side","model":"narrow","effort":"xhigh"})
    );
}

#[gpui_kit::test]
fn a_side_pick_of_default_keeps_the_pending_level_that_model_lists(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    chat.update_in(cx, |chat, window, cx| {
        chat.summary.effort = Some(Effort::Xhigh);
        chat.summary.pending = Some(Pending {
            model: None,
            effort: Some(Some(Effort::Low)),
            permission_mode: None,
            fast: None,
        });
        chat.settings(Section::Model, window, cx);
    });
    rpc.take("wb_agent_models")
        .answer
        .send(Ok(json!([{"agent":"claude","models":[
            {"id":"default","name":"Default","efforts":["low"]}
        ]}])))
        .unwrap();
    cx.run_until_parked();
    chat.update_in(cx, |chat, window, cx| chat.pick_model(None, window, cx));
    cx.run_until_parked();
    assert_eq!(
        rpc.take("wb_thread_update").args,
        json!({"threadId":"menu-side","model":"","effort":"low"})
    );
}

#[gpui_kit::test]
fn a_side_model_pick_repeats_pending_default_while_an_explicit_level_is_confirmed(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    chat.update_in(cx, |chat, window, cx| {
        chat.summary.effort = Some(Effort::Xhigh);
        chat.summary.pending = Some(Pending {
            effort: Some(None),
            ..Pending::default()
        });
        chat.pick_model(Some("narrow"), window, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        rpc.take("wb_thread_update").args,
        json!({"threadId":"menu-side","model":"narrow","effort":""})
    );
}

#[gpui_kit::test]
fn compact_and_restart_reach_the_side_thread(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    send(&chat, cx, "/compact keep the tests");
    let compact = rpc.take("wb_compact");
    assert_eq!(compact.args["threadId"], "menu-side");
    assert_eq!(compact.args["instructions"], "keep the tests");
    compact.answer.send(Ok(json!(null))).unwrap();
    cx.run_until_parked();
    send(&chat, cx, "/restart");
    let stop = rpc.take("wb_stop");
    assert_eq!(stop.args, json!({"threadId": "menu-side", "restart": true}));
    assert_eq!(rpc.count("wb_send_files"), 0);
}

#[gpui_kit::test]
fn a_session_tool_opens_in_the_workspace_and_an_agent_command_goes_to_the_agent(cx: &mut TestAppContext) {
    let rpc = Rpc::default();
    let (chat, cx) = chat(cx, &rpc);
    let heard = Rc::new(RefCell::new(Vec::new()));
    let _subscription = cx.update({
        let heard = heard.clone();
        let chat = chat.clone();
        move |_, cx| {
            cx.subscribe(&chat, move |_, event: &SideEvent, _| {
                if let SideEvent::Slash(action) = event {
                    heard.borrow_mut().push(*action);
                }
            })
        }
    });
    send(&chat, cx, "/terminal");
    assert_eq!(*heard.borrow(), [Action::Terminal]);
    assert_eq!(rpc.count("wb_send_files"), 0);
    send(&chat, cx, "/review the diff");
    assert_eq!(rpc.take("wb_send_files").args["text"], "/review the diff");
}
