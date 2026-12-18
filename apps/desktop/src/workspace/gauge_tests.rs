use std::sync::Arc;

use nexus_desktop_ui::gauge_popover::{GaugeBody, Payer as GaugePayer, WhoPays};
use nexus_workbench::event::{SessionAgent, Via};
use nexus_workbench::plans::{PlanUsage, Resets, read_claude};
use serde_json::json;

use super::reset_key;
use crate::code_run::AgentAccess;
use crate::palette::{Palette, ThemeChoice};
use crate::workspace::overlay::OverlaySlot as _;
use crate::workspace::{View, Workspace, machine_source::MachineSource};

fn codex(account: Option<&str>, banked: u32) -> PlanUsage {
    let mut plan = read_claude(
        account.map(String::from),
        &json!({"account": {"email": "ana@acme.dev", "subscriptionType": "Pro"}}),
        None,
    );
    plan.agent = SessionAgent::Codex;
    plan.resets = Some(Resets {
        available: banked,
        expires_at: None,
    });
    plan
}

#[test]
fn each_login_banks_its_own_resets() {
    assert_ne!(reset_key(&codex(None, 1)), reset_key(&codex(Some("a_1"), 1)));
    assert_eq!(reset_key(&codex(Some("a_1"), 1)), reset_key(&codex(Some("a_1"), 3)));
}

/// The body follows the payer (rule M8), Who pays is a fact for an agent with one payer (rule M9), and a banked reset
/// asks again before it spends (rule M11).
#[gpui_kit::test]
fn the_gauge_follows_the_payer(cx: &mut gpui_kit::TestAppContext) {
    let _agents = crate::code_run::fixture_agents(Vec::new());
    cx.update(gpui_kit::init);
    let (gateway, _gateway_events) = crate::gateway::Gateway::start();
    let (_send, events) = futures::channel::mpsc::unbounded();
    let (_arrive, arrivals) = futures::channel::mpsc::unbounded();
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::with_machine_source(
            Arc::new(gateway),
            events,
            arrivals,
            false,
            MachineSource::isolated(),
            window,
            cx,
        )
    });
    let palette = Palette::for_choice(ThemeChoice::Dark, gpui_kit::WindowAppearance::Dark);
    workspace.update_in(cx, |workspace, _, cx| {
        workspace.auth = crate::workspace::Auth::SignedIn;
        workspace.view = View::NewCode;
        workspace.cloud_ui.on = false;
        workspace.code_form.access = Some(AgentAccess {
            subscriptions: true,
            answer: None,
        });

        // Nexus's own agent: the budget, as a fact.
        workspace.code_form.agent = SessionAgent::Nexus;
        workspace.code_form.via = Some(Via::Nexus);
        let payer = workspace.home_payer(cx);
        assert_eq!(payer, GaugePayer::Budget);
        let look = workspace.gauge_look(payer, palette, cx).expect("a look on Home");
        assert!(matches!(look.who_pays, WhoPays::Fact { .. }));
        assert!(matches!(look.body, GaugeBody::Budget(_)));
        assert_eq!(look.links.len(), 1);

        // An ACP profile pays with its own sign-in.
        workspace.code_form.agent = SessionAgent::Acp;
        assert_eq!(workspace.home_payer(cx), GaugePayer::Profile);

        // Codex on the budget: the select.
        workspace.code_form.agent = SessionAgent::Codex;
        let look = workspace.gauge_look(GaugePayer::Budget, palette, cx).expect("a look");
        assert!(matches!(look.who_pays, WhoPays::Select { .. }));

        // A banked reset asks first; closing the gauge forgets the question.
        let plan = codex(None, 2);
        workspace.toggle_gauge(cx);
        workspace.use_banked_reset(&plan, cx);
        assert_eq!(workspace.plan_probe.gauge.confirm_reset, Some(reset_key(&plan)));
        assert!(!workspace.plan_probe.gauge.resetting, "the first press spends nothing");
        let extra = workspace.banked_extra(&plan, cx).expect("Codex banks resets");
        assert_eq!(extra.text.as_ref(), "2 free limit resets banked");
        let action = extra.action.expect("Use a reset");
        assert_eq!(action.label.as_ref(), "Use a reset now?");
        assert!(action.cancel.is_some());
        workspace.close_gauge(cx);
        assert!(!workspace.overlay.gauge());
        assert_eq!(workspace.plan_probe.gauge.confirm_reset, None);
    });
}
