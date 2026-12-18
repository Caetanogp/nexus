//! The row against a fake Gateway: it reads the list and the saved pick, and saves a new one.
#[path = "../general_data_test_backend.rs"]
mod backend;

use std::rc::Rc;
use std::sync::Arc;

use backend::{BackendFixture, Pending};
use gpui_kit::{Entity, TestAppContext, WindowAppearance};
use serde_json::{Value, json};

use super::{Choice, DefaultComputer};
use crate::gateway::Verb;
use crate::{Ctx, Load, Theme};
use nexus_client::computers;

fn fixture(cx: &mut TestAppContext) -> (Entity<DefaultComputer>, Arc<BackendFixture>) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Theme(crate::palette::Palette::for_choice(
            crate::palette::ThemeChoice::System,
            WindowAppearance::Light,
        )));
    });
    let gateway = BackendFixture::new();
    let window = cx.add_window(|window, cx| {
        let ctx = Ctx {
            device: crate::DeviceCtx {
                local_workspace: false,
                settings_fields: crate::settings_fields::SettingsFields::new(window, gpui_kit::ScrollHandle::new()),
                gateway_url: "http://gateway.invalid".into(),
                navigate: Rc::new(|_, _, _| {}),
                navigate_settings: Rc::new(|_, _, _| {}),
                switch_gateway: Rc::new(|_, _, _| Ok(())),
                settings_saved: Rc::new(|_, _| {}),
                restart_for_update: Rc::new(|_| Ok(())),
                restart_for_service: Rc::new(|_| Ok(())),
                code: Rc::new(|_| crate::CodeAccess::default()),
                new_code_session: Rc::new(|_, _| {}),
                device_fixer: None,
            },
            gateway: crate::gateway::account::AccountGateway::fixture(gateway.clone()),
            org: "example".into(),
            org_name: "Example".into(),
            email: "a@example.test".into(),
            identity: None,
            new_cloud_session: Rc::new(|_, _| {}),
            codex_team_api: Rc::new(|_, _| {}),
            team: Rc::new(|_| Default::default()),
            watch: Rc::new(|_, _, _| {}),
            fixer: crate::setup::Fixer::inert(),
        };
        DefaultComputer::new(ctx, cx)
    });
    cx.run_until_parked();
    let view = window.root(cx).expect("the row");
    (view, gateway)
}

fn answer(pending: Pending, value: nexus_client::Result<Value>, cx: &mut TestAppContext) {
    pending.answer.send(value).expect("answered");
    cx.run_until_parked();
}

fn picked(view: &Entity<DefaultComputer>, cx: &mut TestAppContext) -> Option<String> {
    view.read_with(cx, |view, _| match &view.state {
        Load::Ready(Choice::Pick { picked, .. }) => picked.clone(),
        _ => panic!("a pick among several computers"),
    })
}

#[gpui_kit::test]
fn a_pick_saves_to_gateway_and_a_refusal_puts_the_old_one_back(cx: &mut TestAppContext) {
    let (view, gateway) = fixture(cx);
    let list = json!({"computers": [
        {"computerId": "c-1", "name": "Laptop", "enabled": true},
        {"computerId": "c-2", "name": "Studio", "enabled": true},
    ]});
    answer(gateway.take(computers::LIST), Ok(list), cx);
    answer(gateway.take(computers::DEFAULT), Ok(json!({"computerId": "c-1"})), cx);
    assert_eq!(picked(&view, cx).as_deref(), Some("c-1"), "the saved pick reads back");

    view.update(cx, |view, cx| view.pick(Some("c-2".into()), cx));
    assert_eq!(picked(&view, cx).as_deref(), Some("c-2"), "shown at once");
    let save = gateway.take(computers::DEFAULT);
    assert!(matches!(save.verb, Verb::Put));
    assert_eq!(save.body, Some(json!({"computerId": "c-2"})));
    answer(save, Ok(json!({"computerId": "c-2"})), cx);
    assert_eq!(picked(&view, cx).as_deref(), Some("c-2"));

    view.update(cx, |view, cx| view.pick(None, cx));
    let clear = gateway.take(computers::DEFAULT);
    assert_eq!(clear.body, Some(json!({"computerId": null})), "Ask each time clears it");
    let refused = nexus_client::error::Transport::Other("computer_not_found".into()).into();
    answer(clear, Err(refused), cx);
    assert_eq!(
        picked(&view, cx).as_deref(),
        Some("c-2"),
        "a refusal puts the old pick back"
    );
    assert!(view.read_with(cx, |view, _| view.problem.is_some()), "and says why");
}

#[gpui_kit::test]
fn a_gateway_without_the_route_shows_no_row(cx: &mut TestAppContext) {
    let (view, gateway) = fixture(cx);
    let missing = nexus_client::error::core_error(
        405,
        &json!({"error": {"message": "GET is not allowed on /v1/computers/default", "code": "method_not_allowed"}}),
    );
    answer(gateway.take(computers::DEFAULT), Err(missing.into()), cx);
    let state = view.read_with(cx, |view, _| match &view.state {
        Load::Ready(choice) => Some(choice.clone()),
        _ => None,
    });
    assert_eq!(state, Some(Choice::NotOffered), "no raw error in Settings");
}

#[gpui_kit::test]
fn another_failure_still_says_why(cx: &mut TestAppContext) {
    let (view, gateway) = fixture(cx);
    let down = nexus_client::error::core_error(503, &json!({"error": {"message": "Gateway is restarting"}}));
    answer(gateway.take(computers::DEFAULT), Err(down.into()), cx);
    assert!(view.read_with(cx, |view, _| matches!(view.state, Load::Failed(_))));
}
