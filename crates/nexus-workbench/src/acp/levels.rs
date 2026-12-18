use serde_json::Value;

use super::{Asked, Driver};
use crate::driver::Out;
use crate::event::WbEvent;

#[derive(Clone, Copy)]
pub(super) enum LevelPick {
    Explicit(&'static str),
    /// Resolve Default after the model reply so the pick uses the selected model.
    Default,
}

pub(super) struct HeldLevel {
    model_rpc: u64,
    request: Option<String>,
    pick: LevelPick,
}

pub(super) enum ModelOutcome {
    Taken,
    Refused,
}

/// Only an opening or model change can establish a default from the current value.
#[derive(Clone, Copy)]
pub(super) enum DefaultSource {
    Model,
    Preserve,
}

const LEVEL_MODEL_REFUSED: &str =
    "The model change was refused. Select the thinking level again after changing the model.";

#[derive(Default)]
enum Availability {
    #[default]
    Unknown,
    Unavailable,
    Reported(LevelOptions),
}

impl Availability {
    fn default_value(&self) -> Option<&str> {
        match self {
            Self::Reported(options) => options.default.as_deref(),
            Self::Unknown | Self::Unavailable => None,
        }
    }
}

/// Keep the previous default when a model reply omits settings. Wait for a named update to replace it.
#[derive(Default)]
pub(super) struct LevelState {
    availability: Availability,
    awaiting_model: Option<DefaultSource>,
}

/// The values the agent advertises and the default observed before a level change.
struct LevelOptions {
    default: Option<String>,
    values: Option<Vec<String>>,
}

impl LevelOptions {
    fn read(config: &Value, previous_default: Option<&str>, source: DefaultSource) -> Self {
        let values = config.get("options").and_then(Value::as_array).map(|options| {
            options
                .iter()
                .flat_map(|option| match option.get("options").and_then(Value::as_array) {
                    Some(group) => group.as_slice(),
                    None => std::slice::from_ref(option),
                })
                .filter_map(|option| field(option, "value").map(String::from))
                .collect::<Vec<_>>()
        });
        let mut levels = Self { default: None, values };
        let default = match source {
            DefaultSource::Model => field(config, "currentValue").or(previous_default),
            DefaultSource::Preserve => previous_default,
        };
        levels.default = default.filter(|value| levels.accepts(value)).map(String::from);
        levels
    }

    fn accepts(&self, value: &str) -> bool {
        self.values
            .as_ref()
            .is_none_or(|values| values.iter().any(|listed| listed == value))
    }
}

pub(super) fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub(super) fn option<'a>(snapshot: &'a Value, id: &str) -> Option<&'a Value> {
    snapshot
        .get("configOptions")?
        .as_array()?
        .iter()
        .find(|option| field(option, "id") == Some(id))
}

fn reported_model(snapshot: &Value) -> Option<&str> {
    option(snapshot, "model").and_then(|model| field(model, "currentValue"))
}

fn has_config(snapshot: &Value) -> bool {
    snapshot.get("configOptions").is_some_and(Value::is_array)
}

impl Driver {
    /// Apply a complete config snapshot. An omitted snapshot leaves the last known settings in place.
    pub(super) fn refresh_levels(&mut self, snapshot: &Value, source: DefaultSource) {
        let Some(profile) = &self.profile.levels else {
            return;
        };
        if !has_config(snapshot) {
            return;
        }
        let previous_default = self.levels.availability.default_value();
        self.levels.availability = match option(snapshot, profile.option) {
            Some(config) => {
                let levels = LevelOptions::read(config, previous_default, source);
                if levels.values.as_ref().is_some_and(Vec::is_empty) {
                    Availability::Unavailable
                } else {
                    Availability::Reported(levels)
                }
            }
            None => Availability::Unavailable,
        };
        self.levels.awaiting_model = None;
    }

    /// Hold a model's first snapshot until its request succeeds. Unnamed updates cannot establish a model's default.
    pub(super) fn config_updated(&mut self, update: &Value) {
        let model = reported_model(update);
        if let Some(model) = model {
            let pending = self
                .asked
                .iter_mut()
                .filter_map(|(id, asked)| match asked {
                    Asked::Model {
                        model: requested,
                        config_update,
                        ..
                    } if model == requested => Some((id, config_update)),
                    _ => None,
                })
                .max_by_key(|(id, _)| *id);
            if let Some((_, config_update)) = pending {
                config_update.get_or_insert_with(|| update.clone());
                return;
            }
        }
        match model {
            Some(model) if Some(model) == self.model.as_deref() => {
                let source = self.levels.awaiting_model.unwrap_or(DefaultSource::Preserve);
                self.refresh_levels(update, source);
            }
            None if self.levels.awaiting_model.is_none() && self.pending_model().is_none() => {
                self.refresh_levels(update, DefaultSource::Preserve);
            }
            _ => {}
        }
    }

    pub(super) fn model_taken(&mut self, id: u64, model: String, reply: &Value, update: Option<Value>) {
        if id <= self.last_model_reply {
            return;
        }
        self.last_model_reply = id;
        if self.model.as_ref() != Some(&model) {
            self.levels.awaiting_model = Some(DefaultSource::Model);
        }
        self.model = Some(model);
        let source = self.levels.awaiting_model.unwrap_or(DefaultSource::Preserve);
        if has_config(reply) {
            self.refresh_levels(reply, source);
        } else if let Some(update) = update {
            self.refresh_levels(&update, source);
        }
    }

    pub(super) fn level_taken(&mut self, model_revision: u64, reply: &Value) {
        if self.last_model_reply == model_revision
            && reported_model(reply).is_none_or(|model| Some(model) == self.model.as_deref())
        {
            self.refresh_levels(reply, DefaultSource::Preserve);
        }
    }

    /// Wait for the newest pending model before resolving Default or validating an explicit level.
    pub(super) fn set_level(&mut self, request: Option<String>, pick: LevelPick) -> Vec<Out> {
        if self.profile.levels.is_some()
            && let Some(model_rpc) = self.pending_model()
        {
            self.held_levels.push(HeldLevel {
                model_rpc,
                request,
                pick,
            });
            Vec::new()
        } else {
            self.apply_level(request, pick)
        }
    }

    fn pending_model(&self) -> Option<u64> {
        self.asked
            .iter()
            .filter_map(|(&id, asked)| matches!(asked, Asked::Model { .. }).then_some(id))
            .max()
    }

    fn apply_level(&mut self, request: Option<String>, pick: LevelPick) -> Vec<Out> {
        let Some(profile) = &self.profile.levels else {
            return self.level_answered(request, Ok(()));
        };
        let value = match pick {
            LevelPick::Default => match self.levels.availability.default_value() {
                Some(value) => value,
                None => return self.level_answered(request, Ok(())),
            },
            LevelPick::Explicit(value) => {
                // Settings from a previous model can supply a fallback default. They cannot rule out a new level.
                if self.levels.awaiting_model.is_none() {
                    match &self.levels.availability {
                        Availability::Unavailable => {
                            return self.level_answered(request, Err(
                                "The current model offers no thinking levels. Select Default or choose another model.".into()
                            ));
                        }
                        Availability::Reported(levels) if !levels.accepts(value) => {
                            let offered = levels.values.as_deref().unwrap_or_default().join(", ");
                            return self.level_answered(request, Err(format!(
                                "The current model does not offer {value}. Select Default or one of these thinking levels: {offered}."
                            )));
                        }
                        Availability::Unknown | Availability::Reported(_) => {}
                    }
                }
                value
            }
        };
        let value = value.to_string();
        let option = profile.option;
        if self.levels.awaiting_model.is_some() {
            self.levels.awaiting_model = Some(DefaultSource::Preserve);
        }
        let asked = Asked::Level {
            request,
            model_revision: self.last_model_reply,
        };
        self.set_option(asked, option, &value).into_iter().collect()
    }

    pub(super) fn release_levels(&mut self, model_rpc: u64, outcome: ModelOutcome) -> Vec<Out> {
        let released = self
            .held_levels
            .extract_if(.., |level| level.model_rpc == model_rpc)
            .collect::<Vec<_>>();
        let mut out = Vec::new();
        for level in released {
            out.extend(match outcome {
                ModelOutcome::Taken => self.apply_level(level.request, level.pick),
                ModelOutcome::Refused => self.level_answered(level.request, Err(LEVEL_MODEL_REFUSED.into())),
            });
        }
        out
    }

    pub(super) fn level_answered(&mut self, request: Option<String>, result: Result<(), String>) -> Vec<Out> {
        if let Some(request_id) = request {
            return vec![Out::Ack {
                request_id,
                error: result.err(),
            }];
        }
        let mut out = Vec::new();
        if let Err(text) = result {
            out.push(Out::Event(WbEvent::notice(text)));
        }
        out.extend(self.settled());
        out
    }
}
