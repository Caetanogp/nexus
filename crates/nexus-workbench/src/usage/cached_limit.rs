use serde::{Deserialize, Serialize};

use super::model_scope::Scope;
use crate::{event::SessionAgent, plans::Limit};

/// Only recognized display names cross the cache boundary. Scope keys retain model matching.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CachedLimit {
    label: Option<String>,
    models: Vec<String>,
    scope: Scope,
    used_percent: f64,
    resets_at: Option<i64>,
}

impl CachedLimit {
    pub fn capture(agent: SessionAgent, limit: Limit, names: &[String]) -> Option<Self> {
        let scope = Scope::capture(agent, &limit, names);
        limit.used_percent.is_finite().then(|| Self {
            label: known_label(&limit.label).map(str::to_owned),
            models: limit
                .models
                .iter()
                .filter_map(|name| known_model(name).map(str::to_owned))
                .collect(),
            scope,
            used_percent: limit.used_percent,
            resets_at: limit.resets_at,
        })
    }

    pub fn into_limit(self, index: usize) -> (Limit, Scope) {
        let label = self
            .label
            .as_deref()
            .and_then(known_label)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let window = match &self.scope {
                    Scope::ClaudeWeekly(_) => "Weekly model quota",
                    Scope::Models(_) => "Model quota",
                    Scope::WholePlan => "Quota",
                };
                format!("{window} {}", index + 1)
            });
        let models = self
            .models
            .iter()
            .filter_map(|name| known_model(name).map(str::to_owned))
            .collect();
        (
            Limit {
                label,
                models,
                used_percent: self.used_percent,
                resets_at: self.resets_at,
            },
            self.scope,
        )
    }
}

fn known_label(label: &str) -> Option<&'static str> {
    const WINDOWS: &[&str] = &[
        "Session",
        "Weekly",
        "Monthly",
        "Weekly · Opus",
        "Weekly · Sonnet",
        "Weekly · Haiku",
        "Weekly · Fable",
        "Weekly · Gemini",
        "Weekly · Claude and GPT",
        "Daily · Gemini",
        "Daily · Claude and GPT",
        "5h · Gemini",
        "5h · Claude and GPT",
    ];
    WINDOWS.iter().copied().find(|known| *known == label)
}

fn known_model(model: &str) -> Option<&'static str> {
    const MODELS: &[&str] = &[
        "Gemini 3.6 Flash",
        "Gemini 3.7 Flash",
        "Gemini 3.8 Flash",
        "Gemini 3.1 Pro",
        "Gemini 4 Neon",
        "Gemini 4 Carbon",
        "Gemini 4 Hydrogen",
        "Claude Opus 4.6",
        "Claude Opus 5.5",
        "Claude Sonnet 4.6",
        "Claude Sonnet 5.5",
        "GPT-OSS 120B",
        "Orchestrator (Neon)",
        "Orchestrator (Carbon)",
        "Orchestrator (Argon)",
    ];
    MODELS.iter().copied().find(|known| *known == model)
}
