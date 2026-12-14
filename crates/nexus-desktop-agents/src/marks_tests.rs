//! An agent's and a model's brand names find their marks in the ui's assets (`ui/assets.rs`). These tests join the
//! agents and the models to the ui, so they live on the app's side of the ui (ARCHITECTURE.md, "Plan for step 4").

use gpui_kit::AssetSource as _;

use nexus_desktop_ui::assets::{Assets, Mark, mark};

#[test]
#[cfg_attr(nexus_marks_held, ignore = "this build uses stand-in marks")]
fn xai_models_and_grok_agents_use_distinct_colored_marks() {
    #[cfg(feature = "grok")]
    let grok_maker = crate::ui(nexus_workbench::event::SessionAgent::Grok).brand_slug();
    #[cfg(not(feature = "grok"))]
    let grok_maker = "grok";

    let xai_maker = nexus_desktop_services::model::provider_of("grok-4").unwrap();
    assert_eq!(
        nexus_desktop_services::model::provider_of("xai/grok-4").as_deref(),
        Some(xai_maker.as_str())
    );

    assert_eq!(xai_maker, "xai");
    for (dark, path, fill) in [
        (false, "marks/grok-on-light.svg", r##"fill="#0A0A0A""##),
        (true, "marks/grok-on-dark.svg", r#"fill="white""#),
    ] {
        assert_eq!(mark(grok_maker, dark), Some(Mark::Colored { path, inset: false }));
        let loaded = Assets.load(path).unwrap().unwrap();
        let svg = std::str::from_utf8(&loaded).unwrap();
        let (_, element) = svg.split_once("<path").expect("symbol path");
        let (attributes, _) = element.split_once('>').expect("symbol path end");
        assert!(attributes.contains(fill), "{path} lacks {fill} on its symbol");
    }
}

#[test]
#[cfg_attr(nexus_marks_held, ignore = "this build uses stand-in marks")]
fn opencode_agent_uses_the_colored_mark_for_each_theme() {
    let maker = crate::ui(nexus_workbench::event::SessionAgent::Opencode).brand_slug();
    for (dark, path, fill) in [
        (false, "marks/opencode-light.svg", "#1F1F1F"),
        (true, "marks/opencode-dark.svg", "#EEEEEE"),
    ] {
        assert_eq!(mark(maker, dark), Some(Mark::Colored { path, inset: false }));
        let loaded = Assets.load(path).unwrap().unwrap();
        assert!(
            std::str::from_utf8(&loaded).unwrap().contains(fill),
            "{path} lacks {fill}"
        );
    }
}
