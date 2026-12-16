use nexus_client::local_agents::model_match_name;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{event::SessionAgent, plans::Limit};

type DigestBytes = [u8; 32];

#[derive(Deserialize, Serialize)]
pub(super) enum Scope {
    WholePlan,
    Models(Vec<ModelKey>),
    ClaudeWeekly(ModelKey),
}

#[derive(Deserialize, Serialize)]
pub(super) struct ModelKey {
    digest: DigestBytes,
    len: usize,
    // Other named models in this reading that match this candidate by prefix.
    broader: Vec<DigestBytes>,
}

#[derive(Clone, Copy)]
pub(super) enum Query<'a> {
    Named(&'a str),
    Opaque(&'a ModelKey),
}

impl<'a> Query<'a> {
    pub fn named(self) -> Option<&'a str> {
        match self {
            Self::Named(name) => Some(name),
            Self::Opaque(_) => None,
        }
    }
}

impl Scope {
    pub fn capture(agent: SessionAgent, limit: &Limit, all_names: &[String]) -> Self {
        if !limit.models.is_empty() {
            return Self::Models(limit.models.iter().map(|name| ModelKey::new(name, all_names)).collect());
        }
        if agent == SessionAgent::Claude
            && let Some(name) = limit.label.strip_prefix("Weekly · ")
        {
            return Self::ClaudeWeekly(ModelKey::new(name, &[]));
        }
        Self::WholePlan
    }

    pub fn models(&self) -> &[ModelKey] {
        match self {
            Self::Models(models) => models,
            _ => &[],
        }
    }

    pub fn matches(&self, query: Query<'_>) -> bool {
        self.models().iter().any(|key| key.matches(query))
    }

    pub fn applies(&self, agent: SessionAgent, model: Option<Query<'_>>) -> bool {
        match self {
            Self::WholePlan => true,
            Self::Models(keys) => model.map_or(agent != SessionAgent::Claude, |model| {
                self.matches(model)
                    || (agent == SessionAgent::Claude
                        && model.named().is_some_and(|name| {
                            let label = crate::cycle::model_label(name);
                            keys.iter().any(|key| key.matches(Query::Named(&label)))
                        }))
            }),
            Self::ClaudeWeekly(key) => model
                .and_then(Query::named)
                .filter(|name| !nexus_client::agents::is_auto_name(Some(name)))
                .is_some_and(|name| key.matches(Query::Named(&crate::cycle::model_label(name)))),
        }
    }
}

impl ModelKey {
    fn new(name: &str, all_names: &[String]) -> Self {
        let name = model_match_name(name);
        Self {
            digest: hash(&name),
            len: name.len(),
            broader: all_names
                .iter()
                .filter(|other| !other.is_empty() && other.len() < name.len() && name.starts_with(other.as_str()))
                .map(|other| hash(other))
                .collect(),
        }
    }

    fn matches(&self, query: Query<'_>) -> bool {
        if self.len == 0 {
            return false;
        }
        match query {
            Query::Named(name) => model_match_name(name)
                .get(..self.len)
                .is_some_and(|prefix| hash(prefix) == self.digest),
            Query::Opaque(other) => self.digest == other.digest || other.broader.contains(&self.digest),
        }
    }
}

fn hash(name: &str) -> DigestBytes {
    Sha256::digest(name.as_bytes()).into()
}
