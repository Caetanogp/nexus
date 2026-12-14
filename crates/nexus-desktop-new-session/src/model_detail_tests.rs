// Not `super::*`: that brings GPUI's `test` macro in over the standard one.
use super::{DetailLook, DetailPick, ModeLook, ProviderLook, render_model_detail};
use crate::form::LaunchRow;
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

#[gpui_kit::test]
fn persistent_is_selectable_after_ultra_in_a_full_codex_picker(cx: &mut TestAppContext) {
    use nexus_desktop_models::effort::options;
    use nexus_workbench::agent_models::Model;

    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|_, _| {
        FakeHost::showing(|_, cx| {
            let mut look = look(true);
            let model: Model = serde_json::from_value(serde_json::json!({
                "id": "astra", "name": "Astra",
                "efforts": ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"]
            }))
            .expect("valid Codex picker model");
            let row = LaunchRow {
                agent: SessionAgent::Codex,
                model: Some(model.id.clone()),
            };
            look.efforts = options(row.agent, &[model], row.model.as_deref());
            div()
                .w(px(320.))
                .child(render_model_detail(row, look, FakeHost::palette(), cx))
                .into_any_element()
        })
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let button = cx
        .debug_bounds("launch-effort-persistent")
        .expect("Persistent is visible");
    cx.simulate_click(button.center(), Modifiers::none());
    view.read_with(cx, |host, _| {
        assert_eq!(
            host.detail_picks[0].1,
            DetailPick::Effort {
                effort: Some(Effort::Persistent),
                in_session: true
            }
        );
    });
}
