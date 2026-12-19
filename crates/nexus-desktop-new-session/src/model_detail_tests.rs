// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{DetailLook, DetailPick, ModeLook, ProviderLook, render_model_detail};
use crate::form::LaunchRow;
use crate::panel_state::PanelEvent;
use crate::test_host::FakeHost;
use core::prelude::v1::test;
use gpui_kit::prelude::*;
use gpui_kit::*;
use nexus_workbench::event::{Effort, PermissionMode, SessionAgent};
use nexus_workbench::provider::InstanceId;

fn row() -> LaunchRow {
    LaunchRow {
        agent: SessionAgent::Nexus,
        model: Some("opus".into()),
    }
}

fn look(in_session: bool) -> DetailLook {
    DetailLook {
        mark: div().into_any_element(),
        name: "Opus".into(),
        pin: None,
        configured: None,
        providers: vec![ProviderLook {
            id: InstanceId::new("ollama".into()),
            name: "Ollama".into(),
            on: true,
            server_models: vec![("llama".into(), false)],
        }],
        plan: Some(("Claude plan".into(), false)),
        who_pays: None,
        efforts: vec![(Effort::High, "High")],
        effort: None,
        speed: Some((false, "Faster answers".into())),
        modes: vec![ModeLook {
            mode: PermissionMode::Plan,
            hint: "Plan".into(),
            on: false,
        }],
        mode_words: ("Ask", "Asks first"),
        in_session,
        in_use: true,
        using: None,
    }
}

fn pane(_: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    div()
        .w(px(320.))
        .child(render_model_detail(row(), look(true), FakeHost::palette(), cx))
        .into_any_element()
}

#[gpui_kit::test]
fn each_control_asks_the_window_to_pick_it_for_the_row(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| FakeHost::showing(pane));
    let ids = [
        "ollama",
        "server-model-llama",
        "launch-local-plan",
        "launch-effort-high",
        "launch-effort-default",
        "launch-speed-fast",
        "launch-mode-plan",
    ];
    for id in ids {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}")).center();
        cx.simulate_click(at, Modifiers::none());
    }
    let picks: Vec<_> = view.read_with(cx, |host, _| host.detail_picks.clone());
    assert!(picks.iter().all(|(each, _)| *each == row()));
    let picks: Vec<_> = picks.into_iter().map(|(_, pick)| pick).collect();
    assert_eq!(
        picks,
        vec![
            DetailPick::Provider(InstanceId::new("ollama".into())),
            DetailPick::ServerModel("llama".into()),
            DetailPick::Plan,
            DetailPick::Effort {
                effort: Some(Effort::High),
                in_session: true
            },
            DetailPick::Effort {
                effort: None,
                in_session: true
            },
            DetailPick::Fast(true),
            DetailPick::Mode(PermissionMode::Plan),
        ]
    );
}

fn preview(_: &FakeHost, cx: &mut Context<FakeHost>) -> AnyElement {
    let look = DetailLook {
        in_use: false,
        using: Some("Sonnet".into()),
        ..look(false)
    };
    div()
        .w(px(320.))
        .child(render_model_detail(row(), look, FakeHost::palette(), cx))
        .into_any_element()
}

#[gpui_kit::test]
fn a_previewed_model_offers_use_and_the_one_in_use_does_not(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| FakeHost::showing(preview));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-detail-in-use").is_none());
    let at = cx.debug_bounds("launch-detail-use").expect("a Use button").center();
    cx.simulate_click(at, Modifiers::none());
    assert_eq!(
        view.read_with(cx, |host, _| host.events.clone()),
        vec![PanelEvent::UseShown]
    );

    let (_, cx) = cx.add_window_view(|_, _| FakeHost::showing(pane));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(cx.debug_bounds("launch-detail-in-use").is_some());
    assert!(cx.debug_bounds("launch-detail-use").is_none());
}
