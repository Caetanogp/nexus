//! Reasoning and speed choices shared by the new and open Code composers.
use nexus_workbench::agent_models::Model;
use nexus_workbench::event::{Effort, SessionAgent, Via};
use nexus_workbench::harness::harness;

/// The reasoning levels (`contract.ts`'s `EFFORTS`), without the model's default.
pub const EFFORTS: [(Effort, &str); 9] = [
    (Effort::Disabled, "None"),
    (Effort::Minimal, "Minimal"),
    (Effort::Low, "Low"),
    (Effort::Medium, "Medium"),
    (Effort::High, "High"),
    (Effort::Xhigh, "XHigh"),
    (Effort::Max, "Max"),
    (Effort::Ultra, "Ultra"),
    (Effort::Persistent, "Persistent"),
];

/// A model id without its maker's prefix (`anthropic/claude-opus-5-5` as `claude-opus-5-5`).
pub fn raw_id(id: &str) -> &str {
    id.rsplit('/').next().unwrap_or(id)
}

/// The catalog's entry for `selected`, by its id or the id it resolves to. For None, the Default entry, else the first:
/// Codex has no Default entry, and the composer names its first model.
fn entry<'a>(models: &'a [Model], selected: Option<&str>) -> Option<&'a Model> {
    match selected {
        Some(id) => models
            .iter()
            .find(|model| model.id == id)
            .or_else(|| models.iter().find(|model| model.resolved_id.as_deref() == Some(id)))
            .or_else(|| models.iter().find(|model| raw_id(&model.id) == raw_id(id)))
            .or_else(|| {
                models.iter().find(|model| {
                    model
                        .resolved_id
                        .as_deref()
                        .is_some_and(|resolved| raw_id(resolved) == raw_id(id))
                })
            }),
        None => models
            .iter()
            .find(|model| crate::code_picker::is_default_entry(model))
            .or_else(|| models.first()),
    }
}

/// Whether `selected` (None: what Default runs) has a fast speed in a session of `agent` paid `via`
/// (`driver::fast_allowed`). Claude Code reports no speeds, so its fast models are a list (`claude::supports_fast`);
/// Codex reports a `priority` tier per model.
pub fn has_fast(agent: SessionAgent, via: Via, models: &[Model], selected: Option<&str>) -> bool {
    if !nexus_workbench::driver::fast_allowed(agent, via) {
        return false;
    }
    let entry = entry(models, selected);
    match agent {
        SessionAgent::Claude => [selected, entry.and_then(|entry| entry.resolved_id.as_deref())]
            .into_iter()
            .flatten()
            .any(nexus_workbench::claude::supports_fast),
        _ => entry.is_some_and(|entry| entry.fast),
    }
}

pub fn options(agent: SessionAgent, models: &[Model], selected: Option<&str>) -> Vec<(Effort, &'static str)> {
    if selected.is_some_and(is_auto) || !harness(agent).session_features().effort_selection {
        return Vec::new();
    }
    let model = entry(models, selected);
    EFFORTS
        .iter()
        .copied()
        .filter(|(effort, _)| match model {
            Some(_) if *effort == Effort::Persistent && agent != SessionAgent::Codex => false,
            Some(model) => model.efforts.contains(effort),
            None => harness(agent).usual_efforts().contains(effort),
        })
        .collect()
}

pub fn is_auto(model: &str) -> bool {
    matches!(model, crate::code_picker::AUTO | nexus_desktop_services::model::AUTO)
}

#[derive(Clone, Copy)]
pub enum ModelEffort {
    Unlinked(Option<Effort>),
    Linked(Option<Effort>),
}

impl ModelEffort {
    pub fn for_session(parent: Option<&str>, shown: Option<Effort>) -> Self {
        if parent.is_some() {
            Self::Linked(shown)
        } else {
            Self::Unlinked(shown)
        }
    }
}

/// Keep a supported level or use Default. For a linked session with an explicit level, prefer the highest
/// supported level at or below it. If all listed levels are higher, let Workbench check the lowest one.
pub fn effort_after_model_change(
    agent: SessionAgent,
    models: &[Model],
    model: Option<&str>,
    selection: ModelEffort,
) -> Option<Effort> {
    let picked = match selection {
        ModelEffort::Unlinked(picked) | ModelEffort::Linked(picked) => picked?,
    };
    let options = options(agent, models, model);
    if options.iter().any(|(level, _)| *level == picked) {
        return Some(picked);
    }
    let ModelEffort::Linked(_) = selection else {
        return None;
    };
    options
        .iter()
        .map(|&(level, _)| level)
        .filter(|level| *level <= picked)
        .max()
        .or_else(|| options.into_iter().map(|(level, _)| level).min())
}

pub struct EffortState {
    pub confirmed: Option<Effort>,
    pub shown: Option<Effort>,
}

/// Reapply explicit levels after selecting the model. Reset if either the saved or the pending choice is explicit.
pub fn model_effort_update(next: Option<Effort>, current: EffortState) -> Option<Option<Effort>> {
    (next.is_some() || current.confirmed.is_some() || current.shown.is_some()).then_some(next)
}

#[cfg(test)]
#[path = "effort_model_tests.rs"]
mod effort_model_tests;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn model(id: &str, efforts: &[Effort]) -> Model {
        Model {
            id: id.into(),
            name: id.into(),
            efforts: efforts.to_vec(),
            synthetic_default: false,
            resolved_id: None,
            fast: false,
        }
    }

    #[test]
    fn codex_default_exposes_the_displayed_models_efforts() {
        let models = [model("gpt-6.1", &[Effort::Low, Effort::Ultra])];
        assert_eq!(
            options(SessionAgent::Codex, &models, None),
            [(Effort::Low, "Low"), (Effort::Ultra, "Ultra")]
        );
        assert_eq!(
            options(SessionAgent::Codex, &models, Some("openai/gpt-6.1")),
            options(SessionAgent::Codex, &models, None)
        );
    }

    #[test]
    fn a_known_model_without_reasoning_does_not_inherit_other_models_efforts() {
        let models = [model("reasoner", &[Effort::High]), model("plain", &[])];
        assert!(options(SessionAgent::Codex, &models, Some("plain")).is_empty());
        assert!(!options(SessionAgent::Codex, &[], None).is_empty());
        assert!(options(SessionAgent::Nexus, &[], None).is_empty());
        // agy's thinking levels, and no other.
        assert_eq!(
            options(SessionAgent::Antigravity, &[], None)
                .into_iter()
                .map(|(effort, _)| effort)
                .collect::<Vec<_>>(),
            [Effort::Low, Effort::Medium, Effort::High]
        );
    }

    #[test]
    fn fast_is_claudes_listed_models_and_codexs_priority_tier_on_its_plan() {
        let mut sol = model("gpt-6-sol", &[]);
        sol.fast = true;
        let codex = [sol, model("gpt-6-mini", &[])];
        let plan = Via::Subscription;
        assert!(has_fast(SessionAgent::Codex, plan, &codex, Some("gpt-6-sol")));
        assert!(
            has_fast(SessionAgent::Codex, plan, &codex, None),
            "Default is the first model"
        );
        assert!(
            !has_fast(SessionAgent::Codex, plan, &codex, Some("gpt-6-mini")),
            "no priority tier"
        );
        assert!(
            !has_fast(SessionAgent::Codex, Via::Nexus, &codex, Some("gpt-6-sol")),
            "Gateway has no price for the tier"
        );

        let mut default = model("default", &[]);
        default.resolved_id = Some("claude-opus-5-5".into());
        let mut opus = model("opus", &[]);
        opus.resolved_id = Some("claude-opus-5-5".into());
        let claude = [default, opus, model("haiku", &[])];
        for via in [Via::Nexus, Via::Subscription] {
            assert!(has_fast(SessionAgent::Claude, via, &claude, None));
            assert!(
                has_fast(SessionAgent::Claude, via, &claude, Some("opus")),
                "an alias, by what it resolves to"
            );
            assert!(has_fast(
                SessionAgent::Claude,
                via,
                &claude,
                Some("anthropic/claude-opus-5.5")
            ));
            assert!(!has_fast(SessionAgent::Claude, via, &claude, Some("haiku")));
        }
    }

    #[test]
    fn default_entries_and_resolved_aliases_keep_their_reported_levels() {
        let mut default = model("default", &[Effort::Medium]);
        default.resolved_id = Some("resolved-model".into());
        let models = [model("first", &[Effort::Low]), default];
        assert_eq!(
            options(SessionAgent::Claude, &models, None),
            [(Effort::Medium, "Medium")]
        );
        assert_eq!(
            options(SessionAgent::Claude, &models, Some("maker/resolved-model")),
            [(Effort::Medium, "Medium")]
        );
    }
}
