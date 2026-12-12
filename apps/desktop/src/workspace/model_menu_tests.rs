use super::{SessionAgent, harness_mark, listed_models, maker_of, provider_model_maker};
use nexus_desktop_composer::marks::maker_initial;

#[test]
fn harness_model_slots_use_the_agent_mark() {
    use SessionAgent::{Antigravity, Claude, Codex, Opencode};

    for (slot, agent, expected) in [
        ("Code chip", Opencode, "opencode"),
        ("Code footer", Opencode, "opencode"),
        ("launch payer", Claude, "anthropic"),
        ("agent detail head", Antigravity, "google"),
        ("side chat chip", Antigravity, "google"),
        ("side chat Default row", Opencode, "opencode"),
        ("side chat model row", Claude, "anthropic"),
        ("side chat footer", Codex, "openai"),
        ("launch Default row", Opencode, "opencode"),
        ("launch Auto row", Opencode, "opencode"),
        ("launch unknown model row", Opencode, "opencode"),
        ("launch qualified unknown model row", Opencode, "opencode"),
        ("launch model row", Opencode, "opencode"),
        ("blocked OpenCode row", Opencode, "opencode"),
        #[cfg(feature = "grok")]
        ("Grok Default detail head", SessionAgent::Grok, "grok"),
        #[cfg(feature = "grok")]
        ("Grok model detail head", SessionAgent::Grok, "grok"),
    ] {
        assert_eq!(harness_mark(agent), expected, "{slot}");
        assert!(crate::assets::has_mark(expected));
    }
}

#[test]
fn gateway_picker_rows_use_the_model_mark() {
    for (slot, model, catalog_maker, expected) in [
        ("Gateway Auto row", None, None, "nexus"),
        (
            "Gateway model row",
            Some("deepseek/deepseek-v4.1-flash"),
            None,
            "deepseek",
        ),
        (
            "blocked Gateway row",
            Some("custom/model"),
            Some("example-ai"),
            "example-ai",
        ),
        ("Gateway catalog override", Some("deepseek/glm-5.3"), Some("zai"), "zai"),
        (
            "Gateway catalog fallback",
            Some("deepseek/glm-5.3"),
            Some("example-ai"),
            "deepseek",
        ),
    ] {
        let actual = provider_model_maker(model, catalog_maker);
        assert_eq!(actual.as_deref(), Some(expected), "{slot}");
    }
}

#[test]
fn raw_provider_slots_use_model_makers() {
    for (slot, model, maker, expected) in [
        ("Gateway chat chip", Some("grok-4"), None, Some("xai")),
        ("Gateway chat chip on Auto", None, None, Some("nexus")),
        ("Gateway detail head", Some("claude-opus-4"), None, Some("anthropic")),
        ("Gateway Auto detail head", Some("auto"), None, Some("nexus")),
        ("Gateway answer metadata", Some("nexus/auto"), None, Some("nexus")),
        ("Gateway unknown answer metadata", Some("mystery"), None, None),
        (
            "Settings Providers model row",
            Some("custom/model"),
            Some("example-ai"),
            Some("example-ai"),
        ),
    ] {
        let actual = provider_model_maker(model, maker);
        assert_eq!(actual.as_deref(), expected, "{slot}");
    }
    let unknown = provider_model_maker(Some("mystery"), Some("example-ai")).unwrap();
    assert_eq!(maker_initial(&unknown), "E");
    assert_eq!(provider_model_maker(Some("mystery"), Some("")), None);
}

#[test]
fn gateway_picker_rows_infer_makers_of_qualified_model_ids() {
    for (model, maker) in [
        ("zai/glm-5.3", "zai"),
        ("deepseek/deepseek-v4.1-flash", "deepseek"),
        ("openrouter/anthropic/claude-sonnet-4", "anthropic"),
        ("openrouter/x-ai/grok-4", "xai"),
        ("openrouter/qwen/qwen3-coder", "qwen"),
        ("openrouter/z-ai/glm-4.6", "z-ai"),
        ("github-copilot/gpt-5", "openai"),
        ("opencode/grok-code", "xai"),
        ("xai/grok-4", "xai"),
    ] {
        assert_eq!(
            provider_model_maker(Some(model), None).as_deref(),
            Some(maker),
            "{model}"
        );
        assert!(crate::assets::has_mark(maker));
    }
}

#[test]
fn turn_footer_marks_follow_agent_switch_events() {
    use crate::code::{Block, blocks_at};
    use nexus_workbench::event::{TurnStatus, WbEvent};

    let end = || WbEvent::TurnEnd {
        turn_id: "turn".into(),
        status: TurnStatus::Interrupted,
        cost_usd: None,
        duration_ms: 1,
        error: None,
        cursor: None,
    };
    let switch = |from, to| WbEvent::AgentSwitched {
        from,
        to,
        text: String::new(),
        left: None,
    };
    let events = [
        (1, 0, end()),
        (2, 0, switch(SessionAgent::Claude, SessionAgent::Codex)),
        (3, 0, end()),
        (4, 0, switch(SessionAgent::Codex, SessionAgent::Opencode)),
        (5, 0, end()),
    ];
    for (start, expected) in [
        (0, &["anthropic", "openai", "opencode"][..]),
        (2, &["openai", "opencode"][..]),
        (4, &["opencode"][..]),
    ] {
        let marks = blocks_at(events[start..].iter().cloned())
            .into_iter()
            .filter_map(|block| match block {
                Block::Turn { agent, .. } => Some(harness_mark(agent.unwrap_or(SessionAgent::Opencode))),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(marks, expected, "start {start}");
    }
}

#[test]
fn settings_model_catalog_uses_the_xai_mark() {
    let row = crate::catalog::CatalogModel::from_json(&serde_json::json!({
        "id": "grok-4",
        "name": "Grok 4",
        "owned_by": "xai",
        "status": "supported"
    }))
    .unwrap();
    assert_eq!(
        provider_model_maker(Some(&row.id), Some(&row.maker)).as_deref(),
        Some("xai")
    );
}

#[test]
fn a_model_id_names_its_maker() {
    assert_eq!(maker_of("claude-opus-5-5"), Some("anthropic"));
    assert_eq!(maker_of("anthropic/claude-sonnet-4-5"), Some("anthropic"));
    assert_eq!(maker_of("gpt-5.1-codex"), Some("openai"));
    assert_eq!(maker_of("grok-4"), Some("xai"));
    assert_eq!(maker_of("xai/grok-4"), Some("xai"));
    assert_eq!(maker_of("mystery"), None);
}

#[test]
#[cfg_attr(nexus_marks_held, ignore = "this build uses stand-in marks")]
fn maker_mark_draws_colored_marks_as_untinted_images() {
    use super::maker_mark;
    use crate::palette::Palette;
    use gpui_kit::{Img, Svg};

    for dark in [false, true] {
        let palette = Palette::solid_for(dark);
        for maker in ["opencode", "grok", "xai"] {
            assert!(
                maker_mark(maker, 16., palette).downcast_mut::<Img>().is_some(),
                "{maker}"
            );
        }
        assert!(maker_mark("openai", 16., palette).downcast_mut::<Svg>().is_some());
    }
}

#[test]
fn a_picker_lists_the_default_model_once() {
    let model = |id: &str, name: &str, resolved: Option<&str>| nexus_workbench::agent_models::Model {
        id: id.into(),
        name: name.into(),
        efforts: Vec::new(),
        synthetic_default: false,
        resolved_id: resolved.map(Into::into),
        fast: false,
    };
    let models = vec![
        model("default", "Default (recommended)", Some("claude-opus-5-5")),
        model("opus", "Opus 5.5", Some("claude-opus-5-5")),
        model("claude-opus-5-5[1m]", "Opus 5.5 (1M)", None),
        model("sonnet", "Sonnet 5.5", Some("claude-sonnet-5-5")),
    ];
    let ids: Vec<String> = listed_models(&models).into_iter().map(|model| model.id).collect();
    assert_eq!(ids, ["claude-opus-5-5[1m]", "sonnet"]);
    // Without a resolved default, nothing but the default entry is dropped.
    let ids: Vec<String> = listed_models(&models[1..]).into_iter().map(|model| model.id).collect();
    assert_eq!(ids.len(), 3);
}
