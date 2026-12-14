use super::{ModelEffort, effort_after_model_change, tests::model};
use nexus_workbench::event::{Effort, SessionAgent};

#[test]
fn persistent_requires_a_codex_model_that_lists_it() {
    let models = [
        model("astra", &[Effort::Ultra, Effort::Persistent]),
        model("sol", &[Effort::High]),
    ];
    for selected in [None, Some("openai/astra")] {
        assert_eq!(
            super::options(SessionAgent::Codex, &models, selected),
            [(Effort::Ultra, "Ultra"), (Effort::Persistent, "Persistent")]
        );
    }
    for (agent, id) in [
        (SessionAgent::Codex, "sol"),
        (SessionAgent::Codex, "unknown"),
        (SessionAgent::Codex, "auto"),
        (SessionAgent::Claude, "astra"),
    ] {
        assert_eq!(
            effort_after_model_change(
                agent,
                &models,
                Some(id),
                ModelEffort::Unlinked(Some(Effort::Persistent))
            ),
            None
        );
    }
}

#[test]
fn keeps_a_level_the_new_model_offers() {
    let models = [model("reasoner", &[Effort::High])];
    assert_eq!(
        effort_after_model_change(
            SessionAgent::Codex,
            &models,
            Some("reasoner"),
            ModelEffort::Unlinked(Some(Effort::High))
        ),
        Some(Effort::High)
    );
}

#[test]
fn drops_a_level_the_new_model_omits() {
    let models = [model("reasoner", &[Effort::Low, Effort::Medium, Effort::High])];
    assert_eq!(
        effort_after_model_change(
            SessionAgent::Codex,
            &models,
            Some("reasoner"),
            ModelEffort::Unlinked(Some(Effort::Xhigh)),
        ),
        None
    );
}

#[test]
fn an_unknown_model_uses_the_agents_usual_levels() {
    let models = [model("known", &[])];
    for (level, expected) in [(Effort::High, Some(Effort::High)), (Effort::Xhigh, None)] {
        assert_eq!(
            effort_after_model_change(
                SessionAgent::Antigravity,
                &models,
                Some("unknown"),
                ModelEffort::Unlinked(Some(level))
            ),
            expected
        );
    }
}

#[test]
fn an_unknown_claude_model_offers_low_through_max() {
    assert_eq!(
        super::options(SessionAgent::Claude, &[], Some("unknown")),
        [
            (Effort::Low, "Low"),
            (Effort::Medium, "Medium"),
            (Effort::High, "High"),
            (Effort::Xhigh, "XHigh"),
            (Effort::Max, "Max"),
        ]
    );
}

#[test]
fn model_ids_with_the_same_leaf_keep_their_own_levels() {
    let models = [
        model("github-copilot/gpt-5", &[Effort::High]),
        model("openai/gpt-5", &[Effort::Xhigh]),
    ];
    assert_eq!(
        super::options(SessionAgent::Opencode, &models, Some("openai/gpt-5")),
        [(Effort::Xhigh, "XHigh")]
    );
}

#[test]
fn auto_does_not_inherit_usual_levels() {
    for auto in ["auto", nexus_desktop_services::model::AUTO] {
        assert_eq!(
            effort_after_model_change(
                SessionAgent::Codex,
                &[],
                Some(auto),
                ModelEffort::Unlinked(Some(Effort::High))
            ),
            None
        );
    }
}

#[test]
fn a_linked_switch_uses_the_highest_supported_level_below_the_limit() {
    let models = [
        model("reasoner", &[Effort::Low, Effort::High, Effort::Ultra]),
        model("plain", &[]),
    ];
    let picked = ModelEffort::Linked(Some(Effort::Xhigh));
    assert_eq!(
        effort_after_model_change(SessionAgent::Codex, &models, Some("reasoner"), picked),
        Some(Effort::High)
    );
    assert_eq!(
        effort_after_model_change(SessionAgent::Codex, &models, Some("plain"), picked),
        None
    );
}
