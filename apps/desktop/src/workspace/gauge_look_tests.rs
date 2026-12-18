use nexus_desktop_ui::gauge_popover::Payer as GaugePayer;
use nexus_workbench::event::{SessionAgent, Via};

use super::{OnlyPayer, gauge_payer, only_payer};
use crate::code_run::Payer;
use crate::workspace::new_code::{CodeForm, LocalProviderChoice};

#[test]
fn an_agent_with_one_payer_gets_a_fact() {
    assert_eq!(only_payer(SessionAgent::Antigravity), Some(OnlyPayer::Plan));
    assert_eq!(only_payer(SessionAgent::Nexus), Some(OnlyPayer::Budget));
    assert_eq!(only_payer(SessionAgent::Acp), Some(OnlyPayer::Profile));
    // A coding agent with a Gateway route keeps the select, even while its plan is locked for now (rule M6).
    for agent in [SessionAgent::Claude, SessionAgent::Codex, SessionAgent::Opencode] {
        assert_eq!(only_payer(agent), None, "{agent:?}");
    }
}

#[test]
fn the_gauge_names_the_payer_that_pays_now() {
    let provider = |server: bool| LocalProviderChoice {
        id: nexus_workbench::provider::InstanceId::new("p".into()),
        name: "OpenRouter".into(),
        agents: vec![SessionAgent::Opencode],
        server_models: server.then(Vec::new),
    };
    assert_eq!(gauge_payer(Payer::Plan, None, false, 2), GaugePayer::Plan { logins: 2 });
    assert_eq!(gauge_payer(Payer::Credits, None, false, 0), GaugePayer::Budget);
    // Through Gateway a key is the organization's: its budget pays.
    assert_eq!(gauge_payer(Payer::Key, None, false, 0), GaugePayer::Budget);
    assert_eq!(
        gauge_payer(Payer::Key, Some(&provider(false)), true, 0),
        GaugePayer::Key
    );
    assert_eq!(
        gauge_payer(Payer::Key, Some(&provider(true)), true, 0),
        GaugePayer::Server
    );
    // Nothing can pay yet: the gauge still shows, with the payer that is missing.
    assert_eq!(gauge_payer(Payer::None, None, true, 0), GaugePayer::Key);
    assert_eq!(gauge_payer(Payer::None, None, false, 0), GaugePayer::Budget);
    assert_eq!(gauge_payer(Payer::Checking, None, false, 0), GaugePayer::Checking);
}

#[test]
fn a_who_pays_pick_is_saved_for_its_agent() {
    let mut form = CodeForm {
        agent: SessionAgent::Claude,
        ..CodeForm::default()
    };
    form.set_via(Some(Via::Nexus));
    form.take_agent(SessionAgent::Codex);
    // Codex shows its own pick (none yet: Auto), and Claude keeps the budget it was given.
    assert_eq!(form.via_for(SessionAgent::Codex), None);
    assert_eq!(form.via_for(SessionAgent::Claude), Some(Via::Nexus));
    form.set_via(Some(Via::Subscription));
    form.take_agent(SessionAgent::Claude);
    assert_eq!(form.via, Some(Via::Nexus));
    assert_eq!(form.via_for(SessionAgent::Codex), Some(Via::Subscription));
}
